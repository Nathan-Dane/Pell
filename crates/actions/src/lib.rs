//! The shared mutation path. Callers must authorize access before dispatch.
pub mod browse;
pub mod command;
mod disposal;
pub mod draft;
pub mod files;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod history;
mod resources;
pub mod settings;
pub mod styles;
mod workspace;

pub use workspace::{CloseStep, Workspace};

use command::{Access, Definition};
pub use pell_document::{Delta, EDITABLE_LIMIT, Rejection, TextSnapshot, is_raw_control};
use pell_document::{Document, Revision};
use resources::OwnedDocument;
pub use resources::{DocumentResources, SavedText};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

/// Process-local identity of one open item, including read-only inspections.
/// Survives a save or a tab move. Carries no permission to edit or write.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct OpenId(u64);

impl OpenId {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("open identifiers exhausted"),
        )
    }
}

impl Default for OpenId {
    fn default() -> Self {
        Self::new()
    }
}

/// An input target captured at presentation time, valid only in this process.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    session: u64,
    revision: Revision,
}

impl Snapshot {
    /// Compare ownership across revisions. Edits still require exact equality.
    pub fn same_session(self, other: Self) -> bool {
        self.session == other.session
    }
}

/// The resulting session target and the change from the supplied snapshot.
#[derive(Debug, Eq, PartialEq)]
pub struct EditOutcome {
    before: Snapshot,
    snapshot: Snapshot,
    delta: Option<Delta>,
}

impl EditOutcome {
    pub fn before(&self) -> Snapshot {
        self.before
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
    }

    pub fn delta(&self) -> Option<&Delta> {
        self.delta.as_ref()
    }
}

pub struct Session {
    id: u64,
    document: OwnedDocument,
    byte_limit: Option<usize>,
    draft: Option<Box<draft::Capture>>,
}

impl Session {
    /// Preserve the supplied text as-is. Replacements reject raw controls
    /// even though this session has no byte limit. If disposal capacity is
    /// full, the fresh session retries enrollment before building history.
    pub fn new(text: String) -> Self {
        Self::with_document(OwnedDocument::fresh(&text), None)
    }

    /// Validate the initial text and enforce the same policy on replacements.
    /// Returns Busy if the application cannot reserve a document slot.
    pub fn bounded(text: String, max_bytes: usize) -> Result<Self, Rejection> {
        check_size(text.len(), max_bytes)?;
        check_text(&text)?;
        Ok(Self::with_document(
            OwnedDocument::admit(&text)?,
            Some(max_bytes),
        ))
    }

    /// Apply a byte limit to a fresh session while retaining its snapshot.
    /// An existing limit remains in effect if it is stricter.
    pub fn try_bound_fresh(mut self, max_bytes: usize) -> Option<Self> {
        if self.document().can_undo() || self.document().can_redo() {
            return None;
        }
        let limit = self
            .byte_limit
            .map_or(max_bytes, |limit| limit.min(max_bytes));
        let content = self.document().content();
        let len = content.len_bytes();
        check_size(len, limit).ok()?;
        for chunk in content.chunks(0..len).ok()? {
            check_text(chunk).ok()?;
        }
        self.byte_limit = Some(limit);
        Some(self)
    }

    fn with_document(document: OwnedDocument, byte_limit: Option<usize>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("session identifiers exhausted");
        Self {
            id,
            document,
            byte_limit,
            draft: None,
        }
    }

    /// The maximum UTF-8 byte length, including any BOM in the text.
    pub fn byte_limit(&self) -> Option<usize> {
        self.byte_limit
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            session: self.id,
            revision: self.document().revision(),
        }
    }

    pub fn document(&self) -> &Document {
        self.document.get()
    }

    /// Retain the current text across edits. A full application lane returns
    /// Busy before cloning the root. Clone the handle to share one reservation.
    pub fn capture(&self) -> Result<SavedText, Rejection> {
        self.document.capture()
    }

    /// Record every later effective edit for draft recovery, with `prefix`
    /// (a BOM the editor keeps outside its text, or nothing) ahead of the text.
    /// The first effective edit queues the initial draft checkpoint. The host
    /// runs the returned worker and opens its draft store off the input path.
    /// Unbounded sessions stay unprotected.
    pub fn protect(&mut self, prefix: &'static str) -> Result<draft::Worker, draft::Unprotected> {
        if self.draft.is_some() {
            return Err(draft::Unprotected::Recording);
        }
        let (capture, worker) = draft::start(self.byte_limit, prefix, self.document().revision())?;
        self.draft = Some(Box::new(capture));
        Ok(worker)
    }

    /// Start a standalone worker with an initial checkpoint owed even if
    /// the session never receives another edit.
    pub fn protect_modified(
        &mut self,
        prefix: &'static str,
        label: &str,
    ) -> Result<draft::Worker, draft::Unprotected> {
        let mut worker = self.protect(prefix)?;
        worker.set_label(label);
        self.draft
            .as_mut()
            .expect("attached")
            .resync(&self.document);
        Ok(worker)
    }

    /// Read the worker's replies, retry a checkpoint that could not be queued
    /// and report the draft's protection. None when the session records none.
    /// Never blocks.
    pub fn refresh_protection(&mut self) -> Option<draft::Protection> {
        let document = &self.document;
        self.draft.as_mut().map(|capture| capture.refresh(document))
    }

    /// Check the target, UTF-8 range and admission policy without mutating history.
    pub fn check_replace(
        &self,
        expected: Snapshot,
        range: Range<usize>,
        value: &str,
    ) -> Result<(), Rejection> {
        if expected != self.snapshot() {
            return Err(Rejection::Stale);
        }
        let content = self.document().content();
        let removed = range.len();
        let _ = content.chunks(range)?;
        if let Some(limit) = self.byte_limit {
            // Construction and every history entry satisfy the same limit.
            let retained = content.len_bytes() - removed;
            check_size(value.len(), limit - retained)?;
        }
        check_text(value)
    }

    pub fn apply(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection> {
        if expected.session != self.id {
            return Err(Rejection::Stale);
        }
        let revision = expected.revision;
        let outcome = match edit {
            Edit::Replace { range, value } => {
                self.check_replace(expected, range.clone(), value)?;
                self.document.replace(revision, range, value)
            }
            Edit::Undo => self.document.get_mut().undo(revision),
            Edit::Redo => self.document.get_mut().redo(revision),
        }?;
        if let (Some(capture), Some(delta)) = (&mut self.draft, &outcome.delta) {
            capture.observe(&self.document, delta);
        }
        Ok(EditOutcome {
            before: expected,
            snapshot: self.snapshot(),
            delta: outcome.delta,
        })
    }
}

fn check_size(bytes: usize, max_bytes: usize) -> Result<(), Rejection> {
    if bytes > max_bytes {
        return Err(Rejection::TooLarge);
    }
    Ok(())
}

fn check_text(value: &str) -> Result<(), Rejection> {
    if value.chars().any(is_raw_control) {
        return Err(Rejection::RawControl);
    }
    Ok(())
}

pub const DOCUMENT_READ: Definition = Definition {
    id: "document.read",
    access: &[Access::Read],
    purpose: "Read committed text and its snapshot.",
};
pub const DOCUMENT_REPLACE: Definition = Definition {
    id: "document.replace",
    access: &[Access::Edit],
    purpose: "Replace a UTF-8 byte range in the document.",
};
pub const DOCUMENT_UNDO: Definition = Definition {
    id: "document.undo",
    access: &[Access::Edit],
    purpose: "Undo the last document edit.",
};
pub const DOCUMENT_REDO: Definition = Definition {
    id: "document.redo",
    access: &[Access::Edit],
    purpose: "Redo the last undone document edit.",
};

#[derive(Debug)]
pub enum Edit<'a> {
    Replace { range: Range<usize>, value: &'a str },
    Undo,
    Redo,
}

impl Edit<'_> {
    pub fn definition(&self) -> Definition {
        match self {
            Self::Replace { .. } => DOCUMENT_REPLACE,
            Self::Undo => HistoryCommand::Undo.definition(),
            Self::Redo => HistoryCommand::Redo.definition(),
        }
    }
}

/// A history intent to pair with the snapshot captured by the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryCommand {
    Undo,
    Redo,
}

impl HistoryCommand {
    pub fn definition(self) -> Definition {
        match self {
            Self::Undo => DOCUMENT_UNDO,
            Self::Redo => DOCUMENT_REDO,
        }
    }

    /// Reports whether the captured revision has history in this direction.
    pub fn is_available(self, session: &Session, expected: Snapshot) -> Result<bool, Rejection> {
        if expected != session.snapshot() {
            return Err(Rejection::Stale);
        }
        Ok(match self {
            Self::Undo => session.document().can_undo(),
            Self::Redo => session.document().can_redo(),
        })
    }

    /// Rechecks the original target even if availability was queried earlier.
    pub fn execute(
        self,
        session: &mut Session,
        expected: Snapshot,
    ) -> Result<EditOutcome, Rejection> {
        let edit = match self {
            Self::Undo => Edit::Undo,
            Self::Redo => Edit::Redo,
        };
        session.apply(expected, edit)
    }
}
