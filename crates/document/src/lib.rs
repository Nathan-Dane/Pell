//! One UTF-8 session. Ranges refer to bytes at the supplied revision.
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Revision(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    Stale,
    InvalidRange,
    EmptyHistory,
    RevisionExhausted,
}

#[derive(Debug)]
struct Change {
    start: usize,
    before: String,
    after: String,
}

#[derive(Debug)]
pub struct Document {
    text: String,
    revision: Revision,
    history: Vec<Change>,
    cursor: usize,
}

impl Document {
    pub fn new(text: String) -> Self {
        Self {
            text,
            revision: Revision::default(),
            history: Vec::new(),
            cursor: 0,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }
    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }
    pub fn can_redo(&self) -> bool {
        self.cursor < self.history.len()
    }

    fn next(&self, expected: Revision) -> Result<Revision, Rejection> {
        if self.revision != expected {
            return Err(Rejection::Stale);
        }
        expected
            .0
            .checked_add(1)
            .map(Revision)
            .ok_or(Rejection::RevisionExhausted)
    }

    pub fn replace(
        &mut self,
        expected: Revision,
        range: Range<usize>,
        value: &str,
    ) -> Result<Revision, Rejection> {
        let next = self.next(expected)?;
        let before = self
            .text
            .get(range.clone())
            .ok_or(Rejection::InvalidRange)?;
        if before == value {
            return Ok(expected);
        }
        let change = Change {
            start: range.start,
            before: before.into(),
            after: value.into(),
        };
        self.history.truncate(self.cursor);
        self.history.push(change);
        self.text.replace_range(range, value);
        self.cursor += 1;
        self.revision = next;
        Ok(next)
    }

    pub fn undo(&mut self, expected: Revision) -> Result<Revision, Rejection> {
        let next = self.next(expected)?;
        let index = self.cursor.checked_sub(1).ok_or(Rejection::EmptyHistory)?;
        let change = &self.history[index];
        self.text.replace_range(
            change.start..change.start + change.after.len(),
            &change.before,
        );
        self.cursor = index;
        self.revision = next;
        Ok(next)
    }

    pub fn redo(&mut self, expected: Revision) -> Result<Revision, Rejection> {
        let next = self.next(expected)?;
        let change = self
            .history
            .get(self.cursor)
            .ok_or(Rejection::EmptyHistory)?;
        self.text.replace_range(
            change.start..change.start + change.before.len(),
            &change.after,
        );
        self.cursor += 1;
        self.revision = next;
        Ok(next)
    }
}
