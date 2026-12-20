use super::{Delta, Entry, History, Prepared, Retired, Snapshot};
use crate::pieces::{Error, Resident};
use crate::{EditOutcome, Revision};
use std::io::{self, Read};
use std::ops::Range;
use std::sync::Arc;

pub(crate) struct ResidentDocument(History<Resident>);

pub(crate) struct RetiredBranch {
    entries: Retired<Resident>,
}

impl RetiredBranch {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl Snapshot<Resident> {
    pub(crate) fn revision(&self) -> Revision {
        self.revision
    }

    pub(crate) fn root(&self) -> &Resident {
        &self.entry.root
    }

    fn matches(&self, range: Range<u64>, value: &str) -> Result<bool, Error> {
        // Validate both scalar boundaries even if the lengths differ.
        let mut chunks = self.root().chunks(range.clone())?;
        Ok(range.end - range.start == offset(value.len())?
            && chunks.try_fold(value, str::strip_prefix) == Some(""))
    }
}

fn offset(byte: usize) -> Result<u64, Error> {
    u64::try_from(byte).map_err(|_| Error::Overflow)
}

fn narrow(byte: u64) -> Result<usize, Error> {
    usize::try_from(byte).map_err(|_| Error::Overflow)
}

// Convert the single edge before moving either history stack.
fn edit_delta(changes: &[Delta]) -> Result<crate::Delta, Error> {
    let [Delta { old, new }] = changes else {
        return Err(Error::Unavailable);
    };
    Ok(crate::Delta {
        old: narrow(old.start)?..narrow(old.end)?,
        new: narrow(new.start)?..narrow(new.end)?,
    })
}

impl ResidentDocument {
    pub(crate) fn new(text: &str) -> Self {
        let root = Resident::from_text(text).expect("a UTF-8 string fits resident coordinates");
        Self(History::new(root))
    }

    pub(crate) fn from_reader(reader: impl Read, max_bytes: u64) -> io::Result<Self> {
        let root = Resident::read(reader, max_bytes)?;
        narrow(root.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
        Ok(Self(History::new(root)))
    }

    pub(crate) fn content(&self) -> Snapshot<Resident> {
        self.0.snapshot()
    }

    pub(crate) fn revision(&self) -> Revision {
        self.0.revision
    }

    pub(crate) fn can_undo(&self) -> bool {
        self.0.entries.len() > 1
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.0.redo.is_empty()
    }

    fn base(&self, expected: Revision) -> Result<Snapshot<Resident>, Error> {
        if expected != self.revision() {
            return Err(Error::Stale);
        }
        Ok(self.content())
    }

    pub(crate) fn replace(
        &mut self,
        expected: Revision,
        range: Range<usize>,
        value: &str,
    ) -> Result<(EditOutcome, RetiredBranch), Error> {
        let base = self.base(expected)?;
        let original = base.root();
        let old = offset(range.start)?..offset(range.end)?;
        if base.matches(old.clone(), value)? {
            return Ok((
                EditOutcome {
                    revision: expected,
                    delta: None,
                },
                RetiredBranch {
                    entries: Vec::new(),
                },
            ));
        }

        self.0.next_revision()?;
        let inserted = offset(value.len())?;
        let removed = old.end - old.start;
        let len = (original.len() - removed)
            .checked_add(inserted)
            .ok_or(Error::Overflow)?;
        narrow(len)?;
        let new = old.start..old.start.checked_add(inserted).ok_or(Error::Overflow)?;
        let forward: Arc<[Delta]> = Arc::from([Delta {
            old: old.clone(),
            new: new.clone(),
        }]);
        let delta = edit_delta(&forward)?;
        // Only the physical block grows. Both history edges describe this edit alone.
        let root = if old.is_empty()
            && !value.is_empty()
            && let [previous] = base.entry.forward.as_ref()
            && previous.old.is_empty()
            && !previous.new.is_empty()
            && previous.new.end == old.start
            && let Some(packed) = original.extend_insertion(previous.new.clone(), value)?
        {
            packed
        } else {
            original.splice(old.clone(), value)?
        };
        let next = Arc::new(Entry {
            root,
            forward,
            inverse: Arc::from([Delta { old: new, new: old }]),
        });
        let (outcome, entries) = self.0.commit(Prepared {
            base,
            next: Some(next),
        })?;
        Ok((
            EditOutcome {
                revision: outcome.revision,
                delta: Some(delta),
            },
            RetiredBranch { entries },
        ))
    }

    pub(crate) fn undo(&mut self, expected: Revision) -> Result<EditOutcome, Error> {
        let base = self.base(expected)?;
        // Document checks exhaustion before empty history, unlike raw transactions.
        self.0.next_revision()?;
        if !self.can_undo() {
            return Err(Error::EmptyHistory);
        }
        let delta = edit_delta(&base.entry.inverse)?;
        let outcome = self.0.undo(&base)?;
        Ok(EditOutcome {
            revision: outcome.revision,
            delta: Some(delta),
        })
    }

    pub(crate) fn redo(&mut self, expected: Revision) -> Result<EditOutcome, Error> {
        let base = self.base(expected)?;
        self.0.next_revision()?;
        let next = self.0.redo.last().ok_or(Error::EmptyHistory)?;
        let delta = edit_delta(&next.forward)?;
        let outcome = self.0.redo(&base)?;
        Ok(EditOutcome {
            revision: outcome.revision,
            delta: Some(delta),
        })
    }
}

mod tests;
