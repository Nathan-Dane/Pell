use super::Error;
#[cfg(test)]
use super::{Chunk, Tree, View};
use crate::Revision;
#[cfg(test)]
use std::ops::Range;
use std::sync::Arc;

#[cfg(test)]
struct Splice {
    remove: Range<u64>,
    insert: Vec<Arc<[u8]>>,
}

#[cfg(test)]
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Delta {
    old: Range<u64>,
    new: Range<u64>,
}

#[derive(Debug, Eq, PartialEq)]
struct Outcome<Changes> {
    previous: Revision,
    revision: Revision,
    changes: Changes,
}

// The initial entry has no predecessor. Its default edge describes no changes.
pub(crate) trait HistoryRoot {
    type Edge: Default;
    type Changes: Default;

    fn forward(edge: &Self::Edge) -> Result<Self::Changes, Error>;
    fn inverse(edge: &Self::Edge) -> Result<Self::Changes, Error>;
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Batch {
    forward: Arc<[Delta]>,
    inverse: Arc<[Delta]>,
}

#[cfg(test)]
impl HistoryRoot for Tree {
    type Edge = Batch;
    type Changes = Arc<[Delta]>;

    fn forward(edge: &Batch) -> Result<Self::Changes, Error> {
        Ok(edge.forward.clone())
    }

    fn inverse(edge: &Batch) -> Result<Self::Changes, Error> {
        Ok(edge.inverse.clone())
    }
}

struct Entry<Root: HistoryRoot> {
    root: Root,
    edge: Root::Edge,
}

struct History<Root: HistoryRoot> {
    // The current entry is always last. Undo moves it to the top of redo.
    entries: Vec<Arc<Entry<Root>>>,
    redo: Vec<Arc<Entry<Root>>>,
    revision: Revision,
}

// The caller owns disposal of a detached branch outside the commit path.
type Retired<Root> = Vec<Arc<Entry<Root>>>;
type Commit<Root> = (Outcome<<Root as HistoryRoot>::Changes>, Retired<Root>);

#[derive(Clone)]
pub(crate) struct Snapshot<Root: HistoryRoot> {
    entry: Arc<Entry<Root>>,
    revision: Revision,
}

struct Prepared<Root: HistoryRoot> {
    base: Snapshot<Root>,
    next: Option<Arc<Entry<Root>>>,
}

impl<Root: HistoryRoot> History<Root> {
    fn new(root: Root) -> Self {
        Self {
            entries: vec![Arc::new(Entry {
                root,
                edge: Root::Edge::default(),
            })],
            redo: Vec::new(),
            revision: Revision::default(),
        }
    }

    fn current(&self) -> &Arc<Entry<Root>> {
        self.entries
            .last()
            .expect("history retains its initial entry")
    }

    fn snapshot(&self) -> Snapshot<Root> {
        Snapshot {
            entry: self.current().clone(),
            revision: self.revision,
        }
    }

    fn check(&self, base: &Snapshot<Root>) -> Result<(), Error> {
        // Even two empty trees have distinct entries. Undo can revisit
        // the very same entry, but never its previous revision.
        if self.revision != base.revision || !Arc::ptr_eq(self.current(), &base.entry) {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn next_revision(&self) -> Result<Revision, Error> {
        self.revision
            .0
            .checked_add(1)
            .map(Revision)
            .ok_or(Error::RevisionExhausted)
    }

    fn advance(&mut self, changes: Root::Changes) -> Result<Outcome<Root::Changes>, Error> {
        let previous = self.revision;
        let revision = self.next_revision()?;
        self.revision = revision;
        Ok(Outcome {
            previous,
            revision,
            changes,
        })
    }

    fn commit(&mut self, prepared: Prepared<Root>) -> Result<Commit<Root>, Error> {
        self.check(&prepared.base)?;
        let Some(next) = prepared.next else {
            return Ok((
                Outcome {
                    previous: self.revision,
                    revision: self.revision,
                    changes: Root::Changes::default(),
                },
                Vec::new(),
            ));
        };
        let changes = Root::forward(&next.edge)?;
        self.entries
            .try_reserve(1)
            .map_err(|_| Error::Unavailable)?;
        let outcome = self.advance(changes)?;
        self.entries.push(next);
        Ok((outcome, std::mem::take(&mut self.redo)))
    }

    fn undo(&mut self, base: &Snapshot<Root>) -> Result<Outcome<Root::Changes>, Error> {
        self.check(base)?;
        if self.entries.len() == 1 {
            return Err(Error::EmptyHistory);
        }
        let changes = Root::inverse(&base.entry.edge)?;
        self.redo.try_reserve(1).map_err(|_| Error::Unavailable)?;
        let outcome = self.advance(changes)?;
        self.redo.push(self.entries.pop().expect("current entry"));
        Ok(outcome)
    }

    fn redo(&mut self, base: &Snapshot<Root>) -> Result<Outcome<Root::Changes>, Error> {
        self.check(base)?;
        let next = self.redo.last().ok_or(Error::EmptyHistory)?;
        let changes = Root::forward(&next.edge)?;
        self.entries
            .try_reserve(1)
            .map_err(|_| Error::Unavailable)?;
        let outcome = self.advance(changes)?;
        self.entries
            .push(self.redo.pop().expect("checked redo entry"));
        Ok(outcome)
    }
}

#[cfg(test)]
impl Snapshot<Tree> {
    fn prepare(self, splices: &[Splice]) -> Result<Prepared<Tree>, Error> {
        self.prepare_cancellable(splices, || false)
    }

    /// Cooperation ends when preparation returns. A resident source call,
    /// a tree operation, allocation, map conversion or cleanup can run to
    /// completion between polls. Commit still checks the captured snapshot.
    fn prepare_cancellable(
        self,
        mut splices: &[Splice],
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Prepared<Tree>, Error> {
        let mut check = || {
            if cancelled() {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        };
        check()?;
        let original = &self.entry.root;
        let mut tail = original.clone();
        let mut root = Tree::default();
        let mut forward = Vec::with_capacity(splices.len());
        let single = splices.len() == 1;
        let mut consumed = 0;

        // Only join completed output prefixes. A temporary insertion into
        // the full original could overflow before a compensating deletion.
        while let Some(first) = splices.first() {
            // Even a single position can have an arbitrarily large batch.
            let mut count = 1;
            while count < splices.len() && splices[count].remove.start == first.remove.start {
                check()?;
                count += 1;
            }
            let (group, rest) = splices.split_at(count);
            splices = rest;
            for insert_only in [true, false] {
                for splice in group {
                    check()?;
                    if splice.remove.is_empty() != insert_only {
                        continue;
                    }
                    let old = splice.remove.clone();
                    if old.start < consumed || old.end < old.start || old.end > original.len() {
                        return Err(Error::InvalidRange);
                    }
                    let new = if single
                        && let [bytes] = splice.insert.as_slice()
                        && !bytes.is_empty()
                        && let Some(edited) = original.splice_interior(old.clone(), bytes)?
                    {
                        check()?;
                        // The rebuilt path already includes the unchanged suffix.
                        root = edited;
                        tail = Tree::default();
                        old.start..root.len() - (original.len() - old.end)
                    } else {
                        let (gap, rest) = tail.split(old.start - consumed)?;
                        (_, tail) = rest.split(old.end - old.start)?;
                        root = root.join(&gap)?;
                        let start = root.len();
                        for bytes in &splice.insert {
                            check()?;
                            root = root.join(&Tree::added(bytes.clone())?)?;
                        }
                        start..root.len()
                    };
                    consumed = old.end;
                    forward.push(Delta { old, new });
                }
            }
        }
        if tail.0.is_some() {
            root = root.join(&tail)?;
        }

        // Equality may short-circuit, but every inverse must be verified
        // through its last prefix, including for length-changing edits.
        for delta in &forward {
            check()?;
            original.try_read(delta.old.clone(), &mut |_| check())?;
        }
        let next = if original.identical(&root, &forward, &mut check)? {
            None
        } else {
            check()?;
            let mut inverse = Vec::with_capacity(forward.len());
            for d in &forward {
                check()?;
                inverse.push(Delta {
                    old: d.new.clone(),
                    new: d.old.clone(),
                });
            }
            check()?;
            let forward = forward.into();
            check()?;
            Some(Arc::new(Entry {
                root,
                edge: Batch {
                    forward,
                    inverse: inverse.into(),
                },
            }))
        };
        check()?;
        Ok(Prepared { base: self, next })
    }
}

#[cfg(test)]
impl Tree {
    // Read one checked prefix so the two streams can advance together
    // even when their leaf and backing block boundaries differ.
    fn prefix(&self, range: Range<u64>) -> Result<(Chunk<'_>, u64), Error> {
        debug_assert!(range.start < range.end && range.end <= self.len());
        match self.view().expect("nonempty interval") {
            View::Leaf(span) => span.prefix(range),
            View::Branch { left, right, .. } => {
                let cut = left.len();
                if range.start < cut {
                    left.prefix(range.start..range.end.min(cut))
                } else {
                    right.prefix(range.start - cut..range.end - cut)
                }
            }
        }
    }

    fn identical(
        &self,
        result: &Self,
        changes: &[Delta],
        check: &mut impl FnMut() -> Result<(), Error>,
    ) -> Result<bool, Error> {
        if self.len() != result.len() {
            return Ok(false);
        }
        // Compare from the first edit until coordinates align again.
        // Shifted gaps participate in equality. Aligned gaps need no reads.
        let mut start = None;
        for change in changes {
            check()?;
            let mut at = *start.get_or_insert(change.old.start);
            if change.old.end != change.new.end {
                continue;
            }
            let end = change.old.end;
            while at < end {
                check()?;
                let (left, n) = self.prefix(at..end)?;
                check()?;
                let (right, m) = result.prefix(at..end)?;
                let len = n.min(m);
                if !equal_prefix(left, right, len, check)? {
                    return Ok(false);
                }
                at += len;
            }
            start = None;
        }
        debug_assert!(start.is_none());
        Ok(true)
    }
}

#[cfg(test)]
const COMPARE_BYTES: usize = 64 * 1024;

#[cfg(test)]
fn equal_prefix(
    left: Chunk<'_>,
    right: Chunk<'_>,
    len: u64,
    check: &mut impl FnMut() -> Result<(), Error>,
) -> Result<bool, Error> {
    // Two holes can share a prefix larger than the address space.
    let (bytes, other) = match (left, right) {
        (Chunk::Hole(_), Chunk::Hole(_)) => return Ok(true),
        (Chunk::Bytes(a), Chunk::Bytes(b)) => (a, Some(b)),
        (Chunk::Bytes(a), _) | (_, Chunk::Bytes(a)) => (a, None),
    };
    let n = usize::try_from(len).map_err(|_| Error::Overflow)?;
    for start in (0..n).step_by(COMPARE_BYTES) {
        check()?;
        let end = n.min(start + COMPARE_BYTES);
        let block = &bytes[start..end];
        let equal = match other {
            Some(b) => block == &b[start..end],
            None => block.iter().all(|&b| b == 0),
        };
        if !equal {
            return Ok(false);
        }
    }
    Ok(true)
}

mod document;
pub(crate) use document::{ResidentDocument, RetiredBranch, narrow, offset};
#[cfg(test)]
mod tests;
