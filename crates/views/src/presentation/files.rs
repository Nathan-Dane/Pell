//! File authority and saved baselines belong to the editing session.
mod compare;

use super::{
    CloseRequest, Inspection, Model, NoteIdentity, Presenter, ReadError, Snapshot, en, en::facts,
};
pub use crate::en::file as labels;
use crate::icon::Icon;
use crate::operations::{FileError, OpenId};
use crate::surface::{Builtin, Display, Shown, resolve};
pub use compare::{Comparison, Side};
use pell_actions::{Rejection, SavedText, TextSnapshot};
use std::{
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Copy)]
pub struct Files {
    pub formats: &'static [Builtin],
    pub inspect: fn(PathBuf) -> Inspection,
    pub checked: CheckedFiles,
}

impl Files {
    pub fn native(formats: &'static [Builtin]) -> Self {
        Self {
            formats,
            inspect: Inspection::from_path,
            checked: CheckedFiles::Native,
        }
    }
}

pub use pell_actions::files::{CheckedFiles, DiskVersion, OpenTarget, Standing};

#[test]
fn shared_text_does_not_identify_a_capture() {
    let text: Arc<str> = "\u{feff}note\r\n".into();
    let first = DiskVersion::fixture(Arc::clone(&text), 0);
    let second = DiskVersion::fixture(text, 0);
    assert!(std::ptr::eq(first.text(), second.text()));
    assert!(first.same_capture(&first.clone()));
    assert!(!first.same_capture(&second));
}

pub struct FileDetails<'a> {
    version: Option<&'a DiskVersion>,
    pub(super) reader: Option<&'a pell_actions::files::HeldWindows>,
    pub identity: NoteIdentity,
    destination: Option<&'a Path>,
    read_only: bool,
    protected: bool,
    disk_warning: Option<&'static str>,
}

fn needs_confirmation(modified: bool, protected: bool) -> bool {
    modified || protected
}

impl FileDetails<'_> {
    pub fn needs_confirmation(&self) -> bool {
        needs_confirmation(self.identity.modified, self.protected)
    }

    pub fn open_target(&self) -> Option<OpenTarget> {
        if let Some(reader) = self.reader {
            return Some(OpenTarget::inspection(
                self.destination?.to_owned(),
                reader.clone(),
            ));
        }
        Some(OpenTarget::new(
            self.destination?.to_owned(),
            self.version.cloned(),
        ))
    }

    /// The containing directory's final component for compact file identity.
    pub fn origin(&self) -> Option<String> {
        let directory = self.destination?.parent()?.file_name()?;
        Some(CloseRequest::native_label(directory))
    }

    pub fn state(&self) -> &'static str {
        if self.read_only {
            en::READ_ONLY
        } else if let Some(warning) = self.disk_warning {
            warning
        } else if self.identity.modified {
            labels::UNSAVED_EDITS
        } else if self.protected {
            labels::CHECK_SAVE
        } else if self.destination.is_none() {
            labels::DRAFT
        } else {
            labels::CLEAN
        }
    }

    /// The icon beside [`Self::state`]. A draft has nothing to report yet.
    pub fn state_icon(&self) -> Option<Icon> {
        if self.read_only {
            Some(Icon::Lock)
        } else if self.disk_warning.is_some() {
            Some(Icon::FileChanged)
        } else if self.needs_confirmation() {
            Some(Icon::FileMarked)
        } else {
            self.destination.map(|_| Icon::Saved)
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.destination
    }

    pub fn destination_label(&self) -> String {
        self.destination.map_or_else(
            || labels::NO_DESTINATION.into(),
            |path| CloseRequest::native_label(path.as_os_str()),
        )
    }

    pub fn location_label(&self) -> &'static str {
        if self.read_only {
            labels::SOURCE_PATH
        } else {
            labels::DESTINATION
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub(super) fn inspection(path: &'_ Path) -> FileDetails<'_> {
        let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
        FileDetails {
            reader: None,
            identity: NoteIdentity {
                title: en::inspection_title(&name),
                name,
                modified: false,
            },
            destination: Some(path),
            version: None,
            read_only: true,
            protected: false,
            disk_warning: None,
        }
    }
}

pub(super) struct Saved {
    path: PathBuf,
    pub(super) snapshot: Snapshot,
    pub(super) recognized: Option<Builtin>,
    content: SavedContent,
}

enum SavedContent {
    Checked(DiskVersion),
    Unversioned(String),
}

impl Saved {
    fn version(&self) -> Option<&DiskVersion> {
        match &self.content {
            SavedContent::Checked(version) => Some(version),
            SavedContent::Unversioned(_) => None,
        }
    }

    pub(super) fn body(&self, prefix: &str) -> &str {
        let text = match &self.content {
            SavedContent::Checked(version) => version.text(),
            SavedContent::Unversioned(bytes) => bytes.as_str(),
        };
        text.strip_prefix(prefix)
            .expect("saved bytes include the immutable session prefix")
    }
}

/// How the bound file differs from the held version. A refused save keeps its
/// finding until a checked save succeeds. A recheck can withdraw its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiskConflict {
    Changed,
    Missing,
}

impl DiskConflict {
    fn label(self) -> &'static str {
        match self {
            Self::Changed => labels::DISK_CHANGED,
            Self::Missing => labels::DISK_MISSING,
        }
    }
}

/// Each saved baseline has one nonblocking write gate. Retiring it invalidates
/// all queued jobs captured against that baseline, even before they execute.
#[derive(Default)]
pub(super) struct WriteGate(AtomicU8);

impl WriteGate {
    const AVAILABLE: u8 = 0;
    const HELD: u8 = 1;
    const RETIRED: u8 = 2;

    fn retire(&self) {
        self.0.store(Self::RETIRED, Ordering::Release);
    }
}

pub(crate) struct WriteLease {
    gate: Arc<WriteGate>,
}

impl Drop for WriteLease {
    fn drop(&mut self) {
        let _ = self.gate.0.compare_exchange(
            WriteGate::HELD,
            WriteGate::AVAILABLE,
            Ordering::Release,
            Ordering::Relaxed,
        );
    }
}

/// A pending picker needs identity without retaining text or saved bytes.
pub(crate) struct DraftTarget {
    pub(crate) evidence: u64,
    snapshot: Snapshot,
    decision: Option<CloseRequest>,
    gate: Arc<WriteGate>,
}

impl DraftTarget {
    fn new(e: &super::Editor) -> Self {
        Self {
            evidence: e.evidence(),
            snapshot: e.session.actions.snapshot(),
            decision: e.close,
            gate: e.session.write_gate.clone(),
        }
    }

    /// Only the system Open focus origin follows the exact canceled prompt.
    /// Keep the original session, revision and write gate for delivery.
    pub(crate) fn cancel_focus_prompt(&mut self, request: CloseRequest) {
        if self.decision == Some(request) {
            self.decision = None;
        }
    }

    fn owns_session(&self, e: &super::Editor) -> bool {
        self.snapshot.same_session(e.session.actions.snapshot())
    }

    fn owns_baseline(&self, e: &super::Editor) -> bool {
        self.owns_session(e) && Arc::ptr_eq(&self.gate, &e.session.write_gate)
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static DRAFT_CAPTURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Facts about one failed attempt. They neither authorize writes nor decide close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveAttempt {
    pub id: u64,
    pub owner: OpenId,
    pub destination: PathBuf,
    pub snapshot: Snapshot,
    pub error: FileError,
    pub suggestion: Option<(PathBuf, Option<String>)>,
}

impl SaveAttempt {
    pub fn may_have_published(&self) -> bool {
        matches!(self.error, FileError::Unclear(_))
    }

    pub fn name(&self) -> String {
        CloseRequest::native_label(
            self.destination
                .file_name()
                .unwrap_or(self.destination.as_os_str()),
        )
    }
}

/// Evidence is never a write capability. Only the current binding supplies one.
pub enum SaveEvidence {
    Unclear {
        expected: Option<DiskVersion>,
    },
    Unsettled {
        version: DiskVersion,
        unchanged: bool,
    },
}

pub struct SaveEntry {
    pub id: u64,
    pub owner: OpenId,
    pub destination: PathBuf,
    pub snapshot: Snapshot,
    pub evidence: SaveEvidence,
}

impl SaveEntry {
    pub fn reason(&self) -> &'static str {
        match &self.evidence {
            SaveEvidence::Unclear { .. } => labels::UNCLEAR_DOCUMENT,
            SaveEvidence::Unsettled { version, .. } if version.is_settled() => {
                labels::SAVE_CURRENT_TEXT
            }
            SaveEvidence::Unsettled {
                unchanged: true, ..
            } => labels::UNSETTLED_CHECK,
            SaveEvidence::Unsettled { .. } => labels::UNSETTLED_WRITE,
        }
    }

    fn follows(&self, path: &Path, expected: Option<&DiskVersion>) -> bool {
        let held = match &self.evidence {
            SaveEvidence::Unclear { expected } => expected.as_ref(),
            SaveEvidence::Unsettled { version, .. } => Some(version),
        };
        self.destination == path && held.zip(expected).is_some_and(|(a, b)| a.same_capture(b))
    }
}

/// The session retains evidence independently of the last result and retry.
/// A recheck can change protection even behind a persistent conflict warning.
#[derive(Default)]
pub struct SaveRefusal {
    pub id: u64,
    bound: Option<PathBuf>,
    pub latest: Option<SaveAttempt>,
    retry: Option<SaveAttempt>,
    pub entries: Vec<SaveEntry>,
    missing: bool,
    generation: u64,
}

impl SaveRefusal {
    fn changed(&mut self) {
        self.generation = self
            .generation
            .checked_add(1)
            .expect("save evidence exhausted");
    }

    fn set_missing(&mut self, missing: bool) -> bool {
        if self.missing == missing {
            return false;
        }
        self.missing = missing;
        self.changed();
        true
    }

    fn verified(
        &mut self,
        write: WriteIdentity,
        snapshot: Snapshot,
        path: &Path,
        version: &DiskVersion,
        older_text: bool,
    ) {
        let had_entries = !self.entries.is_empty();
        let mut continued = false;
        self.entries.retain(|entry| {
            if !entry.follows(path, write.ordinary.as_ref()) {
                return true;
            }
            continued |= matches!(entry.evidence, SaveEvidence::Unsettled { .. });
            false
        });
        if !version.is_settled() || (continued && older_text) {
            self.entries.push(SaveEntry {
                owner: write.owner,
                id: write.id,
                snapshot,
                destination: path.to_owned(),
                evidence: SaveEvidence::Unsettled {
                    version: version.clone(),
                    unchanged: write.unchanged,
                },
            });
        }
        if self.missing || !self.entries.is_empty() || had_entries {
            self.changed();
        }
        self.missing = false;
        self.id = write.id;
        self.bound = Some(path.to_owned());
        self.latest = None;
        self.retry = None;
    }

    pub fn destination(&self) -> &Path {
        self.latest
            .as_ref()
            .map(|a| a.destination.as_path())
            .or(self.bound.as_deref())
            .expect("a successful receipt has a bound path")
    }

    fn label(&self, path: &Path, full_path: bool) -> String {
        let full = full_path
            || self
                .bound
                .iter()
                .map(PathBuf::as_path)
                .chain(std::iter::once(self.destination()))
                .chain(self.entries.iter().map(|a| a.destination.as_path()))
                .any(|other| other != path && other.file_name() == path.file_name());
        CloseRequest::native_label(if full {
            path.as_os_str()
        } else {
            path.file_name().unwrap_or(path.as_os_str())
        })
    }

    fn earlier(&self, full_path: bool) -> Option<String> {
        let names: Vec<_> = self
            .entries
            .iter()
            .filter(|a| a.id != self.id)
            .map(|a| self.label(&a.destination, full_path))
            .collect();
        (!names.is_empty()).then(|| names.join(", "))
    }

    pub fn notice_name(&self) -> String {
        let name = CloseRequest::native_label(self.destination().as_os_str());
        match self.earlier(true) {
            Some(earlier) => labels::notice_with_earlier(&name, &earlier),
            None => name,
        }
    }

    pub fn detail(&self) -> String {
        let reason = labels::save_reason(&self.label(self.destination(), false), self.message());
        match self.earlier(false) {
            Some(names) => labels::earlier_save(&reason, &names),
            None => reason,
        }
    }

    pub fn current_receipt(&self) -> Option<&SaveEntry> {
        self.entries
            .last()
            .filter(|a| a.id == self.id && self.latest.is_none())
    }

    pub fn message(&self) -> &'static str {
        if let Some(attempt) = &self.latest {
            attempt.error.message()
        } else if let Some(entry) = self.current_receipt() {
            entry.reason()
        } else if self
            .entries
            .iter()
            .any(|a| matches!(a.evidence, SaveEvidence::Unsettled { .. }))
        {
            labels::SAVED_CHECK
        } else {
            labels::SAVED_UNCLEAR
        }
    }

    pub fn retry(&self) -> Option<&SaveAttempt> {
        self.retry.as_ref()
    }
}

impl super::Editor {
    pub(super) fn record_missing(&mut self) -> bool {
        self.session.disk_notice = Some(DiskConflict::Missing);
        self.session
            .save_refusal
            .get_or_insert_with(Default::default)
            .set_missing(true)
    }

    pub(super) fn evidence(&self) -> u64 {
        self.session
            .save_refusal
            .as_ref()
            .map_or(0, |s| s.generation)
    }

    pub(super) fn protected(&self) -> bool {
        self.session
            .save_refusal
            .as_ref()
            .is_some_and(|s| s.missing || !s.entries.is_empty())
    }

    pub(super) fn needs_confirmation(&self) -> bool {
        needs_confirmation(self.modified(), self.protected())
    }
}

pub(crate) struct CloseBinding {
    target: DraftTarget,
    saved: Option<Arc<Saved>>,
    view: u64,
    source: Option<Arc<crate::source::Target>>,
    selection: Option<u64>,
    question: bool,
}

impl CloseBinding {
    pub(crate) fn held(&self) -> Option<(&Path, &DiskVersion)> {
        let saved = self.saved.as_ref()?;
        Some((&saved.path, saved.version()?))
    }

    pub(crate) fn matches(&self, p: &Presenter, id: OpenId) -> bool {
        let Model::Editor(e) = &p.0 else { return false };
        self.target.owns_baseline(e)
            && self.target.snapshot == e.session.actions.snapshot()
            && self.target.evidence == e.evidence()
            && self.question == e.needs_confirmation()
            && e.close.is_none()
            && e.pane.composition.is_none()
            && self.view == e.view_target().1
            && self.selection == p.table(id).map(|g| g.selection_generation())
            && match (&self.source, &e.pane.active) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && match (&self.saved, &e.session.saved) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Presenter {
    pub(crate) fn has_composition(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.pane.composition.is_some())
    }

    pub(crate) fn close_binding(
        &self,
        id: OpenId,
    ) -> Result<CloseBinding, crate::operations::CloseRefusal> {
        use crate::operations::CloseRefusal;
        let Model::Editor(e) = &self.0 else {
            return Err(CloseRefusal::Changed);
        };
        if e.pane.composition.is_some() {
            return Err(CloseRefusal::Composing(id));
        }
        if e.close.is_some() {
            return Err(CloseRefusal::Question(id));
        }
        Ok(CloseBinding {
            target: DraftTarget::new(e),
            saved: e.session.saved.clone(),
            view: e.view_target().1,
            source: e.pane.active.clone(),
            selection: self.table(id).map(|g| g.selection_generation()),
            question: e.needs_confirmation(),
        })
    }

    pub fn needs_confirmation(&self) -> bool {
        self.close_copy_only() || matches!(&self.0, Model::Editor(e) if e.needs_confirmation())
    }

    pub(crate) fn close_state(&self) -> Option<(Snapshot, u64, bool)> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        Some((
            e.session.actions.snapshot(),
            e.evidence(),
            self.needs_confirmation(),
        ))
    }

    pub(crate) fn save_evidence(&self) -> Option<u64> {
        match &self.0 {
            Model::Editor(e) => Some(e.evidence()),
            Model::Gallery(_) => None,
        }
    }

    pub(crate) fn protected(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.protected())
    }

    pub fn original_unavailable(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.session.save_refusal.as_ref().is_some_and(|s| s.missing))
    }

    pub fn save_refusal(&self) -> Option<&SaveRefusal> {
        match &self.0 {
            Model::Editor(e) => e
                .session
                .save_refusal
                .as_deref()
                .filter(|s| s.latest.is_some() || !s.entries.is_empty()),
            _ => None,
        }
    }

    pub(crate) fn note_save_failure(
        &mut self,
        attempt: SaveAttempt,
        expected: Option<DiskVersion>,
        found_missing: bool,
    ) {
        let Model::Editor(e) = &mut self.0 else {
            return;
        };
        let bound = e.session.saved.as_ref().map(|saved| saved.path.clone());
        let refusal = e.session.save_refusal.get_or_insert_with(Default::default);
        if found_missing {
            e.session.disk_conflict = Some(DiskConflict::Missing);
            refusal.set_missing(true);
        }
        refusal.id = attempt.id;
        refusal.bound = bound;
        if attempt.may_have_published() {
            refusal.entries.push(SaveEntry {
                id: attempt.id,
                owner: attempt.owner,
                destination: attempt.destination.clone(),
                snapshot: attempt.snapshot,
                evidence: SaveEvidence::Unclear { expected },
            });
            refusal.changed();
        }
        if attempt.error.offers_copy() {
            refusal.retry = Some(attempt.clone());
        }
        refusal.latest = Some(attempt);
    }
}

pub(crate) struct WriteIdentity {
    pub id: u64,
    pub owner: OpenId,
    pub ordinary: Option<DiskVersion>,
    pub unchanged: bool,
}

pub struct Draft {
    pub(crate) write: Option<WriteIdentity>,
    pub(crate) create_only: bool,
    /// The worker found the bound path missing before the write finished.
    pub(crate) found_missing: bool,
    target: DraftTarget,
    prefix: &'static str,
    content: SavedText,
    bytes: OnceLock<String>,
    verified: Option<DiskVersion>,
    prior: Option<Arc<Saved>>,
    pub(crate) disk_conflict: Option<DiskConflict>,
}

impl Draft {
    pub(crate) fn evidence(&self) -> u64 {
        self.target.evidence
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.target.snapshot
    }

    pub(crate) fn parts(&self) -> (&str, &TextSnapshot) {
        (self.prefix, self.content.content())
    }

    /// Bind the worker's byte comparison to this draft and this exact capture.
    pub(crate) fn verify_write(&mut self, version: &DiskVersion) -> bool {
        let Some(mut remaining) = version.text().strip_prefix(self.prefix) else {
            return false;
        };
        let (_, content) = self.parts();
        let chunks = content
            .chunks(0..content.len_bytes())
            .expect("full document range");
        for chunk in chunks {
            let Some(rest) = remaining.strip_prefix(chunk) else {
                return false;
            };
            remaining = rest;
        }
        if !remaining.is_empty() {
            return false;
        }
        self.verified = Some(version.clone());
        true
    }

    /// Materialize only when a writer or comparison needs the captured bytes.
    pub fn text(&self) -> &str {
        self.bytes.get_or_init(|| {
            let (_, content) = self.parts();
            let len = content.len_bytes();
            let mut bytes = String::with_capacity(self.prefix.len() + len);
            bytes.push_str(self.prefix);
            bytes.extend(content.chunks(0..len).expect("full document range"));
            bytes
        })
    }

    #[cfg(test)]
    pub(crate) fn is_materialized(&self) -> bool {
        self.bytes.get().is_some()
    }

    pub(crate) fn try_write(&self) -> Option<WriteLease> {
        self.target
            .gate
            .0
            .compare_exchange(
                WriteGate::AVAILABLE,
                WriteGate::HELD,
                Ordering::Acquire,
                Ordering::Relaxed,
            )
            .ok()?;
        Some(WriteLease {
            gate: self.target.gate.clone(),
        })
    }

    pub(crate) fn destination(&self) -> Option<&Path> {
        self.prior.as_ref().map(|saved| saved.path.as_path())
    }

    pub(crate) fn version(&self) -> Option<&DiskVersion> {
        self.prior.as_ref()?.version()
    }
}

impl Presenter {
    pub(crate) fn new_intent(&self) -> Option<super::Intent> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        Some(super::Intent(super::Action::New(e.view_target())))
    }

    pub(crate) fn supports_files(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.session.source_only())
    }

    fn draft_editor(&self) -> Option<&super::Editor> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        (e.session.source_only()
            && e.pane.composition.is_none()
            && e.close
                .is_none_or(|request| request.snapshot == e.session.actions.snapshot())
            && e.session.actions.document().content().len_bytes() <= e.session.limit())
        .then_some(e)
    }

    pub(crate) fn can_capture_draft(&self) -> bool {
        self.draft_editor().is_some()
    }

    pub(super) fn draft_matches(&self, bytes: &str) -> bool {
        self.draft_editor().is_some_and(|e| {
            bytes
                .strip_prefix(e.session.prefix())
                .is_some_and(|body| e.session.body_matches(body))
        })
    }

    pub(crate) fn draft_target(&self) -> Option<DraftTarget> {
        self.draft_editor().map(DraftTarget::new)
    }

    pub fn draft(&self) -> Result<Draft, Rejection> {
        let e = self.draft_editor().ok_or(Rejection::Stale)?;
        #[cfg(test)]
        DRAFT_CAPTURES.set(DRAFT_CAPTURES.get() + 1);
        Ok(Draft {
            write: None,
            create_only: false,
            found_missing: false,
            target: DraftTarget::new(e),
            prefix: e.session.prefix(),
            content: e.session.actions.capture()?,
            bytes: OnceLock::new(),
            verified: None,
            prior: e.session.saved.clone(),
            disk_conflict: e.session.disk_conflict,
        })
    }

    pub(crate) fn owns_draft(&self, draft: &Draft) -> bool {
        self.owns_target(&draft.target)
    }

    /// Whether the target began in this session, whatever has changed since.
    pub(crate) fn owns_target(&self, target: &DraftTarget) -> bool {
        matches!(&self.0, Model::Editor(e) if target.owns_session(e))
    }

    pub(crate) fn owns_baseline(&self, draft: &Draft) -> bool {
        matches!(&self.0, Model::Editor(e) if draft.target.owns_baseline(e))
    }

    pub(crate) fn accepts_target(&self, target: &DraftTarget) -> bool {
        self.draft_editor().is_some_and(|e| {
            target.owns_baseline(e)
                && target.snapshot == e.session.actions.snapshot()
                && target.decision == e.close
        })
    }

    /// Recheck before starting I/O and before resuming a continuation.
    pub fn accepts_draft(&self, draft: &Draft) -> bool {
        self.accepts_target(&draft.target)
    }

    fn initialize_opened_baseline(
        &mut self,
        path: PathBuf,
        version: DiskVersion,
        mut shown: Shown,
        mut table: Option<Box<crate::surface::table::Table>>,
    ) {
        let Model::Editor(e) = &mut self.0 else {
            unreachable!("inspection promotion creates an editor");
        };
        if let Some(table) = table.as_mut() {
            table.promote(e.session.actions.snapshot());
            e.pane.active = None;
            // Only an editor can switch between a table and its source.
            shown.offered = &[Display::Table, Display::Text];
        }
        e.pane.table = table;
        e.pane.view = super::PaneView::Surface(crate::surface::ViewState {
            active: shown.display,
        });
        e.pane.opened = Some(shown);
        e.session.set_saved(Saved {
            path,
            snapshot: e.session.actions.snapshot(),
            recognized: shown.recognized,
            content: SavedContent::Checked(version),
        });
    }

    pub(crate) fn record_save(
        &mut self,
        draft: Draft,
        path: PathBuf,
        version: Option<DiskVersion>,
        formats: &[Builtin],
        complete_decision: bool,
    ) -> bool {
        if !self.owns_baseline(&draft) {
            return false;
        }
        let exact = self.accepts_draft(&draft);
        let Model::Editor(e) = &mut self.0 else {
            return false;
        };
        let content = match (version, draft.verified) {
            (Some(version), Some(verified)) if verified.same_capture(&version) => {
                SavedContent::Checked(version)
            }
            (None, None) => {
                let Some(bytes) = draft.bytes.into_inner() else {
                    return false;
                };
                SavedContent::Unversioned(bytes)
            }
            _ => return false,
        };
        let recognized = resolve(&path, formats);
        if let SavedContent::Checked(version) = &content {
            // Some unit tests deliver a checked draft directly, without a job.
            #[cfg(test)]
            let write = draft.write.unwrap_or_else(|| WriteIdentity {
                id: 0,
                owner: OpenId::new(),
                ordinary: None,
                unchanged: false,
            });
            #[cfg(not(test))]
            let Some(write) = draft.write else {
                return false;
            };
            // Only a settled link can retire a chain. A late revision may
            // already have returned to exactly the bytes that were written.
            let older_text = version.is_settled()
                && draft.target.snapshot != e.session.actions.snapshot()
                && e.session
                    .save_refusal
                    .as_ref()
                    .is_some_and(|s| !s.entries.is_empty())
                && !e.session.body_matches(
                    version
                        .text()
                        .strip_prefix(draft.prefix)
                        .expect("verified prefix"),
                );
            e.session
                .save_refusal
                .get_or_insert_with(Default::default)
                .verified(write, draft.target.snapshot, &path, version, older_text);
        } else if let Some(state) = &mut e.session.save_refusal {
            state.latest = None;
            state.retry = None;
            state.bound = Some(path.clone());
        }
        e.session.set_saved(Saved {
            path,
            snapshot: draft.target.snapshot,
            recognized,
            content,
        });
        e.session.write_gate.retire();
        e.session.write_gate = Arc::default();
        e.session.disk_conflict = None;
        e.session.disk_notice = None;
        if exact {
            e.pane.message = None;
            if complete_decision {
                e.close = None;
            }
        }
        true
    }

    pub fn can_save(&self) -> bool {
        !self.close_copy_only()
            && matches!(&self.0, Model::Editor(e)
            if e.session.saved.as_ref().is_some_and(|saved| saved.version().is_some()))
    }

    pub(crate) fn note_disk_conflict(&mut self, draft: &mut Draft, conflict: DiskConflict) {
        if self.owns_baseline(draft)
            && let Model::Editor(e) = &mut self.0
        {
            e.session.write_gate.retire();
            e.session.write_gate = Arc::default();
            e.session.disk_conflict = Some(conflict);
            if conflict == DiskConflict::Missing || draft.found_missing {
                e.session
                    .save_refusal
                    .get_or_insert_with(Default::default)
                    .set_missing(true);
            }
            // The comparison includes its own finding. A subsequent change
            // to this evidence will retire the comparison.
            draft.target.evidence = e.evidence();
        }
    }

    /// The checked file that this editable note saves to.
    pub(crate) fn held_file(&self) -> Option<(&Path, &DiskVersion)> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        let saved = e.session.saved.as_deref()?;
        Some((saved.path.as_path(), saved.version()?))
    }

    /// Adopt a background comparison with this exact capture. It leaves the
    /// draft, history, held version and write gate alone. Return whether the
    /// warning or protection changed.
    pub(crate) fn note_recheck(&mut self, held: &DiskVersion, standing: Standing) -> bool {
        let Some((_, current)) = self.held_file() else {
            return false;
        };
        if !current.same_capture(held) {
            return false;
        }
        let before = self.disk_warning();
        let Model::Editor(e) = &mut self.0 else {
            return false;
        };
        let changed = match standing {
            Standing::Missing => e.record_missing(),
            Standing::Same => {
                e.session.disk_notice = None;
                e.session
                    .save_refusal
                    .get_or_insert_with(Default::default)
                    .set_missing(false)
            }
            Standing::Changed => {
                e.session.disk_notice = Some(DiskConflict::Changed);
                false
            }
            Standing::Unknown => return false,
        };
        changed || self.disk_warning() != before
    }

    /// What a refused save found counts before what a recheck found.
    pub fn disk_warning(&self) -> Option<&'static str> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        let found = e.session.disk_conflict.or(e.session.disk_notice);
        found.map(DiskConflict::label)
    }

    pub fn save_status(&self) -> &'static str {
        if let Some(warning) = self.disk_warning() {
            warning
        } else if let Model::Editor(e) = &self.0 {
            if e.modified() {
                labels::MODIFIED
            } else if e.protected() {
                labels::CHECK_SAVE
            } else if e.session.saved.is_some() {
                labels::CLEAN
            } else {
                labels::DRAFT
            }
        } else {
            en::READ_ONLY
        }
    }

    pub fn destination(&self) -> Option<&Path> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        e.session.saved.as_ref().map(|s| s.path.as_path())
    }

    pub fn file_details(&self) -> Option<FileDetails<'_>> {
        Some(FileDetails {
            reader: None,
            identity: self.file_identity()?,
            destination: self.destination(),
            version: match &self.0 {
                Model::Editor(e) => e.session.saved.as_deref().and_then(Saved::version),
                _ => None,
            },
            read_only: false,
            protected: self.protected(),
            disk_warning: self.disk_warning(),
        })
    }

    pub fn file_identity(&self) -> Option<NoteIdentity> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        if !e.session.source_only() {
            return None;
        }
        let modified = e.modified();
        let name = self
            .destination()
            .and_then(Path::file_name)
            .map(CloseRequest::native_label)
            .unwrap_or_else(|| {
                if e.session.is_untitled() {
                    en::UNTITLED_NAME
                } else {
                    en::COPY_NAME
                }
                .to_owned()
            });
        let title = en::file_title(&name, modified);
        Some(NoteIdentity {
            name,
            title,
            modified,
        })
    }
}

/// Why complete, safe text still opened read-only. Say only what the check
/// proved. One error kind can have several causes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnlyReason {
    NotWritable,
    /// A link in the path, extra hard links or metadata a save cannot keep.
    Unsupported,
    Location,
    Changed,
    Unchecked,
}

impl ReadOnlyReason {
    fn from_probe(error: &io::Error) -> Self {
        match error.kind() {
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Self::NotWritable,
            ErrorKind::Unsupported => Self::Unsupported,
            // Storage rejects a path itself. The system uses the same kind for
            // other failures, which say nothing about the location.
            ErrorKind::InvalidInput if error.raw_os_error().is_none() => Self::Location,
            ErrorKind::AlreadyExists | ErrorKind::NotFound => Self::Changed,
            _ => Self::Unchecked,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::NotWritable => facts::SOURCE_NOT_WRITABLE,
            Self::Unsupported => facts::SOURCE_UNSUPPORTED,
            Self::Location => facts::SOURCE_LOCATION,
            Self::Changed => facts::SOURCE_CHANGED,
            Self::Unchecked => facts::SOURCE_UNCHECKED,
        }
    }
}

/// Stage a replacement completely before requesting permission to leave the
/// current document. Large or undecodable input stays in read-only inspection.
pub enum Opened {
    Editable(Presenter),
    ReadOnly(Inspection),
}

impl Files {
    /// Run off the input thread. A failed read has no replacement to offer.
    pub fn open(self, path: PathBuf) -> Option<Opened> {
        self.open_checked(path).ok()
    }

    pub(crate) fn open_checked(self, path: PathBuf) -> Result<Opened, ReadError> {
        let inspection = (self.inspect)(path.clone());
        self.load(path, inspection, |path| self.checked.probe(path))
    }

    pub(crate) fn open_pinned(
        self,
        pin: &pell_actions::browse::PinnedFile,
    ) -> Result<Opened, ReadError> {
        self.load(
            pin.label().to_owned(),
            Inspection::from_reader(pin.reader()),
            |_| DiskVersion::bind(pin),
        )
    }

    fn load(
        self,
        path: PathBuf,
        inspection: Inspection,
        probe: impl FnOnce(&Path) -> io::Result<DiskVersion>,
    ) -> Result<Opened, ReadError> {
        let mut i = inspection
            .with_path(path.clone())
            .with_formats(self.formats);
        let read = i.take_read().ok_or(ReadError::Failed)?;
        if !i.deliver(read.execute()) {
            return Err(ReadError::Failed);
        }
        i.load_result()?;
        let Some((control, _)) = i.present().edit_copy else {
            return Ok(Opened::ReadOnly(i));
        };
        let version = match probe(&path) {
            Ok(version) if i.editable_matches(version.text()) => version,
            refused => {
                let reason = refused.map_or_else(
                    |error| ReadOnlyReason::from_probe(&error),
                    |_| ReadOnlyReason::Changed,
                );
                return Ok(Opened::ReadOnly(i.with_reason(reason)));
            }
        };
        let shown = i.shown().ok_or(ReadError::Failed)?;
        let table = i.take_table();
        let mut p = i
            .promote(control.activation.ok_or(ReadError::Failed)?)
            .ok_or(ReadError::Failed)?;
        p.initialize_opened_baseline(path, version, shown, table);
        Ok(Opened::Editable(p))
    }
}
