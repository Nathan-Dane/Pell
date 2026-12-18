use super::{
    Continuation, CreateReceipt, Decision, FileDelivery, FileError, FileJob, FileOutcome,
    FileScope, FileSource, Picker, Transition,
};
use crate::presentation::{Inspection, Presenter, files::Opened};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Open,
    SaveAs,
}

#[derive(Default)]
pub enum FilePhase {
    #[default]
    Idle,
    Menu,
    Picking(FileKind),
    Working {
        kind: FileKind,
        path: PathBuf,
    },
    Failed {
        kind: FileKind,
        path: Option<PathBuf>,
        error: FileError,
    },
}

impl FilePhase {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Working { path, .. } => Some(path),
            Self::Failed { path, .. } => path.as_deref(),
            _ => None,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Working { .. })
    }
}

#[must_use]
pub enum PickerCompletion {
    Failed,
    Job(FileJob),
}

#[must_use]
pub enum FileCompletion {
    Failed,
    Opened(Opened),
    Saved,
    Proceed(Continuation),
}

/// One child file operation and an independent pending leave decision.
#[derive(Default)]
pub struct FileLifecycle {
    generation: u64,
    phase: FilePhase,
    decision: Option<Decision>,
}

impl FileLifecycle {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn phase(&self) -> &FilePhase {
        &self.phase
    }

    pub fn decision(&self) -> Option<&Decision> {
        self.decision.as_ref()
    }

    pub fn set_decision(&mut self, decision: Decision) {
        self.decision = Some(decision);
    }

    pub fn take_decision(&mut self) -> Option<Decision> {
        self.decision.take()
    }

    pub fn scope(&self) -> FileScope {
        let decision = self.decision().map(Decision::request);
        match self.phase {
            FilePhase::Menu | FilePhase::Failed { .. } => {
                FileScope::Panel(self.generation, decision)
            }
            FilePhase::Working { .. } => FileScope::Busy,
            FilePhase::Idle | FilePhase::Picking(_) => {
                decision.map_or(FileScope::Background, FileScope::Confirmation)
            }
        }
    }

    pub fn open_menu(&mut self) {
        if !self.phase.is_busy() {
            self.generation = next_generation();
            self.phase = FilePhase::Menu;
        }
    }

    /// Retire the menu or native attempt while leaving any decision in place.
    pub fn dismiss(&mut self) {
        if !self.phase.is_busy() {
            self.phase = FilePhase::Idle;
        }
    }

    pub fn start_picker(&mut self, kind: FileKind, source: FileSource<'_>) -> Option<Picker> {
        if !matches!(self.phase, FilePhase::Menu | FilePhase::Failed { .. }) {
            return None;
        }
        let generation = next_generation();
        let picker = Picker::start(generation, source, kind == FileKind::SaveAs)?;
        self.generation = generation;
        self.phase = FilePhase::Picking(kind);
        Some(picker)
    }

    /// Resolve the current picker. Cancellation and stale sources leave the
    /// underlying surface active without reopening the panel.
    pub fn picked<E>(
        &mut self,
        picker: Picker,
        source: FileSource<'_>,
        selected: Result<Option<PathBuf>, E>,
    ) -> Option<PickerCompletion> {
        let FilePhase::Picking(kind) = self.phase else {
            return None;
        };
        if picker.id != self.generation || picker.kind() != kind {
            return None;
        }
        match picker.picked(self.generation, source, selected) {
            Some(Ok(job)) => {
                self.phase = FilePhase::Working {
                    kind,
                    path: job.path().to_owned(),
                };
                Some(PickerCompletion::Job(job))
            }
            Some(Err(error)) => {
                self.phase = FilePhase::Failed {
                    kind,
                    path: None,
                    error,
                };
                Some(PickerCompletion::Failed)
            }
            None => {
                self.phase = FilePhase::Idle;
                None
            }
        }
    }

    /// Consume the matching delivery once, including a stale result for this
    /// attempt. Keep the decision available until an exact receipt completes it.
    pub fn deliver_document(
        &mut self,
        delivery: FileDelivery,
        presenter: &mut Presenter,
    ) -> Option<FileCompletion> {
        let result = self.finish(delivery, FileSource::Document(presenter))?;
        Some(self.complete(result, Some(presenter)))
    }

    pub fn deliver_inspection(
        &mut self,
        delivery: FileDelivery,
        inspection: &Inspection,
    ) -> Option<FileCompletion> {
        let result = self.finish(delivery, FileSource::Inspection(inspection))?;
        Some(self.complete(result, None))
    }

    fn finish(
        &self,
        delivery: FileDelivery,
        source: FileSource<'_>,
    ) -> Option<Result<FileOutcome, FileError>> {
        let FilePhase::Working { kind, ref path } = self.phase else {
            return None;
        };
        if delivery.kind() != kind {
            return None;
        }
        delivery.finish(self.generation, Some(path), source)
    }

    fn complete(
        &mut self,
        result: Result<FileOutcome, FileError>,
        presenter: Option<&mut Presenter>,
    ) -> FileCompletion {
        let FilePhase::Working { kind, path } = std::mem::take(&mut self.phase) else {
            unreachable!("only accepted file work can deliver a result");
        };
        let completion = match result {
            Ok(FileOutcome::Read(opened)) => Ok(FileCompletion::Opened(opened)),
            Ok(FileOutcome::Written(receipt)) => self.record(receipt, presenter),
            Err(error) => Err(error),
        };
        match completion {
            Ok(completion) => completion,
            Err(error) => {
                self.phase = FilePhase::Failed {
                    kind,
                    path: Some(path),
                    error,
                };
                FileCompletion::Failed
            }
        }
    }

    fn record(
        &mut self,
        receipt: CreateReceipt,
        presenter: Option<&mut Presenter>,
    ) -> Result<FileCompletion, FileError> {
        let presenter = presenter.ok_or(FileError::Stale)?;
        if let Some(decision) = self.decision.take() {
            match decision.written(presenter, receipt) {
                Transition::Proceed(next) => return Ok(FileCompletion::Proceed(next)),
                Transition::Confirm(decision) => self.decision = Some(decision),
                Transition::Stay => unreachable!("a save cannot cancel a decision"),
            }
        } else if receipt.record(presenter) {
            return Ok(FileCompletion::Saved);
        }
        Err(FileError::Stale)
    }
}

fn next_generation() -> u64 {
    // Two hosts can act on the same path. Their callbacks still need distinct IDs.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("file generation exhausted")
}
