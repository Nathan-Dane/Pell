//! File operations retain their source and destination across native callbacks.
use crate::presentation::{
    CloseAnswer, CloseRequest, Inspection, Presenter,
    files::{Draft, Files, Opened, labels},
};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub enum FileSource<'a> {
    Document(&'a Presenter),
    Inspection(&'a Inspection),
}

impl FileSource<'_> {
    fn accepts(self, draft: &Draft) -> bool {
        matches!(self, Self::Document(p) if p.accepts_draft(draft))
    }
}

enum ReadSource {
    Document(Draft),
    Page(u64),
}

impl ReadSource {
    fn matches(&self, current: FileSource<'_>) -> bool {
        match self {
            Self::Document(draft) => current.accepts(draft),
            Self::Page(id) => matches!(current, FileSource::Inspection(i) if *id == i.page_id()),
        }
    }
}

enum Operation {
    Read(ReadSource),
    Create(Draft),
}

pub struct Picker {
    id: u64,
    operation: Operation,
}

pub struct FileJob {
    id: u64,
    path: PathBuf,
    operation: Operation,
}

pub struct FileDelivery {
    id: u64,
    path: PathBuf,
    result: Completed,
}

enum Completed {
    Read(ReadSource, Result<Opened, FileError>),
    Create(Draft, Result<(), FileError>),
}

pub enum FileOutcome {
    Read(Opened),
    Written(Draft, PathBuf),
}

#[derive(Debug, PartialEq, Eq)]
pub enum FileError {
    Read,
    Write,
    Exists,
    Invalid,
    Stale,
}

impl FileError {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Read => labels::ERROR,
            Self::Write => labels::WRITE,
            Self::Exists => labels::EXISTS,
            Self::Invalid => labels::INVALID,
            Self::Stale => labels::STALE,
        }
    }
}

impl Picker {
    pub fn start(id: u64, source: FileSource<'_>, save: bool) -> Option<Self> {
        let operation = match source {
            FileSource::Document(p) if save => Operation::Create(p.draft()?),
            FileSource::Document(p) if p.pending_close().is_none() => {
                Operation::Read(ReadSource::Document(p.draft()?))
            }
            FileSource::Inspection(i) if !save => Operation::Read(ReadSource::Page(i.page_id())),
            _ => return None,
        };
        Some(Self { id, operation })
    }

    /// Cancellation and superseded pickers leave the restored window alone.
    pub fn picked<E>(
        self,
        current_id: u64,
        current: FileSource<'_>,
        selected: Result<Option<PathBuf>, E>,
    ) -> Option<Result<FileJob, FileError>> {
        if self.id != current_id {
            return None;
        }
        let failure = match &self.operation {
            Operation::Read(source) if source.matches(current) => FileError::Read,
            Operation::Create(draft) if current.accepts(draft) => FileError::Write,
            _ => return None,
        };
        let path = match selected {
            Ok(path) => path?,
            Err(_) => return Some(Err(failure)),
        };
        Some(Ok(FileJob {
            id: self.id,
            path,
            operation: self.operation,
        }))
    }
}

impl FileJob {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn execute(self, files: Files) -> FileDelivery {
        let result = match self.operation {
            Operation::Read(source) => {
                Completed::Read(source, files.open(self.path.clone()).ok_or(FileError::Read))
            }
            Operation::Create(draft) => {
                let result =
                    (files.save_new)(&self.path, draft.text()).map_err(|error| {
                        match error.kind() {
                            ErrorKind::AlreadyExists => FileError::Exists,
                            ErrorKind::InvalidData => FileError::Invalid,
                            _ => FileError::Write,
                        }
                    });
                Completed::Create(draft, result)
            }
        };
        FileDelivery {
            id: self.id,
            path: self.path,
            result,
        }
    }
}

impl FileDelivery {
    /// Only a different operation keeps its busy state. A rejected result for
    /// this operation must leave the panel available for retry or cancellation.
    pub fn finish(
        self,
        id: u64,
        path: Option<&Path>,
        current: FileSource<'_>,
    ) -> Option<Result<FileOutcome, FileError>> {
        if id != self.id {
            return None;
        }
        if path != Some(self.path.as_path()) {
            return Some(Err(FileError::Stale));
        }
        Some(match self.result {
            Completed::Read(source, result) if source.matches(current) => {
                result.map(FileOutcome::Read)
            }
            Completed::Create(draft, result) if current.accepts(&draft) => {
                result.map(|()| FileOutcome::Written(draft, self.path))
            }
            _ => Err(FileError::Stale),
        })
    }
}

pub enum Continuation {
    Close,
    New,
    Open(Opened),
}

pub struct Decision {
    request: CloseRequest,
    next: Continuation,
}

#[must_use]
pub enum Transition {
    Proceed(Continuation),
    Confirm(Decision),
    Stay,
}

impl Decision {
    /// A presenter supplied at launch can already be awaiting Close or New.
    pub fn at_launch(presenter: &mut Presenter) -> Option<Self> {
        let request = presenter.pending_close()?;
        // Only the original decision owns the staged document. A presenter
        // launched without it must keep its current document.
        if request.is_open() {
            let _ = presenter.answer_open(&request, CloseAnswer::Cancel);
            return None;
        }
        let next = if request.is_new() {
            Continuation::New
        } else {
            Continuation::Close
        };
        Some(Self { request, next })
    }

    pub fn start(presenter: &mut Presenter, next: Continuation) -> Transition {
        // A repeated Close must leave the existing decision (including Open) intact.
        if presenter.pending_close().is_some() {
            return Transition::Stay;
        }
        let request = match next {
            Continuation::Close => presenter.request_close(),
            Continuation::New => presenter.request_new(),
            Continuation::Open(_) => presenter.request_open(),
        };
        match request {
            Some(request) => Transition::Confirm(Self { request, next }),
            None => Transition::Proceed(next),
        }
    }

    pub fn request(&self) -> CloseRequest {
        self.request
    }

    pub fn is_replacement(&self) -> bool {
        !matches!(self.next, Continuation::Close)
    }

    pub fn warning(&self) -> &'static str {
        self.request.warning()
    }

    pub fn answer(
        self,
        presenter: &mut Presenter,
        request: CloseRequest,
        answer: CloseAnswer,
    ) -> Transition {
        if request != self.request || presenter.pending_close() != Some(request) {
            return Transition::Confirm(self);
        }
        let leave = match self.next {
            Continuation::Close => presenter.answer_close(&request, answer),
            Continuation::New => presenter.answer_new(&request, answer),
            Continuation::Open(_) => presenter.answer_open(&request, answer),
        };
        if leave {
            Transition::Proceed(self.next)
        } else {
            Transition::Stay
        }
    }

    /// Check the binding before saved clears the presenter's pending request.
    pub fn saved(self, presenter: &mut Presenter, draft: Draft, path: PathBuf) -> Transition {
        if presenter.pending_close() == Some(self.request) && presenter.saved(draft, path) {
            Transition::Proceed(self.next)
        } else {
            Transition::Confirm(self)
        }
    }
}
