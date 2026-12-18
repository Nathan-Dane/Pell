//! The shared mutation path. Callers must authorize access before dispatch.
pub use pell_document::{Delta, EDITABLE_LIMIT, Rejection, is_raw_control};
use pell_document::{Document, Revision};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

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
    document: Document,
}

impl Session {
    pub fn new(text: String) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("session identifiers exhausted");
        Self {
            id,
            document: Document::new(&text),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            session: self.id,
            revision: self.document.revision(),
        }
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn apply(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection> {
        if expected.session != self.id {
            return Err(Rejection::Stale);
        }
        let revision = expected.revision;
        let outcome = match edit {
            Edit::Replace { range, value } => self.document.replace(revision, range, value),
            Edit::Undo => self.document.undo(revision),
            Edit::Redo => self.document.redo(revision),
        }?;
        Ok(EditOutcome {
            before: expected,
            snapshot: self.snapshot(),
            delta: outcome.delta,
        })
    }
}

#[derive(Debug)]
pub enum Edit<'a> {
    Replace { range: Range<usize>, value: &'a str },
    Undo,
    Redo,
}

/// A history intent to pair with the snapshot captured by the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryCommand {
    Undo,
    Redo,
}

impl HistoryCommand {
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
