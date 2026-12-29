mod coordination;
pub(crate) use coordination::SystemOpens;
mod recheck;
pub use coordination::{OpenReply, OpenResult, OpenWork, WriteWork};
pub(crate) use recheck::Rechecks;
pub use recheck::{RecheckReply, RecheckWork};

use super::{
    Continuation, CreateReceipt, Decision, DeliveryOutcome, FileDelivery, FileError, FileJob,
    FileOutcome, FileReview, FileScope, FileSource, Picker, Transition,
};
use crate::presentation::{Inspection, Presenter, files::Opened};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Open,
    Save,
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
    Activate(super::OpenId),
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
    review: Option<FileReview>,
}

impl FileLifecycle {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn phase(&self) -> &FilePhase {
        &self.phase
    }

    pub fn review(&self) -> Option<&FileReview> {
        if matches!(self.phase, FilePhase::Failed { .. }) {
            self.review.as_ref()
        } else {
            None
        }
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
            self.review = None;
            self.phase = FilePhase::Menu;
        }
    }

    /// Retire the menu or native attempt while leaving any decision in place.
    pub fn dismiss(&mut self) {
        if !self.phase.is_busy() {
            self.review = None;
            self.phase = FilePhase::Idle;
        }
    }

    pub fn start_save(&mut self, source: FileSource<'_>) -> Result<FileJob, FileError> {
        if !matches!(self.phase, FilePhase::Idle | FilePhase::Menu) {
            return Err(FileError::Stale);
        }
        let presenter = source
            .document()
            .filter(|p| p.can_save())
            .ok_or(FileError::Stale)?;
        let path = presenter.destination().ok_or(FileError::Stale)?.to_owned();
        let draft = match presenter.draft().map_err(FileError::capture) {
            Ok(draft) => draft,
            Err(FileError::Stale) => return Err(FileError::Stale),
            Err(error) => {
                self.generation = next_generation();
                self.phase = FilePhase::Failed {
                    kind: FileKind::Save,
                    path: Some(path),
                    error,
                };
                return Err(error);
            }
        };
        let version = draft.version().ok_or(FileError::Stale)?.clone();
        let job = FileJob::replace(next_generation(), FileKind::Save, draft, path, version);
        Ok(self.start_job(job, FileKind::Save))
    }

    pub fn confirm_replace(&mut self, source: FileSource<'_>) -> Option<FileJob> {
        let review = self.review()?;
        if !review.can_replace() || !source.accepts(&review.draft) {
            return None;
        }
        let review = self.review.take()?;
        let job = FileJob::replace(
            next_generation(),
            FileKind::SaveAs,
            review.draft,
            review.path,
            review.expected?,
        );
        Some(self.start_job(job, FileKind::SaveAs))
    }

    fn start_job(&mut self, job: FileJob, kind: FileKind) -> FileJob {
        self.generation = job.id;
        self.review = None;
        self.phase = FilePhase::Working {
            kind,
            path: job.path().to_owned(),
        };
        job
    }

    pub fn start_picker(&mut self, kind: FileKind, source: FileSource<'_>) -> Option<Picker> {
        if kind == FileKind::Save
            || !matches!(self.phase, FilePhase::Menu | FilePhase::Failed { .. })
            || (self.review.is_some() && kind != FileKind::SaveAs)
        {
            return None;
        }
        let generation = next_generation();
        let picker = Picker::start(generation, source, kind == FileKind::SaveAs)?;
        self.generation = generation;
        self.phase = FilePhase::Picking(kind);
        Some(picker)
    }

    /// Whether the window still waits for this exact picker. A host checks it
    /// before a reply can change the phase, a panel or focus.
    pub fn awaits(&self, picker: &Picker) -> bool {
        picker.id == self.generation
            && matches!(self.phase, FilePhase::Picking(kind) if kind == picker.kind())
    }

    /// Resolve the current picker. Cancellation restores a review only if its
    /// prior baseline still belongs to the underlying session.
    pub fn picked<E>(
        &mut self,
        picker: Picker,
        source: FileSource<'_>,
        selected: Result<Option<PathBuf>, E>,
    ) -> Option<PickerCompletion> {
        if !self.awaits(&picker) {
            return None;
        }
        let kind = picker.kind();
        match picker.picked(self.generation, source, selected) {
            Some(Ok(job)) => Some(PickerCompletion::Job(self.start_job(job, kind))),
            Some(Err(error @ (FileError::Busy | FileError::Unavailable | FileError::Stale))) => {
                self.restore_review(source, Some((kind, error)));
                Some(PickerCompletion::Failed)
            }
            Some(Err(error)) => {
                self.review = None;
                self.phase = FilePhase::Failed {
                    kind,
                    path: None,
                    error,
                };
                Some(PickerCompletion::Failed)
            }
            None => {
                self.restore_review(source, None);
                None
            }
        }
    }

    fn restore_review(&mut self, source: FileSource<'_>, failure: Option<(FileKind, FileError)>) {
        self.generation = next_generation();
        self.phase = match &self.review {
            Some(review)
                if (review.can_replace() && source.accepts(&review.draft))
                    || (!review.can_replace() && source.owns_session(&review.draft)) =>
            {
                FilePhase::Failed {
                    kind: review.kind,
                    path: Some(review.path.clone()),
                    error: failure.map_or_else(|| review.error(), |(_, error)| error),
                }
            }
            _ => {
                self.review = None;
                match failure {
                    Some((kind, error)) => FilePhase::Failed {
                        kind,
                        path: None,
                        error,
                    },
                    None => FilePhase::Idle,
                }
            }
        };
    }

    /// Consume the matching delivery once, including a stale result for this
    /// attempt. Keep the decision available until an exact receipt completes it.
    pub fn deliver_document(
        &mut self,
        delivery: FileDelivery,
        presenter: &mut Presenter,
    ) -> Option<FileCompletion> {
        let failed = match &delivery.result {
            super::Completed::Write(job, super::WriteResult::Failed(error), _) => Some((
                delivery.owner,
                job.draft.snapshot(),
                *error,
                job.draft.create_only,
            )),
            _ => None,
        };
        let result = self.finish(delivery, FileSource::Document(presenter))?;
        if let Some((owner, snapshot, error, copying)) = failed
            && matches!(&result, Err(actual) if *actual == error)
            && matches!(
                error,
                FileError::Write
                    | FileError::Denied
                    | FileError::NoSpace
                    | FileError::InUse
                    | FileError::UnsupportedTarget
                    | FileError::CannotReplace
                    | FileError::Unclear(_)
                    | FileError::Exists
            )
        {
            presenter.note_save_failure(
                crate::presentation::files::SaveAttempt {
                    id: self.generation,
                    owner,
                    snapshot,
                    error,
                    destination: self.phase.path()?.to_owned(),
                },
                copying,
            );
        }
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
    ) -> Option<Result<DeliveryOutcome, FileError>> {
        let FilePhase::Working { kind, ref path } = self.phase else {
            return None;
        };
        if delivery.kind() != kind {
            return None;
        }
        delivery.finish_for_lifecycle(self.generation, Some(path), source)
    }

    fn complete(
        &mut self,
        result: Result<DeliveryOutcome, FileError>,
        presenter: Option<&mut Presenter>,
    ) -> FileCompletion {
        let FilePhase::Working { kind, path } = std::mem::take(&mut self.phase) else {
            unreachable!("only accepted file work can deliver a result");
        };
        let completion = match result {
            Ok(DeliveryOutcome::Activate(slot)) => Ok(FileCompletion::Activate(slot)),
            Ok(DeliveryOutcome::Finished(FileOutcome::Read(opened))) => {
                Ok(FileCompletion::Opened(opened))
            }
            Ok(DeliveryOutcome::Finished(FileOutcome::Written(receipt))) => {
                self.record(receipt, presenter)
            }
            Ok(DeliveryOutcome::Review(mut review)) => {
                let error = review.error();
                if let Some(conflict) = review.bound_conflict()
                    && let Some(presenter) = presenter
                {
                    presenter.note_disk_conflict(&review.draft, conflict);
                }
                drop(review.lease.take());
                self.review = Some(review);
                Err(error)
            }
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
