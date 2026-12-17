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

#[derive(Debug)]
struct Change {
    start: usize,
    before: String,
    after: String,
}

impl Change {
    fn apply(&self, text: &mut String) -> Delta {
        self.splice(text, &self.before, &self.after)
    }

    fn undo(&self, text: &mut String) -> Delta {
        self.splice(text, &self.after, &self.before)
    }

    fn splice(&self, text: &mut String, before: &str, after: &str) -> Delta {
        let old = self.start..self.start + before.len();
        text.replace_range(old.clone(), after);
        Delta {
            old,
            new: self.start..self.start + after.len(),
        }
    }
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

    fn check_revision(&self, expected: Revision) -> Result<(), Rejection> {
        if self.revision != expected {
            return Err(Rejection::Stale);
        }
        Ok(())
    }

    fn next_revision(&self) -> Result<Revision, Rejection> {
        self.revision
            .0
            .checked_add(1)
            .map(Revision)
            .ok_or(Rejection::RevisionExhausted)
    }

    fn finish(&mut self, revision: Revision, delta: Delta) -> EditOutcome {
        self.revision = revision;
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
        let before = self
            .text
            .get(range.clone())
            .ok_or(Rejection::InvalidRange)?;
        if before == value {
            return Ok(EditOutcome {
                revision: expected,
                delta: None,
            });
        }
        let next = self.next_revision()?;
        let change = Change {
            start: range.start,
            before: before.into(),
            after: value.into(),
        };
        self.history.truncate(self.cursor);
        let delta = change.apply(&mut self.text);
        self.history.push(change);
        self.cursor += 1;
        Ok(self.finish(next, delta))
    }

    pub fn undo(&mut self, expected: Revision) -> Result<EditOutcome, Rejection> {
        self.check_revision(expected)?;
        let next = self.next_revision()?;
        let index = self.cursor.checked_sub(1).ok_or(Rejection::EmptyHistory)?;
        let change = &self.history[index];
        let delta = change.undo(&mut self.text);
        self.cursor = index;
        Ok(self.finish(next, delta))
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
        Ok(self.finish(next, delta))
    }
}

#[test]
fn exhausted_revision_allows_only_identical_replacements() {
    let mut doc = Document::new(String::new());
    doc.revision = Revision(u64::MAX - 3);
    let first = doc.replace(doc.revision(), 0..0, "ø").expect("insert");
    let second = doc.replace(first.revision, 2..2, "!").expect("append");
    doc.undo(second.revision).expect("leave redo available");

    let max = Revision(u64::MAX);
    let assert_unchanged = |doc: &Document| {
        assert_eq!(doc.text(), "ø");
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
