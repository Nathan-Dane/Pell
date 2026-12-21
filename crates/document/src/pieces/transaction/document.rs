use super::{Entry, History, HistoryRoot, Outcome, Prepared, Retired, Snapshot};
use crate::pieces::{Error, Resident, TypingRoot};
use crate::{Delta, EditOutcome, Revision};
use std::io::{self, Read};
use std::ops::Range;
use std::sync::Arc;

pub(crate) struct ResidentDocument(History<TypingRoot>);

pub(crate) struct RetiredBranch<P = ()> {
    // Fields drop in declaration order. Release all branch references
    // before returning capacity to the caller.
    entries: Retired<TypingRoot>,
    _permit: Option<P>,
}

impl<P> RetiredBranch<P> {
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl Snapshot<TypingRoot> {
    pub(crate) fn revision(&self) -> Revision {
        self.revision
    }

    pub(crate) fn root(&self) -> &TypingRoot {
        &self.entry.root
    }

    fn matches(&self, range: Range<u64>, value: &str) -> Result<bool, Error> {
        // Validate both scalar boundaries even if the lengths differ.
        let mut chunks = self.root().chunks(range.clone())?;
        Ok(range.end - range.start == offset(value.len())?
            && chunks.try_fold(value, str::strip_prefix) == Some(""))
    }
}

pub(crate) fn offset(byte: usize) -> Result<u64, Error> {
    u64::try_from(byte).map_err(|_| Error::Overflow)
}

pub(crate) fn narrow(byte: u64) -> Result<usize, Error> {
    usize::try_from(byte).map_err(|_| Error::Overflow)
}

#[derive(Default)]
pub(crate) struct ResidentEdge {
    start: u64,
    old_end: u64,
    new_end: u64,
}

impl ResidentEdge {
    fn directed(start: u64, old_end: u64, new_end: u64) -> Result<Option<Delta>, Error> {
        // Only the initial entry has two empty ranges.
        if start == old_end && start == new_end {
            return Ok(None);
        }
        let start = narrow(start)?;
        Ok(Some(Delta {
            old: start..narrow(old_end)?,
            new: start..narrow(new_end)?,
        }))
    }
}

impl HistoryRoot for TypingRoot {
    type Edge = ResidentEdge;
    type Changes = Option<Delta>;

    fn forward(edge: &ResidentEdge) -> Result<Self::Changes, Error> {
        ResidentEdge::directed(edge.start, edge.old_end, edge.new_end)
    }

    fn inverse(edge: &ResidentEdge) -> Result<Self::Changes, Error> {
        ResidentEdge::directed(edge.start, edge.new_end, edge.old_end)
    }
}

impl From<Outcome<Option<Delta>>> for EditOutcome {
    fn from(outcome: Outcome<Option<Delta>>) -> Self {
        debug_assert_eq!(
            outcome.previous != outcome.revision,
            outcome.changes.is_some()
        );
        Self {
            revision: outcome.revision,
            delta: outcome.changes,
        }
    }
}

impl ResidentDocument {
    pub(crate) fn new(text: &str) -> Self {
        let root = Resident::from_text(text).expect("a UTF-8 string fits resident coordinates");
        Self(History::new(TypingRoot::from(root)))
    }

    pub(crate) fn from_reader(reader: impl Read, max_bytes: u64) -> io::Result<Self> {
        let root = Resident::read(reader, max_bytes)?;
        narrow(root.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
        Ok(Self(History::new(TypingRoot::from(root))))
    }

    pub(crate) fn content(&self) -> Snapshot<TypingRoot> {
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

    pub(crate) fn removed_chunks(
        &self,
        direction: &crate::Direction,
        delta: &Delta,
    ) -> Option<impl Iterator<Item = &str>> {
        // Undo moves the source of the removed text to the redo stack.
        let (current, earlier) = self.0.entries.split_last()?;
        let (source, shape) = match direction {
            crate::Direction::Forward => {
                (earlier.last()?, TypingRoot::forward(&current.edge).ok()??)
            }
            crate::Direction::Undo => {
                let undone = self.0.redo.last()?;
                (undone, TypingRoot::inverse(&undone.edge).ok()??)
            }
        };
        if shape != *delta {
            return None;
        }
        let old = offset(shape.old.start).ok()?..offset(shape.old.end).ok()?;
        source.root.chunks(old).ok()
    }

    #[cfg(test)]
    pub(crate) fn set_revision(&mut self, revision: Revision) {
        self.0.revision = revision;
    }

    fn base(&self, expected: Revision) -> Result<Snapshot<TypingRoot>, Error> {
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
        self.replace_with_reservation(expected, range, value, || Some(()))
    }

    /// The caller must try to reserve without blocking. On RetirementBusy
    /// the same edit can be retried against the original revision.
    pub(crate) fn replace_with_reservation<P: Send>(
        &mut self,
        expected: Revision,
        range: Range<usize>,
        value: &str,
        try_reserve: impl FnOnce() -> Option<P>,
    ) -> Result<(EditOutcome, RetiredBranch<P>), Error> {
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
                    _permit: None,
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
        let edge = ResidentEdge {
            start: old.start,
            old_end: old.end,
            new_end: old.start.checked_add(inserted).ok_or(Error::Overflow)?,
        };
        let permit = if self.can_redo() {
            Some(try_reserve().ok_or(Error::RetirementBusy)?)
        } else {
            None
        };
        let previous = &base.entry.edge;
        // Only the physical block grows. The edge describes this edit alone.
        let root = if old.is_empty()
            && !value.is_empty()
            && previous.start == previous.old_end
            && previous.start < previous.new_end
            && previous.new_end == old.start
            && let Some(packed) =
                original.extend_insertion(previous.start..previous.new_end, value)?
        {
            packed
        } else {
            original.splice(old, value)?
        };
        let next = Arc::new(Entry { root, edge });
        let (outcome, entries) = self.0.commit(Prepared {
            base,
            next: Some(next),
        })?;
        Ok((
            outcome.into(),
            RetiredBranch {
                entries,
                _permit: permit,
            },
        ))
    }

    pub(crate) fn undo(&mut self, expected: Revision) -> Result<EditOutcome, Error> {
        let base = self.base(expected)?;
        // Document checks exhaustion before empty history, unlike raw transactions.
        self.0.next_revision()?;
        self.0.undo(&base).map(Into::into)
    }

    pub(crate) fn redo(&mut self, expected: Revision) -> Result<EditOutcome, Error> {
        let base = self.base(expected)?;
        self.0.next_revision()?;
        self.0.redo(&base).map(Into::into)
    }
}

#[cfg(test)]
mod tests;
