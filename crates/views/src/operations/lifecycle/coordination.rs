//! One window can load several files. Only an accepted picker can detach
//! a read. Save and close decisions still use the original lifecycle.
use super::{FileError, FileJob, FileKind, FileLifecycle, FilePhase, FileSource, Opened};
use crate::operations::{Files, JobOperation, OpenId, OpenTarget, ReadOutcome, ReadSource, read};

type Targets = Vec<(OpenId, OpenTarget)>;
const MAX_PENDING: usize = 8;

#[derive(Default)]
pub struct FileOperations {
    pending: Vec<u64>,
    abandoned: Vec<u64>,
    focus: Option<(u64, OpenId)>,
    writer: Option<OpenId>,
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

/// The flag permits foreground delivery. A native modal can still veto it.
#[must_use]
pub enum OpenResult {
    Retry(OpenWork),
    Ignore,
    Failed(std::path::PathBuf, FileError),
    Opened(Opened, bool),
    Activate(OpenId, bool),
}

impl FileOperations {
    pub fn opening(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Closing a window must not depend on a slow filesystem. Keep the
    /// worker slots charged until replies arrive if the user cancels quit.
    pub fn abandon_opens(&mut self) {
        self.yield_focus();
        self.abandoned.append(&mut self.pending);
    }

    pub fn yield_focus(&mut self) {
        self.focus = None;
    }

    /// A single checked write owns the destination checks until delivery.
    pub fn start_write(&mut self, id: OpenId) {
        assert!(!self.opening() && self.writer.is_none());
        self.writer = Some(id);
    }

    pub fn writer(&self) -> Option<OpenId> {
        self.writer
    }

    pub fn finish_write(&mut self) -> Option<OpenId> {
        self.writer.take()
    }

    pub fn start_open(
        &mut self,
        flow: &mut FileLifecycle,
        job: FileJob,
        active: OpenId,
        targets: Targets,
    ) -> Result<OpenWork, FileError> {
        let JobOperation::Read(source) = job.operation else {
            return Err(FileError::Stale);
        };
        if flow.generation != job.id
            || flow.decision.is_some()
            || !matches!(&flow.phase, FilePhase::Working { kind: FileKind::Open, path } if path == &job.path)
        {
            return Err(FileError::Stale);
        }
        self.yield_focus();
        if self.pending.len() + self.abandoned.len() >= MAX_PENDING || self.writer.is_some() {
            flow.phase = FilePhase::Failed {
                kind: FileKind::Open,
                path: Some(job.path),
                error: FileError::Busy,
            };
            return Err(FileError::Busy);
        }
        flow.phase = FilePhase::Idle;
        self.pending.push(job.id);
        self.focus = Some((job.id, active));
        Ok(OpenWork {
            request: Request {
                id: job.id,
                path: job.path,
                source,
            },
            targets,
            loaded: None,
        })
    }

    pub fn finish_open(
        &mut self,
        reply: OpenReply,
        active: OpenId,
        current: FileSource<'_>,
        targets: Targets,
    ) -> OpenResult {
        let OpenReply {
            request,
            outcome,
            targets: checked,
        } = reply;
        let id = request.id;
        let Some(index) = self.pending.iter().position(|key| *key == id) else {
            self.abandoned.retain(|key| *key != id);
            return OpenResult::Ignore;
        };
        // A competing read may have installed the very same object. Recheck
        // aliases off-thread, carrying the loaded session through the retry.
        if outcome.is_ok() && !same_targets(&checked, &targets) {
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
        self.pending.swap_remove(index);
        let focus = self.focus == Some((id, active)) && request.source.matches(current);
        if self.focus.is_some_and(|(key, _)| key == id) {
            self.yield_focus();
        }
        match outcome {
            Ok(ReadOutcome::Opened(opened)) => OpenResult::Opened(opened, focus),
            Ok(ReadOutcome::Activate(target)) => OpenResult::Activate(target, focus),
            Err(error) => OpenResult::Failed(request.path, error),
        }
    }
}

fn same_targets(before: &[(OpenId, OpenTarget)], now: &[(OpenId, OpenTarget)]) -> bool {
    before.len() == now.len()
        && before.iter().zip(now).all(|((a, x), (b, y))| {
            a == b
                && x.path == y.path
                && match (&x.version, &y.version) {
                    (None, None) => true,
                    (Some(old), Some(new)) => old.same_capture(new),
                    _ => false,
                }
        })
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
