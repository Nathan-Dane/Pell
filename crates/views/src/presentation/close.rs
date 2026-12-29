use super::{Model, Presenter, Snapshot, en, files::FileDetails, shell::OpenTabs};
use crate::operations::FileCommand;
use pell_actions::OpenId;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Destination {
    Close,
    New,
    Open,
}

pub(super) fn escape_native_character(c: char) -> bool {
    // Controls, Unicode format characters, line and paragraph separators,
    // and default-ignorable characters outside the format category.
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{115F}'..='\u{1160}'
                | '\u{17B4}'..='\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF0}'..='\u{FFFB}'
                | '\u{110BD}'
                | '\u{110CD}'
                | '\u{13430}'..='\u{1343F}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CheckReason {
    Changed,
    Unknown,
}

/// Keep the request from the displayed confirmation, including across redraws.
/// A new request at the same snapshot has a different identity.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct CloseRequest {
    pub(super) snapshot: Snapshot,
    id: u64,
    evidence: u64,
    modified: bool,
    protected: bool,
    destination: Destination,
    // Only the current close walk owns this reason. Parked questions are
    // staged until the host requests the corresponding decision.
    check_reason: Option<CheckReason>,
    staged: bool,
    offered: bool,
}

#[derive(Clone, Copy)]
pub enum CloseAnswer {
    Cancel,
    Discard,
}

impl CloseRequest {
    fn new(editor: &super::Editor, destination: Destination) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("close request identifiers exhausted");
        Self {
            snapshot: editor.session.actions.snapshot(),
            evidence: editor.evidence(),
            modified: editor.modified(),
            protected: editor.protected(),
            id,
            destination,
            check_reason: None,
            staged: false,
            offered: false,
        }
    }

    /// Stable across redraws and repeated close attempts. Unlike a pointer,
    /// this cannot be reused after a cancelled request is dropped.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn has_protection(&self) -> bool {
        self.protected
    }

    pub fn has_edits(&self) -> bool {
        self.modified
    }

    pub fn is_new(&self) -> bool {
        self.destination == Destination::New
    }

    pub(crate) fn is_open(&self) -> bool {
        self.destination == Destination::Open
    }

    pub fn title(&self, can_save: bool) -> &'static str {
        if !self.modified {
            return match self.destination {
                Destination::Close => en::CLOSE_DOCUMENT,
                Destination::New => en::START_NEW,
                Destination::Open => en::OPEN_ANOTHER,
            };
        }
        if !can_save {
            return en::DISCARD_UNSAVED_CHANGES;
        }
        match self.destination {
            Destination::Close => en::SAVE_BEFORE_CLOSE,
            Destination::New => en::SAVE_BEFORE_NEW,
            Destination::Open => en::SAVE_BEFORE_OPEN,
        }
    }

    /// Use the displayed name from `close_item`. Paths and reasons stay on the file card.
    pub fn opening_announcement(&self, name: &str, save: Option<FileCommand>) -> String {
        let choice = match save {
            _ if self.offered => en::CHOOSE_RECOVERY,
            None => en::CHOOSE_DISCARD,
            Some(_) if !self.modified => en::CHOOSE_COPY,
            Some(FileCommand::Save) if !self.protected => en::CHOOSE_SAVE,
            // A protected Save is labelled Try again and accompanied by Save As.
            Some(_) => en::CHOOSE_SAVE_AS,
        };
        en::close_announcement(self.title(save.is_some()), name, choice)
    }

    pub fn warning(&self) -> &'static str {
        en::CLOSE_WARNING
    }

    pub fn summary(&self, can_save: bool) -> &'static str {
        if self.offered {
            en::KEEP_RECOVERY
        } else if !self.modified {
            en::DISCARD_DOCUMENT
        } else if can_save {
            en::LEAVE_SAVE_WARNING
        } else {
            self.warning()
        }
    }

    /// Display a native name or path without merging different byte sequences.
    pub fn native_label(value: &OsStr) -> String {
        const PREFIX: &str = r"\!";
        if let Some(text) = value.to_str()
            && !text.chars().any(escape_native_character)
        {
            return if text.starts_with(PREFIX) {
                format!("{PREFIX}{text}")
            } else {
                text.to_owned()
            };
        }

        // Reserve the prefix for escaped labels. Literal backslashes in the
        // payload are doubled, so the payload cannot start with that prefix.
        let mut label = PREFIX.to_owned();
        for chunk in value.as_encoded_bytes().utf8_chunks() {
            for c in chunk.valid().chars() {
                if c == '\\' {
                    label.push_str(r"\\");
                } else if escape_native_character(c) {
                    write!(label, r"\u{{{:X}}}", u32::from(c)).expect("writing to a String");
                } else {
                    label.push(c);
                }
            }
            for byte in chunk.invalid() {
                write!(label, r"\x{byte:02X}").expect("writing to a String");
            }
        }
        label
    }

    /// The folder of each path, with parents added only until different folders
    /// read differently, as in the open tab list.
    pub fn locations(paths: &[&Path]) -> Vec<Option<String>> {
        // One shared name makes the list compare folders, whatever the files.
        let probe = |path: &Path| {
            let parent = path.parent()?;
            parent.file_name().map(|_| parent.join("file"))
        };
        let mut folders: Vec<(OpenId, PathBuf)> = Vec::new();
        for path in paths.iter().filter_map(|path| probe(path)) {
            if folders.iter().all(|(_, known)| *known != path) {
                folders.push((OpenId::new(), path));
            }
        }
        let mut list = OpenTabs::default();
        if let Some(&(first, _)) = folders.first() {
            let items = folders
                .iter()
                .map(|(id, path)| (*id, Some(FileDetails::inspection(path))));
            list.replace(items, first);
        }
        paths
            .iter()
            .map(|path| {
                let Some(folder) = probe(path) else {
                    // A root has no name of its own.
                    let root = path.parent().filter(|p| !p.as_os_str().is_empty())?;
                    return Some(Self::native_label(root.as_os_str()));
                };
                let at = folders.iter().position(|(_, known)| *known == folder)?;
                list.row(at)?.location.clone()
            })
            .collect()
    }

    pub const CLOSE_ANYWAY: &str = en::CLOSE_ANYWAY;

    pub(crate) fn has_check_reason(self) -> bool {
        self.check_reason.is_some()
    }

    pub(crate) fn matches_evidence(self, p: &Presenter) -> bool {
        p.save_evidence() == Some(self.evidence)
    }

    pub fn offers_close_anyway(self) -> bool {
        self.offered
    }

    pub const CANCEL: &str = en::CANCEL;
    pub const DISCARD: &str = en::DISCARD;
    pub const FINAL_DISCARD_WARNING: &str = en::FINAL_DISCARD_WARNING;
    pub const SCROLL_DETAILS: &str = en::SCROLL_LEAVE_DETAILS;
}

impl Presenter {
    pub fn is_editable(&self) -> bool {
        matches!(self.0, Model::Editor(_))
    }

    pub(crate) fn newer_input(&self, request: CloseRequest) -> bool {
        matches!(&self.0, Model::Editor(e) if e.session.actions.snapshot() != request.snapshot
            || e.pane.composition.is_some())
    }

    pub(crate) fn close_copy_only(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.close.is_some_and(|r| r.check_reason.is_some()))
    }

    pub(crate) fn apply_close_check(&mut self, result: super::files::Standing) {
        use super::files::Standing;
        let Model::Editor(editor) = &mut self.0 else {
            return;
        };
        let reason = match result {
            Standing::Same => return,
            Standing::Missing => {
                editor.record_missing();
                return;
            }
            Standing::Changed => CheckReason::Changed,
            Standing::Unknown => CheckReason::Unknown,
        };
        let mut request = CloseRequest::new(editor, Destination::Close);
        request.check_reason = Some(reason);
        request.protected = true;
        request.staged = true;
        editor.close = Some(request);
    }

    pub(crate) fn set_close_offer(&mut self, request: &mut CloseRequest, offered: bool) {
        if let Model::Editor(e) = &mut self.0
            && request.destination == Destination::Close
            && e.close == Some(*request)
        {
            request.offered = offered;
            e.close = Some(*request);
        }
    }

    pub(crate) fn retire_close(&mut self) {
        if let Model::Editor(editor) = &mut self.0 {
            editor.close = None;
        }
    }

    pub fn pending_close(&self) -> Option<CloseRequest> {
        match &self.0 {
            Model::Editor(editor) => editor.close.filter(|r| !r.staged),
            Model::Gallery(_) => None,
        }
    }

    /// Draw each independent reason, even when two attempts name the same file.
    pub fn close_files(&self, request: CloseRequest) -> Vec<(String, &'static str)> {
        if self.pending_close() != Some(request) {
            return Vec::new();
        }
        let mut files = Vec::new();
        if let Some(reason) = request.check_reason
            && let Some(path) = self.destination()
        {
            let label = match reason {
                CheckReason::Changed => en::file::CLOSE_FILE_CHANGED,
                CheckReason::Unknown => en::file::CLOSE_UNCHECKED,
            };
            files.push((CloseRequest::native_label(path.as_os_str()), label));
        }
        if request.offered
            && !self.original_unavailable()
            && let Some(reason) = self.disk_warning()
            && let Some(path) = self.destination()
        {
            files.push((CloseRequest::native_label(path.as_os_str()), reason));
        }
        if self.original_unavailable()
            && let Some(path) = self.destination()
        {
            files.push((
                CloseRequest::native_label(path.as_os_str()),
                en::file::ORIGINAL_UNAVAILABLE,
            ));
        }
        if let Some(state) = self.save_refusal() {
            files.extend(state.entries.iter().map(|entry| {
                (
                    CloseRequest::native_label(entry.destination.as_os_str()),
                    entry.reason(),
                )
            }));
        }
        files
    }

    /// The current name, unsaved state and native path, independent of any
    /// staged replacement or path chosen in a child Save As.
    pub fn close_item(
        &self,
        request: &CloseRequest,
    ) -> Option<(String, &'static str, Option<&Path>)> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        if editor.close != Some(*request) {
            return None;
        }
        let status = if request.has_edits() {
            en::UNSAVED_EDITS
        } else {
            en::file::CHECK_SAVE
        };
        if let Some(path) = self.destination() {
            let name = path.file_name().unwrap_or(path.as_os_str());
            return Some((CloseRequest::native_label(name), status, Some(path)));
        }
        let (name, state) = if editor.session.is_untitled() {
            (en::UNTITLED_NAME, status)
        } else if editor.session.source_only() {
            (
                en::COPY_NAME,
                if request.has_edits() {
                    en::TEMPORARY_COPY
                } else {
                    status
                },
            )
        } else {
            (en::SAMPLE, en::UNSAVED_EDITS)
        };
        Some((name.into(), state, None))
    }

    /// Only a clean document can close immediately. Compare committed bytes
    /// here, outside the input path, independently of undo depth or preedit.
    #[must_use = "a pending confirmation must keep the window open"]
    pub fn request_close(&mut self) -> Option<CloseRequest> {
        self.request_exit(Destination::Close)
    }

    /// A pending choice keeps its original destination, even across repeated commands.
    #[must_use]
    pub fn request_new(&mut self) -> Option<CloseRequest> {
        self.request_exit(Destination::New)
    }

    pub(crate) fn request_open(&mut self) -> Option<CloseRequest> {
        self.request_exit(Destination::Open)
    }

    fn request_exit(&mut self, destination: Destination) -> Option<CloseRequest> {
        // An ordinary comparison may add evidence before the first question.
        // Refresh the staged reason just as for an already displayed request.
        if let Model::Editor(editor) = &self.0
            && let Some(request) = editor.close.filter(|r| r.staged)
        {
            let _ = self.refresh_close(request);
        }
        let Model::Editor(editor) = &mut self.0 else {
            return None;
        };
        let snapshot = editor.session.actions.snapshot();
        if let Some(mut request) = editor.close
            && request.snapshot == snapshot
            && request.evidence == editor.evidence()
        {
            request.staged = false;
            editor.close = Some(request);
            return Some(request);
        }
        editor.close = editor
            .needs_confirmation()
            .then(|| CloseRequest::new(editor, destination));
        if editor.close.is_some() && editor.pane.active.is_some() {
            editor.cancel_mark();
            editor.pane.refresh_target();
        }
        editor.close
    }

    /// Keep a live question tied to its evidence, even when a recheck
    /// changed only protection behind an unchanged disk warning.
    pub(crate) fn refresh_close(&mut self, request: CloseRequest) -> Option<CloseRequest> {
        let newer = self.newer_input(request);
        let Model::Editor(editor) = &mut self.0 else {
            return None;
        };
        if editor.close != Some(request) {
            return None;
        }
        if newer {
            editor.close = None;
        } else if editor.evidence() != request.evidence {
            editor.close =
                (editor.needs_confirmation() || request.check_reason.is_some()).then(|| {
                    let mut fresh = CloseRequest::new(editor, request.destination);
                    fresh.check_reason = request.check_reason;
                    fresh.offered = request.offered;
                    fresh.protected |= fresh.check_reason.is_some();
                    fresh
                });
        }
        editor.close
    }

    /// Consume only this request. A late reply cannot dismiss a newer prompt.
    #[must_use]
    pub fn answer_close(&mut self, request: &CloseRequest, answer: CloseAnswer) -> bool {
        request.destination == Destination::Close && self.confirm(request, answer)
    }

    #[must_use]
    pub fn answer_new(&mut self, request: &CloseRequest, answer: CloseAnswer) -> bool {
        request.is_new() && self.confirm(request, answer)
    }

    pub(crate) fn answer_open(&mut self, request: &CloseRequest, answer: CloseAnswer) -> bool {
        request.is_open() && self.confirm(request, answer)
    }

    fn confirm(&mut self, request: &CloseRequest, answer: CloseAnswer) -> bool {
        let Model::Editor(editor) = &mut self.0 else {
            return false;
        };
        if editor.close != Some(*request) {
            return false;
        }
        editor.close = None;
        matches!(answer, CloseAnswer::Discard)
            && request.snapshot == editor.session.actions.snapshot()
            && request.evidence == editor.evidence()
    }
}

#[test]
fn opening_uses_only_the_question_name_and_available_choices() {
    use super::{
        Inspection,
        files::{CheckedFiles, DiskVersion, Files, Opened, Standing},
    };
    use pell_actions::files::{Fixture, Script};

    let files = Files {
        formats: &[],
        inspect: |_| Inspection::scripted(Script::new(1, |_, _| Ok(vec![b'x']))),
        checked: CheckedFiles::Fixture(Fixture {
            probe: |_| Ok(DiskVersion::fixture("x", 1)),
            same_destination: |_, _| unreachable!(),
            same_object: |_, _| unreachable!(),
            create: |_, _| unreachable!(),
            replace: |_, _, _| unreachable!(),
        }),
    };
    let open = |name| {
        let Some(Opened::Editable(p)) = files.open(Path::new("private").join(name)) else {
            panic!("editable fixture");
        };
        p
    };
    let edit = |p: &mut Presenter| {
        p.insert_source(&p.source_capture().expect("source"), None, "edit")
            .expect("insert");
    };
    let mut p = open("Refusal.md");
    edit(&mut p);
    let request = p.request_close().expect("edited");
    let (name, _, _) = p.close_item(&request).expect("item");
    assert_eq!(
        request.opening_announcement(&name, Some(FileCommand::Save)),
        "Save before closing? Refusal.md. Choose Save to keep your edits, or Discard to lose them."
    );

    for edited in [false, true] {
        let mut p = open("M.md");
        if edited {
            edit(&mut p);
        }
        let held = p.held_file().expect("bound file").1.clone();
        assert!(p.note_recheck(&held, Standing::Missing));
        let request = p.request_close().expect("missing file");
        let (name, _, _) = p.close_item(&request).expect("item");
        assert_eq!(
            p.close_files(request),
            [(
                CloseRequest::native_label(Path::new("private").join("M.md").as_os_str()),
                en::file::ORIGINAL_UNAVAILABLE
            )]
        );
        for command in [FileCommand::Save, FileCommand::SaveAs] {
            assert_eq!(
                request.opening_announcement(&name, Some(command)),
                if edited {
                    "Save before closing? M.md. Choose Save As to keep your edits, or Discard to lose them."
                } else {
                    "Close this document? M.md. Choose Save As to keep a copy, or Discard to continue without one."
                }
            );
        }
        if edited {
            assert_eq!(
                request.opening_announcement(&name, None),
                "Discard unsaved changes? M.md. Choose Discard to continue, or Cancel to go back."
            );
        }
    }
}

#[test]
fn replacement_questions_use_the_displayed_name_without_a_destination() {
    let mut note = Presenter::untitled();
    note.insert_source(&note.source_capture().expect("source"), None, "edit")
        .expect("insert");
    let new = note.request_new().expect("edited note");
    let (name, _, _) = note.close_item(&new).expect("item");
    assert_eq!(
        new.opening_announcement(&name, Some(FileCommand::SaveAs)),
        "Save before starting a new note? Untitled. Choose Save As to keep your edits, or Discard to lose them."
    );

    let mut copy = Presenter::admit_copy(b"", "x".into(), "x").expect("copy");
    copy.insert_source(&copy.source_capture().expect("source"), None, "edit")
        .expect("insert");
    let open = copy.request_open().expect("edited copy");
    let (name, _, _) = copy.close_item(&open).expect("item");
    assert_eq!(
        open.opening_announcement(&name, Some(FileCommand::SaveAs)),
        "Save before opening another file? Copy. Choose Save As to keep your edits, or Discard to lose them."
    );
}

#[test]
fn locations_add_parents_only_until_folders_differ() {
    let path = |parts: &[&str]| parts.iter().collect::<PathBuf>();
    let locations = |paths: &[&PathBuf]| {
        let paths: Vec<&Path> = paths.iter().map(|path| path.as_path()).collect();
        CloseRequest::locations(&paths)
            .into_iter()
            .map(|location| location.map(|text| text.replace(std::path::MAIN_SEPARATOR, "/")))
            .collect::<Vec<_>>()
    };
    let some = |text: &str| Some(text.to_owned());
    let a = path(&["home", "a", "src", "notes.md"]);
    let b = path(&["home", "b", "src", "notes.md"]);
    let copy = path(&["home", "b", "src", "copy.md"]);
    assert_eq!(locations(&[&a]), [some("src")]);
    assert_eq!(locations(&[&a, &b]), [some("a/src"), some("b/src")]);
    // A new name does not hide that the folder differs.
    assert_eq!(locations(&[&a, &copy]), [some("a/src"), some("b/src")]);
    assert_eq!(locations(&[&b, &copy]), [some("src"), some("src")]);
    assert_eq!(locations(&[&path(&["notes.md"])]), [None]);
    assert_eq!(
        locations(&[&path(&["/", "notes.md"]), &a]),
        [some("/"), some("src")]
    );
}
