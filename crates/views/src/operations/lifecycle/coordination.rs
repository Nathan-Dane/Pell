//! One window can load several files. Only an accepted picker can detach
//! a read. Save and close decisions still use the original lifecycle.
use super::{
    FileCompletion, FileDelivery, FileError, FileJob, FileKind, FileLifecycle, FilePhase, Opened,
};
use crate::operations::{Files, JobOperation, OpenId, OpenTarget, ReadOutcome, ReadSource, read};

use crate::window::{Screen, WindowSessions};

type Targets = Vec<(OpenId, OpenTarget)>;

#[must_use]
pub struct WriteWork {
    job: FileJob,
    owner: OpenId,
    targets: Targets,
}

impl WriteWork {
    pub fn execute(self, files: Files) -> FileDelivery {
        self.job.execute_with_tabs(files, self.owner, &self.targets)
    }
}

struct Request {
    id: u64,
    path: std::path::PathBuf,
    source: ReadSource,
}

#[must_use]
pub struct OpenWork {
    request: Request,
    targets: Targets,
    loaded: Option<Opened>,
}

#[must_use]
pub struct OpenReply {
    request: Request,
    outcome: Result<ReadOutcome, FileError>,
    targets: Targets,
}

impl OpenReply {
    /// A successful read still needs ownership validation in finish_open.
    pub fn succeeded(&self) -> bool {
        self.outcome.is_ok()
    }

    pub fn generation(&self) -> u64 {
        self.request.id
    }
}

/// The flag permits foreground delivery. A native modal can still veto it.
#[must_use]
pub enum OpenResult {
    Retry(OpenWork),
    Ignore,
    Failed(std::path::PathBuf, FileError),
    Opened(Opened, bool),
    Activate(OpenId, bool),
}

impl WindowSessions {
    fn targets(&self) -> Targets {
        self.items()
            .filter_map(|(id, screen)| Some((id, screen.details()?.open_target()?)))
            .collect()
    }

    /// Check the exact attempt and draft before sending any bytes to storage.
    pub fn start_write(
        &mut self,
        flow: &mut FileLifecycle,
        job: FileJob,
    ) -> Result<WriteWork, FileError> {
        let JobOperation::Write(write) = &job.operation else {
            return Err(FileError::Stale);
        };
        if !flow.working_on(&job, write.kind) {
            return Err(FileError::Stale);
        }
        let Some(owner) = self.active_id() else {
            return Err(flow.refuse(FileError::Stale));
        };
        if !self.file_source().accepts(&write.draft) {
            return Err(flow.refuse(FileError::Stale));
        }
        if self.holds_review(owner) || !self.workspace.reserve_write(job.id) {
            return Err(flow.refuse(FileError::Busy));
        }
        self.rechecks.retire();
        Ok(WriteWork {
            job,
            owner,
            targets: self.targets(),
        })
    }

    pub fn deliver_write(
        &mut self,
        flow: &mut FileLifecycle,
        delivery: FileDelivery,
    ) -> Option<(OpenId, FileCompletion)> {
        if flow.generation != delivery.id || delivery.kind() == FileKind::Open {
            return None;
        }
        let active = self.active_id();
        let owner = self.workspace.settle_write(delivery.id)?;
        let Some((_, Screen::Example(presenter))) =
            self.workspace.iter_mut().find(|(id, _)| *id == owner)
        else {
            // The original decision and its write belong to a retired session.
            // Neither may keep the replacement busy or mark it clean.
            *flow = FileLifecycle::default();
            return None;
        };
        let result = flow.deliver_document(delivery, presenter)?;
        if Some(owner) != active && matches!(result, FileCompletion::Failed) {
            self.parked.insert(owner, std::mem::take(flow));
        }
        Some((owner, result))
    }

    pub fn start_open(
        &mut self,
        flow: &mut FileLifecycle,
        job: FileJob,
    ) -> Result<OpenWork, FileError> {
        if !flow.working_on(&job, FileKind::Open) || flow.decision.is_some() {
            return Err(FileError::Stale);
        }
        let JobOperation::Read(source) = job.operation else {
            return Err(FileError::Stale);
        };
        if !source.matches(self.file_source()) {
            return Err(flow.refuse(FileError::Stale));
        }
        if !self.workspace.reserve_open(job.id) {
            return Err(flow.refuse(FileError::Busy));
        }
        flow.phase = FilePhase::Idle;
        Ok(OpenWork {
            request: Request {
                id: job.id,
                path: job.path,
                source,
            },
            targets: self.targets(),
            loaded: None,
        })
    }

    /// The worker stopped without a reply, including a failed thread start.
    pub fn fail_open(&mut self, generation: u64, path: std::path::PathBuf) -> OpenResult {
        match self.workspace.resolve_open(generation, false) {
            Some(_) => OpenResult::Failed(path, FileError::Read),
            None => OpenResult::Ignore,
        }
    }

    pub fn finish_open(&mut self, reply: OpenReply) -> OpenResult {
        let targets = self.targets();
        let OpenReply {
            request,
            outcome,
            targets: checked,
        } = reply;
        let id = request.id;
        let recheck = outcome.is_ok() && !same_targets(&checked, &targets);
        let Some(focus) = self.workspace.resolve_open(id, recheck) else {
            return OpenResult::Ignore;
        };
        // A competing read may have installed the very same object. Recheck
        // aliases off-thread, carrying the loaded session through the retry.
        if recheck {
            let loaded = match outcome {
                Ok(ReadOutcome::Opened(item)) => Some(item),
                _ => None,
            };
            return OpenResult::Retry(OpenWork {
                request,
                targets,
                loaded,
            });
        }
        let focus = focus && request.source.unchanged(self.file_source());
        match outcome {
            Ok(ReadOutcome::Opened(opened)) => OpenResult::Opened(opened, focus),
            Ok(ReadOutcome::Activate(target)) => OpenResult::Activate(target, focus),
            Err(error) => OpenResult::Failed(request.path, error),
        }
    }
}

fn same_targets(before: &[(OpenId, OpenTarget)], now: &[(OpenId, OpenTarget)]) -> bool {
    before.len() == now.len()
        && before
            .iter()
            .zip(now)
            .all(|((a, x), (b, y))| a == b && x.same_binding(y))
}

impl OpenWork {
    /// Run on the file worker, including every retry.
    pub fn execute(self, files: Files) -> OpenReply {
        let Self {
            request,
            targets,
            loaded,
        } = self;
        let outcome = read(files, &request.path, &targets, loaded);
        OpenReply {
            request,
            outcome,
            targets,
        }
    }
}

impl FileLifecycle {
    /// A supplied path goes through the same checks as a picker selection.
    pub fn open_path(
        &mut self,
        source: super::FileSource<'_>,
        path: std::path::PathBuf,
    ) -> Option<FileJob> {
        let picker = self.start_picker(FileKind::Open, source)?;
        match self.picked(picker, source, Ok::<_, ()>(Some(path)))? {
            super::PickerCompletion::Job(job) => Some(job),
            _ => None,
        }
    }

    fn working_on(&self, job: &FileJob, expected: FileKind) -> bool {
        self.generation == job.id
            && matches!(&self.phase, FilePhase::Working { kind, path } if *kind == expected && path == job.path())
    }

    fn refuse(&mut self, error: FileError) -> FileError {
        if let FilePhase::Working { kind, path } = &self.phase {
            self.phase = FilePhase::Failed {
                kind: *kind,
                path: Some(path.clone()),
                error,
            };
        }
        error
    }
}
