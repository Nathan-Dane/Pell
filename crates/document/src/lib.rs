//! One UTF-8 session. Ranges refer to bytes at the supplied revision.
mod pieces;
mod text;
use pieces::{Error, ResidentDocument};
use std::fmt;
use std::io::{self, Read};
use std::ops::Range;
pub use text::TextSnapshot;

/// Application limit in UTF-8 bytes for an editable note, including any leading BOM.
/// General document edits do not enforce this limit.
pub const EDITABLE_LIMIT: usize = 128 * 1024;

/// Controls that require raw inspection and cannot be inserted into an editable note.
pub fn is_raw_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\r' | '\n')
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Revision(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    Stale,
    InvalidRange,
    TooLarge,
    RawControl,
    EmptyHistory,
    RevisionExhausted,
    /// The caller could not reserve capacity for a detached redo branch.
    Busy,
    /// History could not allocate space for the operation.
    Unavailable,
}

impl From<Error> for Rejection {
    fn from(error: Error) -> Self {
        match error {
            Error::Stale => Self::Stale,
            Error::InvalidRange => Self::InvalidRange,
            Error::Overflow => Self::TooLarge,
            Error::Unavailable => Self::Unavailable,
            Error::EmptyHistory => Self::EmptyHistory,
            Error::RevisionExhausted => Self::RevisionExhausted,
            Error::RetirementBusy => Self::Busy,
            #[cfg(test)]
            Error::Pending | Error::Changed | Error::Cancelled => Self::Unavailable,
        }
    }
}

/// Half-open UTF-8 byte ranges before and after a single edit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Delta {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct EditOutcome {
    pub revision: Revision,
    pub delta: Option<Delta>,
}

/// Detached redo history. Dropping this releases the branch's shared entries.
#[must_use = "release the detached history when ready"]
pub struct RetiredBranch(pieces::RetiredBranch);

impl RetiredBranch {
    pub fn is_empty(&self) -> bool {
        self.0.len() == 0
    }
}

impl fmt::Debug for RetiredBranch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RetiredBranch")
            .field("is_empty", &self.is_empty())
            .finish_non_exhaustive()
    }
}

enum Direction {
    Forward,
    Undo,
}

pub struct Document {
    text: TextSnapshot,
    history: ResidentDocument,
    last_direction: Option<Direction>,
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("text", &self.text)
            .field("can_undo", &self.can_undo())
            .field("can_redo", &self.can_redo())
            .finish_non_exhaustive()
    }
}

impl Document {
    pub fn new(text: &str) -> Self {
        Self::from_history(ResidentDocument::new(text))
    }

    /// Read strict UTF-8 through EOF, consuming at most one byte beyond the limit.
    pub fn from_reader(reader: impl Read, max_bytes: u64) -> io::Result<Self> {
        ResidentDocument::from_reader(reader, max_bytes).map(Self::from_history)
    }

    fn from_history(history: ResidentDocument) -> Self {
        Self {
            text: TextSnapshot(history.content()),
            history,
            last_direction: None,
        }
    }

    pub fn content(&self) -> &TextSnapshot {
        &self.text
    }

    pub fn revision(&self) -> Revision {
        self.history.revision()
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Borrow the text removed by the latest effective edit, including Undo
    /// and Redo. Identical replacements and refusals leave this edit intact.
    /// Matching ranges alone cannot prove revision or session identity.
    /// Callers must verify the exact transition before using these chunks.
    pub fn last_removed_chunks(&self, delta: &Delta) -> Option<impl Iterator<Item = &str>> {
        self.history
            .removed_chunks(self.last_direction.as_ref()?, delta)
    }

    fn publish(&mut self, outcome: EditOutcome, direction: Direction) -> EditOutcome {
        if outcome.delta.is_some() {
            self.text = TextSnapshot(self.history.content());
            self.last_direction = Some(direction);
        }
        debug_assert_eq!(self.text.revision(), outcome.revision);
        outcome
    }

    /// Replace text and release any detached redo history synchronously.
    pub fn replace(
        &mut self,
        expected: Revision,
        range: Range<usize>,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        let (outcome, retired) = self.history.replace(expected, range, value)?;
        drop(retired);
        Ok(self.publish(outcome, Direction::Forward))
    }

    /// Call `try_reserve` only for an effective replacement that would discard redo.
    /// Returning false rejects the edit with [`Rejection::Busy`] before mutation.
    /// Keep any reservation until the returned branch is dropped, or release it
    /// if the operation fails after reservation.
    pub fn replace_with_reservation(
        &mut self,
        expected: Revision,
        range: Range<usize>,
        value: &str,
        try_reserve: impl FnOnce() -> bool,
    ) -> Result<(EditOutcome, RetiredBranch), Rejection> {
        let (outcome, retired) =
            self.history
                .replace_with_reservation(expected, range, value, || try_reserve().then_some(()))?;
        Ok((
            self.publish(outcome, Direction::Forward),
            RetiredBranch(retired),
        ))
    }

    pub fn undo(&mut self, expected: Revision) -> Result<EditOutcome, Rejection> {
        let outcome = self.history.undo(expected)?;
        Ok(self.publish(outcome, Direction::Undo))
    }

    pub fn redo(&mut self, expected: Revision) -> Result<EditOutcome, Rejection> {
        let outcome = self.history.redo(expected)?;
        Ok(self.publish(outcome, Direction::Forward))
    }
}

#[test]
fn exhausted_revision_allows_only_identical_replacements() {
    let mut history = ResidentDocument::new("");
    history.set_revision(Revision(u64::MAX - 3));
    let mut doc = Document::from_history(history);
    let first = doc.replace(doc.revision(), 0..0, "ø").expect("insert");
    let second = doc.replace(first.revision, 2..2, "!").expect("append");
    doc.undo(second.revision).expect("leave redo available");

    let max = Revision(u64::MAX);
    let assert_unchanged = |doc: &Document| {
        assert_eq!(doc.content().len_bytes(), 2);
        assert!(doc.content().chunks(0..2).expect("range").eq(["ø"]));
        assert_eq!(doc.revision(), max);
        assert!(doc.can_undo() && doc.can_redo());
    };
    assert_eq!(
        doc.replace(max, 0..2, "ø"),
        Ok(EditOutcome {
            revision: max,
            delta: None,
        })
    );
    assert_unchanged(&doc);
    assert_eq!(
        doc.replace(second.revision, 1..2, ""),
        Err(Rejection::Stale)
    );
    assert_unchanged(&doc);
    assert_eq!(doc.replace(max, 1..2, ""), Err(Rejection::InvalidRange));
    assert_unchanged(&doc);
    assert_eq!(
        doc.replace(max, 0..2, ""),
        Err(Rejection::RevisionExhausted)
    );
    assert_unchanged(&doc);
    assert_eq!(doc.redo(max), Err(Rejection::RevisionExhausted));
    assert_unchanged(&doc);
    assert_eq!(doc.undo(max), Err(Rejection::RevisionExhausted));
    assert_unchanged(&doc);
}
