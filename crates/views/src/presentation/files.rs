//! File authority and saved baselines belong to the editing session.
use super::{CloseRequest, Inspection, Model, NoteIdentity, Presenter, ReadError, Snapshot, en};
pub use crate::en::file as labels;
use pell_actions::{Rejection, SavedText, TextSnapshot};
use std::{
    any::Any,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Copy)]
pub struct Files {
    pub inspect: fn(PathBuf) -> Inspection,
    pub save_new: fn(&Path, &str) -> io::Result<()>,
    pub checked: Option<CheckedFiles>,
}

/// The host owns disk identity and must enforce the expected version on replace.
#[derive(Clone, Copy)]
pub struct CheckedFiles {
    /// Determine whether another spelling identifies the bound destination.
    pub same_destination: fn(&Path, &Path) -> io::Result<bool>,
    /// Compare a selected path with the object held at the last verified read or save.
    pub same_object: fn(&DiskVersion, &Path) -> io::Result<bool>,
    pub probe: fn(&Path) -> io::Result<DiskVersion>,
    /// Write the immutable prefix followed by the captured document chunks.
    pub create: fn(&Path, (&str, &TextSnapshot)) -> io::Result<DiskVersion>,
    pub replace: fn(&Path, &DiskVersion, (&str, &TextSnapshot)) -> io::Result<DiskVersion>,
}

/// Exact UTF-8 bytes (including any BOM) and a host-owned identity token.
#[derive(Clone)]
pub struct DiskVersion(Arc<DiskContents>);

struct DiskContents {
    text: Arc<str>,
    token: Box<dyn Any + Send + Sync>,
}

impl DiskVersion {
    pub fn new(text: String, token: impl Any + Send + Sync) -> Self {
        Self::from_shared_text(text.into(), token)
    }

    /// Each capture has its own identity even when the host reuses the same bytes.
    pub fn from_shared_text(text: Arc<str>, token: impl Any + Send + Sync) -> Self {
        Self(Arc::new(DiskContents {
            text,
            token: Box::new(token),
        }))
    }

    pub fn text(&self) -> &str {
        &self.0.text
    }

    pub(crate) fn same_capture(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn token<T: Any>(&self) -> Option<&T> {
        self.0.token.downcast_ref()
    }
}

#[test]
fn shared_text_does_not_identify_a_capture() {
    let text: Arc<str> = "\u{feff}note\r\n".into();
    let first = DiskVersion::from_shared_text(Arc::clone(&text), ());
    let second = DiskVersion::from_shared_text(text, ());
    assert!(std::ptr::eq(first.text(), second.text()));
    assert!(first.same_capture(&first.clone()));
    assert!(!first.same_capture(&second));
}

/// Worker input. Inspections and unversioned documents have only a path.
pub struct OpenTarget {
    pub(crate) path: PathBuf,
    pub(crate) version: Option<DiskVersion>,
}

impl From<PathBuf> for OpenTarget {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            version: None,
        }
    }
}

pub struct FileDetails<'a> {
    version: Option<&'a DiskVersion>,
    pub identity: NoteIdentity,
    destination: Option<&'a Path>,
    read_only: bool,
    disk_warning: Option<&'static str>,
}

impl FileDetails<'_> {
    pub fn open_target(&self) -> Option<OpenTarget> {
        Some(OpenTarget {
            path: self.destination?.to_owned(),
            version: self.version.cloned(),
        })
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
        } else if self.destination.is_none() {
            labels::DRAFT
        } else {
            labels::CLEAN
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
            identity: NoteIdentity {
                title: en::inspection_title(&name),
                name,
                modified: false,
            },
            destination: Some(path),
            version: None,
            read_only: true,
            disk_warning: None,
        }
    }
}

pub(super) struct Saved {
    path: PathBuf,
    pub(super) snapshot: Snapshot,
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
    snapshot: Snapshot,
    decision: Option<CloseRequest>,
    gate: Arc<WriteGate>,
}

impl DraftTarget {
    fn new(e: &super::Editor) -> Self {
        Self {
            snapshot: e.session.actions.snapshot(),
            decision: e.close,
            gate: e.session.write_gate.clone(),
        }
    }

    fn owns_baseline(&self, e: &super::Editor) -> bool {
        self.snapshot.same_session(e.session.actions.snapshot())
            && Arc::ptr_eq(&self.gate, &e.session.write_gate)
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static DRAFT_CAPTURES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub struct Draft {
    target: DraftTarget,
    prefix: &'static str,
    content: SavedText,
    bytes: OnceLock<String>,
    verified: Option<DiskVersion>,
    prior: Option<Arc<Saved>>,
    pub(crate) disk_changed: bool,
}

impl Draft {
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
            target: DraftTarget::new(e),
            prefix: e.session.prefix(),
            content: e.session.actions.capture()?,
            bytes: OnceLock::new(),
            verified: None,
            prior: e.session.saved.clone(),
            disk_changed: e.session.disk_changed,
        })
    }

    pub(crate) fn owns_draft(&self, draft: &Draft) -> bool {
        matches!(&self.0, Model::Editor(e)
            if draft.target.snapshot.same_session(e.session.actions.snapshot()))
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

    fn initialize_opened_baseline(&mut self, path: PathBuf, version: DiskVersion) {
        let Model::Editor(e) = &mut self.0 else {
            unreachable!("inspection promotion creates an editor");
        };
        e.session.set_saved(Saved {
            path,
            snapshot: e.session.actions.snapshot(),
            content: SavedContent::Checked(version),
        });
    }

    pub(crate) fn record_save(
        &mut self,
        draft: Draft,
        path: PathBuf,
        version: Option<DiskVersion>,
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
        e.session.set_saved(Saved {
            path,
            snapshot: draft.target.snapshot,
            content,
        });
        e.session.write_gate.retire();
        e.session.write_gate = Arc::default();
        e.session.disk_changed = false;
        if exact {
            e.pane.message = None;
            if complete_decision {
                e.close = None;
            }
        }
        true
    }

    pub fn can_save(&self) -> bool {
        matches!(&self.0, Model::Editor(e)
            if e.session.saved.as_ref().is_some_and(|saved| saved.version().is_some()))
    }

    pub(crate) fn note_disk_conflict(&mut self, draft: &Draft) {
        if self.owns_baseline(draft)
            && let Model::Editor(e) = &mut self.0
        {
            e.session.write_gate.retire();
            e.session.write_gate = Arc::default();
            e.session.disk_changed = true;
        }
    }

    pub fn disk_warning(&self) -> Option<&'static str> {
        matches!(&self.0, Model::Editor(e) if e.session.disk_changed)
            .then_some(labels::DISK_CHANGED)
    }

    pub fn save_status(&self) -> &'static str {
        if let Some(warning) = self.disk_warning() {
            warning
        } else if let Model::Editor(e) = &self.0 {
            if e.modified() {
                labels::MODIFIED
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
            identity: self.file_identity()?,
            destination: self.destination(),
            version: match &self.0 {
                Model::Editor(e) => e.session.saved.as_deref().and_then(Saved::version),
                _ => None,
            },
            read_only: false,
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
        let mut i = (self.inspect)(path.clone());
        let read = i.take_read().ok_or(ReadError::Failed)?;
        if !i.deliver(read.execute()) {
            return Err(ReadError::Failed);
        }
        i.load_result()?;
        let Some((control, _)) = i.present().edit_copy else {
            return Ok(Opened::ReadOnly(i.with_path(path)));
        };
        let Some(version) = self
            .checked
            .and_then(|checked| (checked.probe)(&path).ok())
            .filter(|version| i.editable_matches(version.text()))
        else {
            return Ok(Opened::ReadOnly(i.with_path(path)));
        };
        let mut p = i
            .promote(control.activation.ok_or(ReadError::Failed)?)
            .ok_or(ReadError::Failed)?;
        p.initialize_opened_baseline(path, version);
        Ok(Opened::Editable(p))
    }
}
