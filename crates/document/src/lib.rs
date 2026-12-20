//! One UTF-8 session. Ranges refer to bytes at the supplied revision.
#[cfg(test)]
mod pieces;
mod text;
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

struct Change {
    start: usize,
    before: String,
    after: String,
}

impl Change {
    fn apply(&self, text: &mut TextSnapshot) -> Delta {
        self.splice(text, &self.before, &self.after)
    }

    fn undo(&self, text: &mut TextSnapshot) -> Delta {
        self.splice(text, &self.after, &self.before)
    }

    fn splice(&self, text: &mut TextSnapshot, before: &str, after: &str) -> Delta {
        let old = self.start..self.start + before.len();
        text.replace_range(old.clone(), after);
        Delta {
            old,
            new: self.start..self.start + after.len(),
        }
    }
}

enum Direction {
    Forward,
    Undo,
}

pub struct Document {
    text: TextSnapshot,
    history: Vec<Change>,
    cursor: usize,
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
        Self::from_text(TextSnapshot::new(text))
    }

    /// Read strict UTF-8 through EOF, consuming at most one byte beyond the limit.
    pub fn from_reader(reader: impl Read, max_bytes: u64) -> io::Result<Self> {
        TextSnapshot::read(reader, max_bytes).map(Self::from_text)
    }

    fn from_text(text: TextSnapshot) -> Self {
        Self {
            text,
            history: Vec::new(),
            cursor: 0,
            last_direction: None,
        }
    }

    pub fn content(&self) -> &TextSnapshot {
        &self.text
    }
    pub fn revision(&self) -> Revision {
        self.text.revision
    }
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }
    pub fn can_redo(&self) -> bool {
        self.cursor < self.history.len()
    }

    /// Borrow the text removed by the latest effective edit, including Undo
    /// and Redo. Identical replacements and refusals leave this edit intact.
    /// Matching ranges alone cannot prove revision or session identity.
    /// Callers must verify the exact transition before using these chunks.
    pub fn last_removed_chunks(&self, delta: &Delta) -> Option<impl Iterator<Item = &str>> {
        let (change, removed, inserted) = match self.last_direction.as_ref()? {
            Direction::Forward => {
                let change = self.history.get(self.cursor.checked_sub(1)?)?;
                (change, &change.before, &change.after)
            }
            Direction::Undo => {
                let change = self.history.get(self.cursor)?;
                (change, &change.after, &change.before)
            }
        };
        if delta.old.start != change.start
            || delta.new.start != change.start
            || delta.old.end != change.start.checked_add(removed.len())?
            || delta.new.end != change.start.checked_add(inserted.len())?
            || delta.new.end > self.text.len_bytes()
        {
            return None;
        }
        Some(std::iter::once(removed.as_str()))
    }

    fn check_revision(&self, expected: Revision) -> Result<(), Rejection> {
        if self.text.revision != expected {
            return Err(Rejection::Stale);
        }
        Ok(())
    }

    fn next_revision(&self) -> Result<Revision, Rejection> {
        self.text
            .revision
            .0
            .checked_add(1)
            .map(Revision)
            .ok_or(Rejection::RevisionExhausted)
    }

    fn finish(&mut self, revision: Revision, delta: Delta, direction: Direction) -> EditOutcome {
        self.text.revision = revision;
        self.last_direction = Some(direction);
        EditOutcome {
            revision,
            delta: Some(delta),
        }
    }

    pub fn replace(
        &mut self,
        expected: Revision,
        range: Range<usize>,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        self.check_revision(expected)?;
        if self.text.matches(range.clone(), value)? {
            return Ok(EditOutcome {
                revision: expected,
                delta: None,
            });
        }
        let next = self.next_revision()?;
        let change = Change {
            start: range.start,
            before: self.text.chunks(range)?.collect(),
            after: value.into(),
        };
        self.history.truncate(self.cursor);
        let delta = change.apply(&mut self.text);
        self.history.push(change);
        self.cursor += 1;
        Ok(self.finish(next, delta, Direction::Forward))
    }

    pub fn undo(&mut self, expected: Revision) -> Result<EditOutcome, Rejection> {
        self.check_revision(expected)?;
        let next = self.next_revision()?;
        let index = self.cursor.checked_sub(1).ok_or(Rejection::EmptyHistory)?;
        let change = &self.history[index];
        let delta = change.undo(&mut self.text);
        self.cursor = index;
        Ok(self.finish(next, delta, Direction::Undo))
    }

    pub fn redo(&mut self, expected: Revision) -> Result<EditOutcome, Rejection> {
        self.check_revision(expected)?;
        let next = self.next_revision()?;
        let change = self
            .history
            .get(self.cursor)
            .ok_or(Rejection::EmptyHistory)?;
        let delta = change.apply(&mut self.text);
        self.cursor += 1;
        Ok(self.finish(next, delta, Direction::Forward))
    }
}

#[test]
fn exhausted_revision_allows_only_identical_replacements() {
    let mut doc = Document::new("");
    doc.text.revision = Revision(u64::MAX - 3);
    let first = doc.replace(doc.revision(), 0..0, "ø").expect("insert");
    let second = doc.replace(first.revision, 2..2, "!").expect("append");
    doc.undo(second.revision).expect("leave redo available");

    let max = Revision(u64::MAX);
    let assert_unchanged = |doc: &Document| {
        assert_eq!(doc.content().len_bytes(), 2);
        assert!(doc.content().matches(0..2, "ø").expect("range"));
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
