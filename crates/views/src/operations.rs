//! File operations retain their source and destination across native callbacks.
use crate::presentation::{
    CloseAnswer, CloseRequest, Inspection, Intent, Presenter, ReadError, Rejection,
    files::{
        CheckedFiles, DiskConflict, DiskVersion, Draft, DraftTarget, Files, OpenTarget, Opened,
        SaveAttempt, WriteIdentity, WriteLease, labels,
    },
};
use crate::surface::Builtin;
use crate::tool::Tool;
use std::{
    io::ErrorKind,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};

pub use pell_actions::OpenId;
mod lifecycle;
pub(crate) use lifecycle::{Checking, Rechecks, SystemOpens};
pub use lifecycle::{CloseCheck, ClosePoll, CloseRefusal, CloseReply, CloseScope, CloseWork};
pub use lifecycle::{FileCompletion, FileKind, FileLifecycle, FilePhase, PickerCompletion};
pub use lifecycle::{OpenReply, OpenResult, OpenWork, RecheckReply, RecheckWork, WriteWork};

#[derive(Clone, Copy)]
pub enum FileSource<'a> {
    Document(&'a Presenter),
    Inspection(&'a Inspection),
    /// No document is open. Only New and Open have something to do.
    Empty,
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
    Save,
    SaveAs,
}

impl FileCommand {
    pub const ALL: [Self; 4] = [Self::New, Self::Open, Self::Save, Self::SaveAs];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Open => "open",
            Self::Save => "save",
            Self::SaveAs => "save-as",
        }
    }

    pub fn label(self) -> &'static str {
        self.tool().label()
    }

    pub fn tool(self) -> Tool {
        match self {
            Self::New => Tool::New,
            Self::Open => Tool::Open,
            Self::Save => Tool::Save,
            Self::SaveAs => Tool::SaveAs,
        }
    }

    pub fn shortcut_labels(self) -> &'static [&'static str] {
        labels::KEYS[self.index()]
    }

    pub fn accessible_shortcuts(self) -> &'static str {
        match (self, cfg!(target_os = "macos")) {
            (Self::New, true) => "Meta+N",
            (Self::Open, true) => "Meta+O",
            (Self::Save, true) => "Meta+S",
            (Self::SaveAs, true) => "Meta+Shift+S",
            (Self::New, false) => "Control+N",
            (Self::Open, false) => "Control+O",
            (Self::Save, false) => "Control+S",
            (Self::SaveAs, false) => "Control+Shift+S",
        }
    }

    /// Decode the key after the host has checked its platform's primary modifier.
    pub fn shortcut(key: &str, shift: bool) -> Option<Self> {
        match (key, shift) {
            ("n", false) => Some(Self::New),
            ("o", false) => Some(Self::Open),
            ("s", false) => Some(Self::Save),
            ("s", true) => Some(Self::SaveAs),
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
                Self::Leading => matches!(command, FileCommand::New | FileCommand::Open),
                Self::LeadingFallback => true,
                Self::File => matches!(command, FileCommand::Save | FileCommand::SaveAs),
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
    /// None when the source offered nothing or a pending request is the target.
    origin: Option<Origin>,
}

/// What a command outside a confirmation was offered for.
#[derive(Clone, Copy)]
enum Origin {
    Displayed(Intent),
    Empty,
}

impl FileTarget {
    pub fn displayed(intent: Intent) -> Self {
        Self {
            scope: FileScope::Background,
            origin: Some(Origin::Displayed(intent)),
        }
    }

    pub fn allows(self, command: FileCommand, current: FileSource<'_>, scope: FileScope) -> bool {
        if self.scope != scope {
            return false;
        }
        match scope {
            FileScope::Busy => false,
            FileScope::Confirmation(request) | FileScope::Panel(_, Some(request)) => {
                matches!(command, FileCommand::Save | FileCommand::SaveAs)
                    && matches!(current, FileSource::Document(p)
                        if p.pending_close() == Some(request) && p.can_capture_draft()
                            && (command != FileCommand::Save || p.can_save()))
            }
            FileScope::Background | FileScope::Panel(_, None) => {
                let intent = match (self.origin, current) {
                    (Some(Origin::Empty), FileSource::Empty) => {
                        return matches!(command, FileCommand::New | FileCommand::Open);
                    }
                    (Some(Origin::Displayed(intent)), _) if intent.is_new() => intent,
                    _ => return false,
                };
                match current {
                    FileSource::Document(p) => {
                        // A shortcut can retire preedit before Picker captures its target.
                        // The bundled sample has no file identity even after retirement.
                        p.accepts_document_intent(intent)
                            && match command {
                                FileCommand::New => true,
                                FileCommand::Open | FileCommand::SaveAs => p.supports_files(),
                                FileCommand::Save => p.can_save(),
                            }
                    }
                    FileSource::Inspection(i) => {
                        matches!(command, FileCommand::New | FileCommand::Open)
                            && i.accepts_new(intent)
                    }
                    FileSource::Empty => false,
                }
            }
        }
    }
}

impl<'a> FileSource<'a> {
    pub fn target(self, scope: FileScope) -> FileTarget {
        let origin = match scope {
            FileScope::Background | FileScope::Panel(_, None) => match self {
                Self::Document(p) => p.new_intent().map(Origin::Displayed),
                Self::Inspection(i) => i.new_note().activation.map(Origin::Displayed),
                Self::Empty => Some(Origin::Empty),
            },
            _ => None,
        };
        FileTarget { scope, origin }
    }

    /// The save to offer while a close or replacement waits for an answer. A
    /// known disk warning does not withhold Save, because the original may be
    /// back. The write checks it again and refuses a changed file.
    pub fn leave_save(self, request: CloseRequest) -> Option<FileCommand> {
        let scope = FileScope::Confirmation(request);
        let target = self.target(scope);
        [FileCommand::Save, FileCommand::SaveAs]
            .into_iter()
            .find(|&command| target.allows(command, self, scope))
    }

    pub fn retry(self) -> Option<&'a crate::presentation::files::SaveAttempt> {
        self.document()?.save_refusal()?.retry()
    }

    fn create_only(self) -> bool {
        self.retry().is_some()
            || self
                .document()
                .is_some_and(|p| p.protected() || p.close_copy_only())
    }

    fn evidence(self) -> Option<u64> {
        self.document()?.save_evidence()
    }

    fn last_failure(self) -> Option<u64> {
        Some(self.document()?.save_refusal()?.latest.as_ref()?.id)
    }

    fn document(self) -> Option<&'a Presenter> {
        match self {
            Self::Document(p) => Some(p),
            Self::Inspection(_) | Self::Empty => None,
        }
    }

    fn owns(self, draft: &Draft) -> bool {
        matches!(self, Self::Document(p) if p.owns_baseline(draft))
    }

    fn owns_session(self, draft: &Draft) -> bool {
        matches!(self, Self::Document(p) if p.owns_draft(draft))
    }

    fn accepts(self, draft: &Draft) -> bool {
        matches!(self, Self::Document(p) if p.accepts_draft(draft))
    }
}

enum ReadSource {
    // A native request owns no draft. Only the latest request needs an
    // origin, solely to decide whether it may take focus on delivery.
    System,
    Document(DraftTarget),
    Page(u64),
    Empty,
}

impl ReadSource {
    /// Whether the read may continue. One begun without a document captured
    /// nothing that a later arrival could make stale.
    fn matches(&self, current: FileSource<'_>) -> bool {
        matches!(self, Self::Empty | Self::System) || self.unchanged(current)
    }

    /// Whether the window still shows what the read began from. Only then can
    /// its result take focus.
    fn unchanged(&self, current: FileSource<'_>) -> bool {
        match self {
            Self::System => false, // The window retains the focus origin.
            Self::Document(target) => current.document().is_some_and(|p| p.accepts_target(target)),
            Self::Page(id) => matches!(current, FileSource::Inspection(i) if *id == i.page_id()),
            Self::Empty => matches!(current, FileSource::Empty),
        }
    }
}

enum Operation {
    Read(ReadSource),
    Create(DraftTarget),
}

impl Operation {
    /// Whether the same document or read-only view is still in front. It may
    /// have been edited, saved or paged since.
    fn began_in(&self, current: FileSource<'_>) -> bool {
        match self {
            Self::Create(target) | Self::Read(ReadSource::Document(target)) => {
                current.document().is_some_and(|p| p.owns_target(target))
            }
            Self::Read(ReadSource::Page(_)) => matches!(current, FileSource::Inspection(_)),
            Self::Read(ReadSource::System) => true,
            Self::Read(ReadSource::Empty) => matches!(current, FileSource::Empty),
        }
    }
}

pub struct Picker {
    create_only: bool,
    last_failure: Option<u64>,
    id: u64,
    operation: Operation,
}

pub struct FileJob {
    id: u64,
    path: PathBuf,
    operation: JobOperation,
}

pub struct FileDelivery {
    owner: OpenId,
    suggestion: Option<(PathBuf, Option<String>)>,
    formats: &'static [Builtin],
    id: u64,
    path: PathBuf,
    result: Completed,
}

enum JobOperation {
    Read(ReadSource),
    Write(Box<WriteJob>),
}

struct WriteJob {
    kind: FileKind,
    draft: Draft,
    replace: Option<DiskVersion>,
}

enum Completed {
    Read(ReadSource, Result<ReadOutcome, FileError>),
    Write(WriteJob, WriteResult, Option<WriteLease>),
}

pub enum FileOutcome {
    Read(Opened),
    Written(CreateReceipt),
}

enum DeliveryOutcome {
    Refused(SaveAttempt, Option<DiskVersion>, bool),
    Activate(OpenId),
    Finished(FileOutcome),
    Review(FileReview),
}

/// What a comparison found at the destination.
enum Found {
    Text(DiskVersion),
    Missing,
    /// Something is there, but its text cannot be shown.
    Unreadable,
}

impl Found {
    fn probe(checked: CheckedFiles, path: &Path) -> Result<Self, FileError> {
        let error = match checked.probe(path) {
            Ok(version) => return Ok(Self::Text(version)),
            Err(error) => error,
        };
        let finding = match error.kind() {
            ErrorKind::NotFound => Ok(Self::Missing),
            ErrorKind::InvalidData => Ok(Self::Unreadable),
            ErrorKind::Unsupported => Err(FileError::UnsupportedTarget),
            _ => return Err(FileError::refused(error)),
        };
        let _ = worker_step(|| drop(error));
        finding
    }
}

/// Captured comparison shown before a checked replace or after a conflict.
pub struct FileReview {
    kind: FileKind,
    path: PathBuf,
    draft: Draft,
    disk: Found,
    expected: Option<DiskVersion>,
    bound_conflict: bool,
    lease: Option<WriteLease>,
}

impl FileReview {
    pub fn can_replace(&self) -> bool {
        self.expected.is_some()
    }

    pub fn can_replace_for(&self, source: FileSource<'_>) -> bool {
        self.can_replace()
            && Some(self.draft.evidence()) == source.evidence()
            && !source.create_only()
            && source.accepts(&self.draft)
    }

    fn error(&self) -> FileError {
        if self.can_replace() {
            FileError::Exists
        } else if self.is_missing() {
            FileError::Missing
        } else {
            FileError::Conflict
        }
    }

    /// Nothing was at the destination, so there is no file to compare.
    pub fn is_missing(&self) -> bool {
        matches!(self.disk, Found::Missing)
    }

    fn same_text(&self) -> bool {
        self.disk() == Some(self.proposed())
    }

    /// Two identical texts look like a mistake, so say that they match. The check
    /// does not tell what else about the file changed.
    pub fn summary(&self) -> &'static str {
        match (self.can_replace(), self.same_text()) {
            (true, true) => labels::REPLACE_SAME_TEXT,
            (true, false) => labels::REPLACE_MESSAGE,
            (false, _) if self.is_missing() => labels::MISSING,
            (false, true) => labels::CONFLICT_SAME_TEXT,
            (false, false) => labels::CONFLICT,
        }
    }

    fn bound_conflict(&self) -> Option<DiskConflict> {
        self.bound_conflict.then_some(if self.is_missing() {
            DiskConflict::Missing
        } else {
            DiskConflict::Changed
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn disk(&self) -> Option<&str> {
        match &self.disk {
            Found::Text(version) => Some(version.text()),
            Found::Missing | Found::Unreadable => None,
        }
    }

    pub fn proposed(&self) -> &str {
        self.draft.text()
    }
}

enum WriteResult {
    Saved(Option<DiskVersion>),
    Review {
        disk: Found,
        expected: Option<DiskVersion>,
        bound_conflict: bool,
    },
    Failed(FileError),
}

#[cfg(test)]
thread_local! {
    static STOP_BEFORE_VERIFY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STOP_SUGGESTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// As in Storage, a panic payload can itself panic when dropped. A worker
// must still return its known outcome and release the writer in that case.
fn worker_step<T>(step: impl FnOnce() -> T) -> Result<T, ()> {
    catch_unwind(AssertUnwindSafe(step)).map_err(std::mem::forget)
}

impl WriteResult {
    fn conflict(checked: CheckedFiles, path: &Path, bound_conflict: bool) -> Self {
        Self::Review {
            disk: worker_step(|| Found::probe(checked, path).ok())
                .ok()
                .flatten()
                .unwrap_or(Found::Unreadable),
            expected: None,
            bound_conflict,
        }
    }

    fn written(
        result: Result<DiskVersion, pell_actions::files::SaveError>,
        draft: &mut Draft,
    ) -> Self {
        let version = match result {
            Ok(version) => version,
            Err(error) => return Self::Failed(FileError::publication(error)),
        };
        // Storage has reported publication. A lost verification can no longer
        // be treated as a refusal or authorize a new baseline.
        let verified = worker_step(|| {
            #[cfg(test)]
            assert!(
                !STOP_BEFORE_VERIFY.replace(false),
                "stopped before verification"
            );
            if let Some(write) = &mut draft.write {
                write.unchanged = write
                    .ordinary
                    .as_ref()
                    .is_some_and(|prior| prior.text() == version.text());
            }
            draft.verify_write(&version)
        });
        match verified {
            Ok(true) => Self::Saved(Some(version)),
            Ok(false) => Self::Failed(FileError::Unclear(SaveCause::Other(ErrorKind::InvalidData))),
            Err(_) => Self::Failed(FileError::Unclear(SaveCause::Other(ErrorKind::Other))),
        }
    }
}

/// Single-use proof of the bytes saved for a captured session and baseline.
pub struct CreateReceipt {
    formats: &'static [Builtin],
    draft: Draft,
    path: PathBuf,
    version: Option<DiskVersion>,
    _lease: WriteLease,
}

impl CreateReceipt {
    /// Record the baseline without consuming any pending decision.
    #[must_use]
    pub fn record(self, presenter: &mut Presenter) -> bool {
        self.record_for_decision(presenter, false)
    }

    fn record_for_decision(self, presenter: &mut Presenter, exact: bool) -> bool {
        presenter.record_save(self.draft, self.path, self.version, self.formats, exact)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveCause {
    NoSpace,
    Denied,
    InUse,
    CannotReplace,
    NameTaken,
    Other(ErrorKind),
}

impl From<ErrorKind> for SaveCause {
    fn from(kind: ErrorKind) -> Self {
        match kind {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Self::NoSpace,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::Denied,
            ErrorKind::ResourceBusy | ErrorKind::ExecutableFileBusy | ErrorKind::WouldBlock => {
                Self::InUse
            }
            ErrorKind::Unsupported => Self::CannotReplace,
            ErrorKind::AlreadyExists => Self::NameTaken,
            _ => Self::Other(kind),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileError {
    Busy,
    Unavailable,
    Gone,
    EarlierVersion,
    UnsupportedFile,
    ChangedWhileOpening,
    Ambiguous,
    Read,
    Write,
    NoSpace,
    Denied,
    InUse,
    CannotReplace,
    /// Publication started. Keep the underlying cause even when the outcome is unknown.
    Unclear(SaveCause),
    Exists,
    Conflict,
    /// The compared or bound file is no longer at its path.
    Missing,
    /// Something is at a new destination, but it cannot be compared.
    Unreadable,
    /// The destination is a link, a folder or another item Pell never replaces.
    UnsupportedTarget,
    /// The destination is this tab's own file under another name.
    OwnMoved,
    OpenElsewhere,
    /// Another tab could already have the destination.
    Unverified,
    Invalid,
    Stale,
}

impl FileError {
    fn capture(error: Rejection) -> Self {
        match error {
            Rejection::Busy => Self::Busy,
            Rejection::Unavailable => Self::Unavailable,
            Rejection::Stale => Self::Stale,
            _ => Self::Write,
        }
    }

    pub(crate) fn offers_copy(self) -> bool {
        matches!(
            self,
            Self::Write
                | Self::Denied
                | Self::NoSpace
                | Self::InUse
                | Self::UnsupportedTarget
                | Self::CannotReplace
                | Self::Unclear(_)
                | Self::Exists
        )
    }

    fn publication(error: pell_actions::files::SaveError) -> Self {
        let classified = Self::classify(&error);
        // A custom I/O error may panic on drop. Preserve the result already
        // reported by Storage, particularly a possible publication.
        let _ = worker_step(|| drop(error));
        classified
    }

    fn classify(error: &pell_actions::files::SaveError) -> Self {
        if error.may_have_published() {
            Self::Unclear(error.kind().into())
        } else {
            Self::write(error.kind())
        }
    }

    fn refused(error: std::io::Error) -> Self {
        Self::publication(pell_actions::files::SaveError::refused(error))
    }

    fn write(kind: ErrorKind) -> Self {
        match SaveCause::from(kind) {
            SaveCause::NoSpace => Self::NoSpace,
            SaveCause::Denied => Self::Denied,
            SaveCause::InUse => Self::InUse,
            SaveCause::CannotReplace => Self::CannotReplace,
            SaveCause::NameTaken => Self::Exists,
            SaveCause::Other(ErrorKind::InvalidData) => Self::Invalid,
            SaveCause::Other(_) => Self::Write,
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            Self::Busy => labels::SAVE_BUSY,
            Self::Unavailable => labels::SAVE_UNAVAILABLE,
            Self::Ambiguous => labels::AMBIGUOUS,
            Self::Read => labels::ERROR,
            Self::Gone => labels::GONE,
            Self::EarlierVersion => labels::EARLIER_VERSION,
            Self::UnsupportedFile => crate::en::UNSUPPORTED,
            Self::ChangedWhileOpening => crate::en::CHANGED,
            Self::Write => labels::WRITE,
            Self::NoSpace => labels::NO_SPACE,
            Self::Denied => labels::DENIED,
            Self::InUse => labels::IN_USE,
            Self::CannotReplace => labels::UNSAFE_REPLACE,
            Self::Unclear(SaveCause::NameTaken) => labels::UNCLEAR_COLLISION,
            Self::Unclear(SaveCause::NoSpace) => labels::UNCLEAR_SPACE,
            Self::Unclear(SaveCause::Denied) => labels::UNCLEAR_DENIED,
            Self::Unclear(SaveCause::InUse) => labels::UNCLEAR_IN_USE,
            Self::Unclear(SaveCause::CannotReplace) => labels::UNCLEAR_REPLACE,
            Self::Unclear(_) => labels::UNCLEAR_SAVE,
            Self::Exists => labels::EXISTS,
            Self::Conflict => labels::CONFLICT,
            Self::Missing => labels::MISSING,
            Self::Unreadable => labels::UNREADABLE,
            Self::UnsupportedTarget => labels::UNSUPPORTED_TARGET,
            Self::OwnMoved => labels::OWN_MOVED,
            Self::OpenElsewhere => labels::OPEN_ELSEWHERE,
            Self::Unverified => labels::UNVERIFIED,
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
            FileSource::Document(p) if save => Operation::Create(p.draft_target()?),
            FileSource::Document(p) if p.pending_close().is_none() => {
                Operation::Read(ReadSource::Document(p.draft_target()?))
            }
            FileSource::Inspection(i) if !save => Operation::Read(ReadSource::Page(i.page_id())),
            FileSource::Empty if !save => Operation::Read(ReadSource::Empty),
            _ => return None,
        };

        Some(Self {
            id,
            operation,
            last_failure: source.last_failure(),
            create_only: source.create_only(),
        })
    }

    /// Cancellation and superseded pickers leave the restored window alone. A
    /// file chosen after the same document changed must be chosen again.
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
            Operation::Create(target)
                if current.document()?.accepts_target(target)
                    && current.last_failure() == self.last_failure =>
            {
                FileError::Write
            }
            operation => {
                let lost = matches!(selected, Ok(Some(_))) && operation.began_in(current);
                return lost.then_some(Err(FileError::Stale));
            }
        };
        let path = match selected {
            Ok(path) => path?,
            Err(_) => return Some(Err(failure)),
        };
        Some(Ok(FileJob {
            id: self.id,
            path,
            operation: match self.operation {
                Operation::Read(source) => JobOperation::Read(source),
                Operation::Create(target) => JobOperation::Write(Box::new(WriteJob {
                    kind: FileKind::SaveAs,
                    draft: match current.document()?.draft() {
                        Ok(mut draft) => {
                            draft.create_only = self.create_only
                                || current.create_only()
                                || target.evidence != draft.evidence();
                            draft
                        }
                        Err(error) => return Some(Err(FileError::capture(error))),
                    },
                    replace: None,
                })),
            },
        }))
    }
}

#[test]
fn canceled_save_as_picker_errors_and_open_never_capture_a_draft() {
    use crate::presentation::files::DRAFT_CAPTURES;

    let mut p = Presenter::untitled();
    p.insert_source(&p.source_input().expect("source"), None, "draft")
        .expect("insert");
    let source = FileSource::Document(&p);
    DRAFT_CAPTURES.set(0);
    assert!(matches!(
        FileLifecycle::default().start_save(source),
        Err(FileError::Stale)
    ));
    let picker = Picker::start(1, source, true).expect("save as");
    assert!(picker.picked(1, source, Ok::<_, ()>(None)).is_none());
    for (save, error) in [(true, FileError::Write), (false, FileError::Read)] {
        let picker = Picker::start(1, source, save).expect("picker");
        assert!(matches!(picker.picked(1, source, Err(())), Some(Err(e)) if e == error));
    }

    let files = Files {
        formats: &[],
        inspect: |_| Inspection::new(|_| Err(ReadError::Failed)),
        checked: pell_actions::files::CheckedFiles::CreateOnly(|_, _| unreachable!()),
    };
    let other = OpenId::new();
    let open = || {
        Picker::start(2, source, false)
            .expect("open")
            .picked(2, source, Ok::<_, ()>(Some("note".into())))
            .expect("current picker")
            .expect("open job")
    };
    let path = Some(Path::new("note"));
    assert!(matches!(
        open().execute(files).finish(2, path, source),
        Some(Err(FileError::Read))
    ));
    assert!(matches!(
        open()
            .execute_with_tabs(files, OpenId::new(), &[(other, PathBuf::from("note").into())])
            .finish_for_lifecycle(2, path, source),
        Some(Ok(DeliveryOutcome::Activate(id))) if id == other
    ));
    assert_eq!(DRAFT_CAPTURES.get(), 0);
}

#[test]
fn composition_started_after_picker_creation_blocks_save_as_and_open_delivery() {
    use crate::presentation::files::DRAFT_CAPTURES;

    let mut p = Presenter::untitled();
    let source = FileSource::Document(&p);
    DRAFT_CAPTURES.set(0);
    let save = Picker::start(1, source, true).expect("save as");
    let selected = || Ok::<_, ()>(Some("note".into()));
    let delivery = Picker::start(2, source, false)
        .expect("open")
        .picked(2, source, selected())
        .expect("current picker")
        .expect("open job")
        .execute(Files {
            formats: &[],
            inspect: |_| Inspection::new(|_| Err(ReadError::Failed)),
            checked: pell_actions::files::CheckedFiles::CreateOnly(|_, _| unreachable!()),
        });

    p.mark_source(&p.source_input().expect("input"), None, "日", None)
        .expect("preedit");
    let current = FileSource::Document(&p);
    assert!(matches!(
        save.picked(1, current, selected()),
        Some(Err(FileError::Stale))
    ));
    assert!(matches!(
        delivery.finish(2, Some(Path::new("note")), current),
        Some(Err(FileError::Stale))
    ));
    assert_eq!(DRAFT_CAPTURES.get(), 0);
}

#[test]
fn checked_writes_only_materialize_the_draft_for_review() {
    use crate::presentation::files::DRAFT_CAPTURES;

    let mut p = Presenter::untitled();
    p.insert_source(&p.source_input().expect("source"), None, "draft")
        .expect("insert");
    let mut files = Files {
        formats: &[],
        inspect: |_| unreachable!(),
        checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
            same_object: |_, _| Ok(false),
            same_destination: |a, b| Ok(a == b),
            probe: |_| Ok(DiskVersion::fixture("outside", 0)),
            create: |_, _| Ok(DiskVersion::fixture("draft", 0)),
            replace: |_, _, _| Ok(DiskVersion::fixture("draft", 0)),
        }),
    };
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let source = FileSource::Document(&p);
    DRAFT_CAPTURES.set(0);
    let stale = Picker::start(1, source, true).expect("earlier picker");
    let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
    assert_eq!(DRAFT_CAPTURES.get(), 0);
    let Some(PickerCompletion::Job(create)) =
        flow.picked(picker, source, Ok::<_, ()>(Some("note".into())))
    else {
        panic!("save as job");
    };
    assert_eq!(DRAFT_CAPTURES.get(), 1);
    let deliver = |flow: &mut FileLifecycle, p: &mut Presenter, job: FileJob| {
        let delivery = job.execute(files);
        assert!(matches!(&delivery.result,
            Completed::Write(job, WriteResult::Saved(Some(_)), Some(_)) if !job.draft.is_materialized()));
        assert!(matches!(
            flow.deliver_document(delivery, p),
            Some(FileCompletion::Saved)
        ));
    };
    deliver(&mut flow, &mut p, create);
    // Recording the save retires the baseline without changing the revision.
    let selected = Ok::<_, ()>(Some("other".into()));
    assert!(matches!(
        stale.picked(1, FileSource::Document(&p), selected),
        Some(Err(FileError::Stale))
    ));
    assert_eq!(DRAFT_CAPTURES.get(), 1);
    let replace = flow
        .start_save(FileSource::Document(&p))
        .expect("direct save");
    deliver(&mut flow, &mut p, replace);

    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.replace = |_, _, _| Err(ErrorKind::AlreadyExists.into());
    let conflict = flow
        .start_save(FileSource::Document(&p))
        .expect("direct save")
        .execute(files);
    assert!(matches!(&conflict.result,
        Completed::Write(job, WriteResult::Review { .. }, Some(_)) if job.draft.is_materialized()));
    // Both targets still have the current revision when the bound conflict arrives.
    let source = FileSource::Document(&p);
    DRAFT_CAPTURES.set(0);
    let save_as = Picker::start(3, source, true).expect("pending Save As");
    let other = OpenId::new();
    let activation = Picker::start(4, source, false)
        .expect("pending Open")
        .picked(4, source, Ok::<_, ()>(Some("other".into())))
        .expect("current picker")
        .expect("open job")
        .execute_with_tabs(
            files,
            OpenId::new(),
            &[(other, PathBuf::from("other").into())],
        );
    assert!(
        matches!(activation.result, Completed::Read(_, Ok(ReadOutcome::Activate(id, _))) if id == other)
    );
    assert!(matches!(
        flow.deliver_document(conflict, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(flow.review().expect("comparison").proposed(), "draft");
    assert!(p.disk_warning().is_some());
    let current = FileSource::Document(&p);
    assert!(matches!(
        save_as.picked(3, current, Ok::<_, ()>(Some("copy".into()))),
        Some(Err(FileError::Stale))
    ));
    assert!(matches!(
        activation.finish_for_lifecycle(4, Some(Path::new("other")), current),
        Some(Err(FileError::Stale))
    ));
    assert_eq!(DRAFT_CAPTURES.get(), 0);
}

#[test]
fn receipt_for_an_unread_draft_cannot_bind_a_destination() {
    let mut p = Presenter::untitled();
    for version in [None, Some(DiskVersion::fixture(String::new(), 0))] {
        let draft = p.draft().expect("draft");
        let receipt = CreateReceipt {
            formats: &[],
            _lease: draft.try_write().expect("available gate"),
            draft,
            path: "unwritten".into(),
            version,
        };
        assert!(!receipt.record(&mut p));
        assert!(p.destination().is_none());
    }
}

#[test]
fn review_text_and_a_different_capture_cannot_prove_a_checked_write() {
    let mut p = Presenter::untitled();
    let mut draft = p.draft().expect("draft");
    assert_eq!(draft.text(), "");
    assert!(draft.verify_write(&DiskVersion::fixture(String::new(), 0)));
    let receipt = CreateReceipt {
        formats: &[],
        _lease: draft.try_write().expect("available gate"),
        draft,
        path: "unwritten".into(),
        version: Some(DiskVersion::fixture(String::new(), 0)),
    };
    assert!(!receipt.record(&mut p));
    assert!(p.destination().is_none());
}

fn resolve_open(
    checked: CheckedFiles,
    selected: &Path,
    active: Option<OpenId>,
    tabs: &[(OpenId, OpenTarget)],
    write: Option<&WriteJob>,
) -> Result<Option<OpenId>, FileError> {
    use pell_actions::files::{Intent, Resolution, ResolveError};
    let intent = match write {
        None => Intent::Open,
        Some(job) => Intent::Write {
            bound: job.draft.version().and(job.draft.destination()),
        },
    };
    Resolution::new(selected, tabs, intent)
        .execute(checked)
        .map_err(|error| match error {
            ResolveError::EarlierVersion => FileError::EarlierVersion,
            ResolveError::Unverified => FileError::Unverified,
            ResolveError::Target(ErrorKind::Unsupported) => FileError::UnsupportedTarget,
            ResolveError::Target(kind) => FileError::write(kind),
            ResolveError::Held(id) if Some(id) == active => FileError::OwnMoved,
            ResolveError::Held(_) | ResolveError::Competing => FileError::OpenElsewhere,
            ResolveError::Ambiguous => FileError::Ambiguous,
        })
}

enum ReadOutcome {
    Activate(OpenId, Option<Opened>),
    Opened(Opened),
}

fn read(
    files: Files,
    path: &Path,
    tabs: &[(OpenId, OpenTarget)],
    loaded: Option<Opened>,
) -> Result<ReadOutcome, FileError> {
    let owner = resolve_open(files.checked, path, None, tabs, None)?;
    if loaded.is_none()
        && let Some(id) = owner
    {
        return Ok(ReadOutcome::Activate(id, None));
    }
    let item = match loaded {
        Some(item) => item,
        None => files.open_checked(path.to_owned()).map_err(read_error)?,
    };
    let owner = match &item {
        Opened::Editable(p) => p
            .file_details()
            .and_then(|d| d.open_target())
            .ok_or(FileError::Unverified)?
            .loaded_owner(tabs, owner)
            .map_err(owner_error)?,
        Opened::ReadOnly(_) => owner,
    };
    Ok(match owner {
        Some(id) => ReadOutcome::Activate(id, Some(item)),
        None => ReadOutcome::Opened(item),
    })
}

fn owner_error(error: pell_actions::files::ResolveError) -> FileError {
    use pell_actions::files::ResolveError;
    match error {
        ResolveError::EarlierVersion => FileError::EarlierVersion,
        ResolveError::Ambiguous => FileError::Ambiguous,
        _ => FileError::Unverified,
    }
}

fn read_error(error: ReadError) -> FileError {
    match error {
        ReadError::Failed => FileError::Read,
        ReadError::Unsupported => FileError::UnsupportedFile,
        ReadError::Changed => FileError::ChangedWhileOpening,
    }
}

impl FileJob {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn replace(id: u64, kind: FileKind, draft: Draft, path: PathBuf, version: DiskVersion) -> Self {
        Self {
            id,
            path,
            operation: JobOperation::Write(Box::new(WriteJob {
                kind,
                draft,
                replace: Some(version),
            })),
        }
    }

    pub fn execute(self, files: Files) -> FileDelivery {
        self.execute_with_tabs(files, OpenId::new(), &[])
    }

    pub fn is_open(&self) -> bool {
        matches!(self.operation, JobOperation::Read(_))
    }

    /// Keep file mutations serialized until delivery. Positions may change.
    pub fn execute_with_tabs(
        self,
        files: Files,
        active: OpenId,
        tabs: &[(OpenId, OpenTarget)],
    ) -> FileDelivery {
        let result = match self.operation {
            JobOperation::Read(source) => {
                Completed::Read(source, read(files, &self.path, tabs, None))
            }
            JobOperation::Write(mut job) => {
                job.draft.write = Some(WriteIdentity {
                    id: self.id,
                    owner: active,
                    ordinary: if job.kind == FileKind::Save {
                        job.replace.clone()
                    } else {
                        None
                    },
                    unchanged: false,
                });
                let lease = job.draft.try_write();
                // Storage classifies failures across publication. Keep the
                // request and lease outside any fallible worker preparation.
                let result = worker_step(|| {
                    match resolve_open(files.checked, &self.path, Some(active), tabs, Some(&job)) {
                        Err(error) => WriteResult::Failed(error),
                        Ok(Some(id)) if id != active => {
                            WriteResult::Failed(FileError::OpenElsewhere)
                        }
                        _ if lease.is_some() => job.execute(files, &self.path),
                        _ => WriteResult::Failed(FileError::Stale),
                    }
                })
                .unwrap_or(WriteResult::Failed(FileError::Write));
                if matches!(result, WriteResult::Review { .. }) {
                    // Failure to prepare display text cannot undo a comparison.
                    let _ = worker_step(|| job.draft.text());
                }
                Completed::Write(*job, result, lease)
            }
        };
        let suggestion = match &result {
            Completed::Write(_, WriteResult::Failed(error), _) if error.offers_copy() => {
                worker_step(|| {
                    #[cfg(test)]
                    assert!(!STOP_SUGGESTION.replace(false), "stopped suggesting a name");
                    pell_actions::files::suggest_copy(&self.path)
                })
                .ok()
                .flatten()
            }
            _ => None,
        };
        FileDelivery {
            owner: active,
            suggestion,
            formats: files.formats,
            id: self.id,
            path: self.path,
            result,
        }
    }
}

impl WriteJob {
    fn is_bound_destination(&self, checked: CheckedFiles, path: &Path) -> Result<bool, FileError> {
        let Some(bound) = self.draft.destination() else {
            return Ok(false);
        };
        checked
            .same_destination(bound, path)
            .map(|same| same || bound == path)
            .map_err(FileError::refused)
    }

    fn review(&self, checked: CheckedFiles, path: &Path, bound: bool) -> WriteResult {
        use WriteResult::{Failed, Review};
        if bound && self.draft.version().is_none() {
            return Failed(FileError::Write);
        }
        let disk = match Found::probe(checked, path) {
            Ok(Found::Text(_) | Found::Unreadable) if self.draft.create_only => {
                return Failed(FileError::Exists);
            }
            Ok(Found::Text(disk)) => disk,
            // The draft is not at fault, and nothing here can be compared.
            Ok(Found::Unreadable) if !bound => return Failed(FileError::Unreadable),
            Ok(disk) => {
                return Review {
                    disk,
                    expected: None,
                    bound_conflict: bound,
                };
            }
            Err(error) => return Failed(error),
        };
        // A probe supplies comparison text, but only the captured version
        // authorizes replacement of the bound destination.
        let expected = if bound {
            self.draft
                .version()
                .filter(|prior| self.draft.disk_conflict.is_none() && prior.text() == disk.text())
                .cloned()
        } else {
            Some(disk.clone())
        };
        Review {
            bound_conflict: bound && expected.is_none(),
            disk: Found::Text(disk),
            expected,
        }
    }

    fn execute(&mut self, files: Files, path: &Path) -> WriteResult {
        use WriteResult::{Failed, Saved};
        let checked = files.checked;
        if let Some(create) = checked.create_only() {
            if self.replace.is_some() || self.draft.version().is_some() {
                return Failed(FileError::Write);
            }
            return match create(path, self.draft.text()) {
                Ok(()) => Saved(None),
                Err(error) => Failed(FileError::refused(error)),
            };
        };
        let bound = if self.kind == FileKind::Save {
            true
        } else {
            match self.is_bound_destination(checked, path) {
                Ok(bound) => bound,
                Err(error) => return Failed(error),
            }
        };
        if let Some(expected) = &self.replace {
            // After a conflict, this is still the version last saved here. It
            // succeeds only if that exact file is back.
            if bound
                && self
                    .draft
                    .version()
                    .is_none_or(|prior| !prior.same_capture(expected))
            {
                return Failed(FileError::Stale);
            }
            let result = checked
                .publish(path, Some(expected), self.draft.parts())
                .execute();
            if matches!(&result, Err(error) if !error.may_have_published() && matches!(error.kind(), ErrorKind::AlreadyExists | ErrorKind::NotFound))
            {
                self.draft.found_missing =
                    bound && matches!(&result, Err(error) if error.kind() == ErrorKind::NotFound);
                let _ = worker_step(|| drop(result));
                return WriteResult::conflict(checked, path, bound);
            }
            return WriteResult::written(result, &mut self.draft);
        }
        if bound {
            let review = self.review(checked, path, bound);
            // Save As may create a missing file again. Creation never replaces
            // a file that has appeared since.
            if !matches!(
                review,
                WriteResult::Review {
                    disk: Found::Missing,
                    ..
                }
            ) {
                return review;
            }
            // A later refusal or a competitor taking the name cannot undo
            // this finding or turn this creation into a replacement.
            self.draft.found_missing = true;
            self.draft.create_only = true;
        }
        match checked.publish(path, None, self.draft.parts()).execute() {
            Err(error)
                if !self.draft.create_only
                    && !error.may_have_published()
                    && error.kind() == ErrorKind::AlreadyExists =>
            {
                let _ = worker_step(|| drop(error));
                match self.is_bound_destination(checked, path) {
                    Ok(bound) => self.review(checked, path, bound),
                    Err(error) => Failed(error),
                }
            }
            result => WriteResult::written(result, &mut self.draft),
        }
    }
}

impl FileDelivery {
    // A successful create can be the first evidence that the bound
    // original was missing. Recording the receipt clears disk warnings.
    fn found_missing_original(&self) -> bool {
        matches!(&self.result, Completed::Write(job, ..) if job.draft.found_missing)
    }

    /// Let host tests inject a publication error into a rejected write.
    #[cfg(feature = "test-support")]
    pub fn with_write_failure(mut self, cause: FileError) -> Self {
        let Completed::Write(_, WriteResult::Failed(error), _) = &mut self.result else {
            panic!("expected a rejected write");
        };
        *error = cause;
        self
    }

    fn kind(&self) -> FileKind {
        match self.result {
            Completed::Read(..) => FileKind::Open,
            Completed::Write(ref job, ..) => job.kind,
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
        self.finish_for_lifecycle(id, path, current)
            .map(|result| match result? {
                DeliveryOutcome::Refused(attempt, ..) => Err(attempt.error),
                DeliveryOutcome::Activate(_) => Err(FileError::Stale),
                DeliveryOutcome::Finished(outcome) => Ok(outcome),
                DeliveryOutcome::Review(review) => Err(review.error()),
            })
    }

    fn finish_for_lifecycle(
        self,
        id: u64,
        path: Option<&Path>,
        current: FileSource<'_>,
    ) -> Option<Result<DeliveryOutcome, FileError>> {
        if id != self.id {
            return None;
        }
        if path != Some(self.path.as_path()) {
            return Some(Err(FileError::Stale));
        }
        Some(match self.result {
            Completed::Read(source, result) if source.matches(current) => {
                result.map(|outcome| match outcome {
                    ReadOutcome::Activate(id, _) => DeliveryOutcome::Activate(id),
                    ReadOutcome::Opened(item) => DeliveryOutcome::Finished(FileOutcome::Read(item)),
                })
            }
            Completed::Write(job, result, lease) => match result {
                WriteResult::Saved(version) if current.owns(&job.draft) => Ok(
                    DeliveryOutcome::Finished(FileOutcome::Written(CreateReceipt {
                        formats: self.formats,
                        draft: job.draft,
                        path: self.path,
                        version,
                        _lease: lease.expect("a successful write owns its gate"),
                    })),
                ),
                WriteResult::Review {
                    disk,
                    expected,
                    bound_conflict,
                } if current.owns(&job.draft)
                    && (expected.is_none() || current.accepts(&job.draft)) =>
                {
                    // A spelling alias never changes the path tied to the
                    // original authority. Show and submit that exact path.
                    let path = match (job.draft.version(), &expected) {
                        (Some(prior), Some(token)) if prior.same_capture(token) => job
                            .draft
                            .destination()
                            .expect("a bound version has a path")
                            .to_owned(),
                        _ => self.path,
                    };
                    Ok(DeliveryOutcome::Review(FileReview {
                        kind: job.kind,
                        path,
                        draft: job.draft,
                        disk,
                        expected,
                        bound_conflict,
                        lease,
                    }))
                }
                WriteResult::Failed(error) if current.owns(&job.draft) => {
                    Ok(DeliveryOutcome::Refused(
                        SaveAttempt {
                            id: self.id,
                            owner: self.owner,
                            snapshot: job.draft.snapshot(),
                            error,
                            destination: self.path,
                            suggestion: self.suggestion,
                        },
                        job.replace,
                        job.draft.found_missing,
                    ))
                }
                _ => Err(FileError::Stale),
            },
            _ => Err(FileError::Stale),
        })
    }
}

/// New and Open with file support keep the previous note in its tab.
/// Any future replacement of a file must first use the shared close check,
/// attempt-bound recovery question and final verification.
pub enum Continuation {
    Close,
    New,
    Open(Opened),
}

pub struct Decision {
    request: CloseRequest,
    // Only this displayed question can wait for its replacement.
    renewing: Option<(std::time::Instant, CloseRequest)>,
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
        Some(Self {
            request,
            next,
            renewing: None,
        })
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
            Some(request) => Transition::Confirm(Self {
                request,
                next,
                renewing: None,
            }),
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
        let Some(fresh) = presenter.refresh_close(request) else {
            return Transition::Stay;
        };
        if fresh != request {
            return Transition::Confirm(Self {
                request: fresh,
                renewing: None,
                next: self.next,
            });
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
        let live = presenter.pending_close() == Some(self.request);
        let exact = live && presenter.accepts_draft(&receipt.draft);
        let recorded = receipt.record_for_decision(presenter, exact);
        if recorded && live && presenter.newer_input(self.request) {
            // Restarting the question would retire a live composition. This
            // also drops any staged New or Open along with the old question.
            presenter.retire_close();
            Transition::Stay
        } else if recorded && exact {
            Self::start(presenter, self.next)
        } else {
            Transition::Confirm(self)
        }
    }
}

#[test]
fn save_causes_survive_an_unclear_publication() {
    use pell_actions::files::SaveError;
    for (kind, reason) in [
        (ErrorKind::StorageFull, FileError::NoSpace),
        (ErrorKind::QuotaExceeded, FileError::NoSpace),
        (ErrorKind::PermissionDenied, FileError::Denied),
        (ErrorKind::ReadOnlyFilesystem, FileError::Denied),
        (ErrorKind::ResourceBusy, FileError::InUse),
        (ErrorKind::Unsupported, FileError::CannotReplace),
    ] {
        assert_eq!(
            FileError::publication(SaveError::refused(kind.into())),
            reason
        );
        let unclear = FileError::publication(SaveError::unclear(kind.into()));
        assert_eq!(unclear, FileError::Unclear(kind.into()));
        assert!(unclear.message().ends_with(labels::UNCLEAR_SAVE));
        assert_ne!(unclear.message(), labels::UNCLEAR_SAVE);
    }
}

#[cfg(test)]
mod stopped_writer {
    use super::*;
    use crate::window::{Screen, WindowSessions};

    fn files() -> Files {
        Files {
            formats: &[],
            inspect: |_| unreachable!(),
            checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
                same_object: |_, _| Ok(false),
                same_destination: |a, b| Ok(a == b),
                probe: |_| Ok(DiskVersion::fixture("outside", 3)),
                create: |_, _| Ok(DiskVersion::settled_fixture("one", 1)),
                replace: |_, _, _| unreachable!(),
            }),
        }
    }

    fn write(w: &mut WindowSessions, flow: &mut FileLifecycle, path: &str) -> WriteWork {
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, w.file_source())
            .expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, w.file_source(), Ok::<_, ()>(Some(path.into())))
        else {
            panic!("job")
        };
        w.start_write(flow, job).expect("writer")
    }

    #[test]
    fn a_stopped_probe_preserves_the_comparison_even_if_its_payload_panics_on_drop() {
        struct Payload;
        impl Drop for Payload {
            fn drop(&mut self) {
                panic!("panic while dropping a panic");
            }
        }
        let mut backend = files();
        let CheckedFiles::Fixture(f) = &mut backend.checked else {
            unreachable!()
        };
        f.probe = |_| std::panic::panic_any(Payload);
        assert!(matches!(
            WriteResult::conflict(backend.checked, Path::new("bound"), true),
            WriteResult::Review {
                disk: Found::Unreadable,
                expected: None,
                bound_conflict: true
            }
        ));
    }

    #[derive(Debug)]
    struct DropError;

    impl std::fmt::Display for DropError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("custom error")
        }
    }

    impl std::error::Error for DropError {}

    impl Drop for DropError {
        fn drop(&mut self) {
            panic!("custom error destructor");
        }
    }

    #[test]
    fn a_missing_probe_survives_a_panicking_error_destructor() {
        let mut backend = files();
        let CheckedFiles::Fixture(f) = &mut backend.checked else {
            unreachable!()
        };
        f.probe = |_| Err(std::io::Error::new(ErrorKind::NotFound, DropError));
        assert!(matches!(
            WriteResult::conflict(backend.checked, Path::new("bound"), true),
            WriteResult::Review {
                disk: Found::Missing,
                expected: None,
                bound_conflict: true
            }
        ));
    }

    #[test]
    fn stopped_worker_delivers_once_and_preserves_known_outcomes_and_newer_text() {
        for stop in [
            "preparation",
            "verification",
            "suggestion",
            "drop_refusal",
            "drop_unclear",
            "unclear",
        ] {
            let mut p = Presenter::untitled();
            p.insert_source(&p.source_input().expect("source"), None, "one")
                .expect("edit");
            let mut w = WindowSessions::new(Screen::Example(p));
            let owner = w.active_id().expect("owner");
            let mut flow = FileLifecycle::default();
            let work = write(&mut w, &mut flow, "first");
            let id = flow.generation();
            let mut backend = files();
            let CheckedFiles::Fixture(f) = &mut backend.checked else {
                unreachable!()
            };
            let expected = match stop {
                "preparation" => {
                    f.create = |_, _| panic!("stopped before writing");
                    FileError::Write
                }
                "verification" => {
                    STOP_BEFORE_VERIFY.set(true);
                    FileError::Unclear(SaveCause::Other(ErrorKind::Other))
                }
                "drop_refusal" => {
                    f.create =
                        |_, _| Err(std::io::Error::new(ErrorKind::PermissionDenied, DropError));
                    FileError::Denied
                }
                "drop_unclear" => {
                    f.create = |_, _| {
                        Err(pell_actions::files::SaveError::unclear(std::io::Error::new(
                            ErrorKind::StorageFull,
                            DropError,
                        ))
                        .into())
                    };
                    FileError::Unclear(SaveCause::NoSpace)
                }
                "suggestion" => {
                    STOP_SUGGESTION.set(true);
                    f.create = |_, _| Err(ErrorKind::PermissionDenied.into());
                    FileError::Denied
                }
                _ => {
                    STOP_SUGGESTION.set(true);
                    f.create = |_, _| {
                        Err(
                            pell_actions::files::SaveError::unclear(ErrorKind::StorageFull.into())
                                .into(),
                        )
                    };
                    FileError::Unclear(SaveCause::NoSpace)
                }
            };
            let reply = work.execute(backend);
            let Some(Screen::Example(p)) = w.active_mut() else {
                panic!("editor")
            };
            p.insert_source(&p.source_input().expect("source"), None, "!")
                .expect("later");
            assert!(
                matches!(w.deliver_write(&mut flow, reply), Some((who, FileCompletion::Failed)) if who == owner)
            );
            assert!(w.writer().is_none());
            let state = w.recorded_save(owner).expect("feedback");
            let attempt = state.latest.as_ref().expect("attempt");
            assert_eq!(
                (attempt.owner, attempt.id, attempt.error),
                (owner, id, expected)
            );
            assert_eq!(attempt.destination, Path::new("first"));
            assert_eq!(
                state.entries.len(),
                usize::from(attempt.may_have_published())
            );
            assert!(w.active().expect("note").dirty());
            let work = write(&mut w, &mut flow, "copy");
            let mut backend = files();
            let CheckedFiles::Fixture(f) = &mut backend.checked else {
                unreachable!()
            };
            f.create = |_, _| Ok(DiskVersion::settled_fixture("one!", 2));
            assert!(matches!(
                w.deliver_write(&mut flow, work.execute(backend)),
                Some((_, FileCompletion::Saved))
            ));
            assert!(!w.active().expect("saved").dirty());
        }
    }
}
