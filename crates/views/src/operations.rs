//! File operations retain their source and destination across native callbacks.
use crate::presentation::{
    CloseAnswer, CloseRequest, Inspection, Intent, Presenter,
    files::{CreateSequence, Draft, Files, Opened, labels},
};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

mod lifecycle;
pub use lifecycle::{FileCompletion, FileKind, FileLifecycle, FilePhase, PickerCompletion};

#[derive(Clone, Copy)]
pub enum FileSource<'a> {
    Document(&'a Presenter),
    Inspection(&'a Inspection),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileScope {
    Background,
    Panel(u64, Option<CloseRequest>),
    Confirmation(CloseRequest),
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileCommand {
    New,
    Open,
    SaveAs,
}

impl FileCommand {
    pub const ALL: [Self; 3] = [Self::New, Self::Open, Self::SaveAs];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Open => "open",
            Self::SaveAs => "save",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::New => labels::NEW,
            Self::Open => labels::OPEN,
            Self::SaveAs => labels::SAVE,
        }
    }

    pub fn shortcut_labels(self) -> &'static [&'static str] {
        labels::KEYS[self.index()]
    }

    pub fn accessible_shortcuts(self) -> &'static str {
        match (self, cfg!(target_os = "macos")) {
            (Self::New, true) => "Meta+N",
            (Self::Open, true) => "Meta+O",
            (Self::SaveAs, true) => "Meta+S Meta+Shift+S",
            (Self::New, false) => "Control+N",
            (Self::Open, false) => "Control+O",
            (Self::SaveAs, false) => "Control+S Control+Shift+S",
        }
    }

    /// Decode the key after the host has checked its platform's primary modifier.
    pub fn shortcut(key: &str, shift: bool) -> Option<Self> {
        match (key, shift) {
            ("n", false) => Some(Self::New),
            ("o", false) => Some(Self::Open),
            ("s", _) => Some(Self::SaveAs),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMenu {
    Leading,
    LeadingFallback,
    File,
}

impl FileMenu {
    pub fn leading(file_visible: bool) -> Self {
        if file_visible {
            Self::Leading
        } else {
            Self::LeadingFallback
        }
    }

    pub fn commands(
        self,
        target: FileTarget,
        source: FileSource<'_>,
        scope: FileScope,
    ) -> impl Iterator<Item = FileCommand> {
        FileCommand::ALL.into_iter().filter(move |&command| {
            let belongs = match self {
                Self::Leading => command != FileCommand::SaveAs,
                Self::LeadingFallback => true,
                Self::File => command == FileCommand::SaveAs,
            };
            belongs && target.allows(command, source, scope)
        })
    }
}

/// The New control already carries the displayed session snapshot or page.
/// A confirmation instead binds Save As to its particular pending request.
#[derive(Clone, Copy)]
pub struct FileTarget {
    scope: FileScope,
    intent: Option<Intent>,
}

impl FileTarget {
    pub fn displayed(intent: Intent) -> Self {
        Self {
            scope: FileScope::Background,
            intent: Some(intent),
        }
    }

    pub fn allows(self, command: FileCommand, current: FileSource<'_>, scope: FileScope) -> bool {
        if self.scope != scope {
            return false;
        }
        match scope {
            FileScope::Busy => false,
            FileScope::Confirmation(request) | FileScope::Panel(_, Some(request)) => {
                matches!(command, FileCommand::SaveAs)
                    && matches!(current, FileSource::Document(p)
                        if p.pending_close() == Some(request) && p.can_capture_draft())
            }
            FileScope::Background | FileScope::Panel(_, None) => {
                let Some(intent) = self.intent.filter(|i| i.is_new()) else {
                    return false;
                };
                match current {
                    FileSource::Document(p) => {
                        // A shortcut can retire preedit before Picker captures the draft.
                        // The bundled sample has no file identity even after retirement.
                        p.accepts_document_intent(intent)
                            && (matches!(command, FileCommand::New) || p.supports_files())
                    }
                    FileSource::Inspection(i) => {
                        !matches!(command, FileCommand::SaveAs) && i.accepts_new(intent)
                    }
                }
            }
        }
    }
}

impl FileSource<'_> {
    pub fn target(self, scope: FileScope) -> FileTarget {
        let intent = match scope {
            FileScope::Background | FileScope::Panel(_, None) => match self {
                Self::Document(p) => p.new_intent(),
                Self::Inspection(i) => i.new_note().activation,
            },
            _ => None,
        };
        FileTarget { scope, intent }
    }

    fn owns(self, draft: &Draft) -> bool {
        matches!(self, Self::Document(p) if p.owns_draft(draft))
    }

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

enum Operation<T> {
    Read(ReadSource),
    Create(T),
}

pub struct Picker {
    id: u64,
    operation: Operation<Draft>,
}

pub struct FileJob {
    id: u64,
    path: PathBuf,
    operation: Operation<(Draft, CreateSequence)>,
}

pub struct FileDelivery {
    id: u64,
    path: PathBuf,
    result: Completed,
}

enum Completed {
    Read(ReadSource, Result<Opened, FileError>),
    Create(Draft, CreateSequence, Result<(), FileError>),
}

pub enum FileOutcome {
    Read(Opened),
    Written(CreateReceipt),
}

/// Only a successful create can yield this single-use proof of the written bytes.
pub struct CreateReceipt {
    draft: Draft,
    path: PathBuf,
    sequence: CreateSequence,
}

impl CreateReceipt {
    /// Record the baseline without consuming any pending decision.
    #[must_use]
    pub fn record(self, presenter: &mut Presenter) -> bool {
        presenter.record_create(self.draft, self.path, self.sequence, false)
    }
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
    fn kind(&self) -> FileKind {
        match self.operation {
            Operation::Read(_) => FileKind::Open,
            Operation::Create(_) => FileKind::SaveAs,
        }
    }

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
            operation: match self.operation {
                Operation::Read(source) => Operation::Read(source),
                Operation::Create(draft) => Operation::Create((draft, CreateSequence::next())),
            },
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
            Operation::Create((draft, sequence)) => {
                let result =
                    (files.save_new)(&self.path, draft.text()).map_err(|error| {
                        match error.kind() {
                            ErrorKind::AlreadyExists => FileError::Exists,
                            ErrorKind::InvalidData => FileError::Invalid,
                            _ => FileError::Write,
                        }
                    });
                Completed::Create(draft, sequence, result)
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
    fn kind(&self) -> FileKind {
        match self.result {
            Completed::Read(..) => FileKind::Open,
            Completed::Create(..) => FileKind::SaveAs,
        }
    }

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
            Completed::Create(draft, sequence, Ok(())) if current.owns(&draft) => {
                Ok(FileOutcome::Written(CreateReceipt {
                    draft,
                    path: self.path,
                    sequence,
                }))
            }
            Completed::Create(draft, _, Err(error)) if current.accepts(&draft) => Err(error),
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

    /// A successful write can outlive both the displayed revision and its prompt.
    pub fn written(self, presenter: &mut Presenter, receipt: CreateReceipt) -> Transition {
        let exact = presenter.pending_close() == Some(self.request)
            && presenter.accepts_draft(&receipt.draft);
        let recorded =
            presenter.record_create(receipt.draft, receipt.path, receipt.sequence, exact);
        if recorded && exact {
            Transition::Proceed(self.next)
        } else {
            Transition::Confirm(self)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_sequence_cannot_complete_a_decision() {
        let mut p = Presenter::untitled();
        p.insert_source(&p.source_input().expect("input"), None, "note")
            .expect("type");
        let Transition::Confirm(decision) = Decision::start(&mut p, Continuation::Close) else {
            panic!("expected prompt")
        };
        let sequence = CreateSequence::next();
        let create = || CreateReceipt {
            draft: p.draft().expect("draft"),
            path: "fresh".into(),
            sequence,
        };
        let (first, duplicate) = (create(), create());
        assert!(first.record(&mut p));
        let request = decision.request();
        assert!(matches!(
            decision.written(&mut p, duplicate),
            Transition::Confirm(_)
        ));
        assert!(p.pending_close() == Some(request));
    }
}
