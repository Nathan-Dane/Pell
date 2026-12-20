use super::{Chunk, Error, Node, Tree};
use crate::Revision;
use std::ops::Range;
use std::sync::Arc;

struct Splice {
    remove: Range<u64>,
    insert: Vec<Arc<[u8]>>,
}

#[derive(Debug, Eq, PartialEq)]
struct Delta {
    old: Range<u64>,
    new: Range<u64>,
}

#[derive(Debug, Eq, PartialEq)]
struct Outcome {
    previous: Revision,
    revision: Revision,
    changes: Arc<[Delta]>,
}

// Maps belong to the edge from the preceding entry. The first entry
// has no predecessor and both maps are empty.
#[derive(Default)]
struct Entry {
    root: Tree,
    forward: Arc<[Delta]>,
    inverse: Arc<[Delta]>,
}

struct History {
    // The current entry is always last. Undo moves it to the top of redo.
    entries: Vec<Arc<Entry>>,
    redo: Vec<Arc<Entry>>,
    revision: Revision,
}

// The caller owns disposal of a detached branch outside the commit path.
type Retired = Vec<Arc<Entry>>;

#[derive(Clone)]
struct Snapshot {
    entry: Arc<Entry>,
    revision: Revision,
}

struct Prepared {
    base: Snapshot,
    next: Option<Arc<Entry>>,
}

impl History {
    fn new(root: Tree) -> Self {
        Self {
            entries: vec![Arc::new(Entry {
                root,
                ..Entry::default()
            })],
            redo: Vec::new(),
            revision: Revision::default(),
        }
    }

    fn current(&self) -> &Arc<Entry> {
        self.entries
            .last()
            .expect("history retains its initial entry")
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            entry: self.current().clone(),
            revision: self.revision,
        }
    }

    fn check(&self, base: &Snapshot) -> Result<(), Error> {
        // Even two empty trees have distinct entries. Undo can revisit
        // the very same entry, but never its previous revision.
        if self.revision != base.revision || !Arc::ptr_eq(self.current(), &base.entry) {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn advance(&mut self, changes: Arc<[Delta]>) -> Result<Outcome, Error> {
        let previous = self.revision;
        let revision = Revision(previous.0.checked_add(1).ok_or(Error::RevisionExhausted)?);
        self.revision = revision;
        Ok(Outcome {
            previous,
            revision,
            changes,
        })
    }

    fn commit(&mut self, prepared: Prepared) -> Result<(Outcome, Retired), Error> {
        self.check(&prepared.base)?;
        let Some(next) = prepared.next else {
            return Ok((
                Outcome {
                    previous: self.revision,
                    revision: self.revision,
                    changes: Arc::default(),
                },
                Vec::new(),
            ));
        };
        self.entries
            .try_reserve(1)
            .map_err(|_| Error::Unavailable)?;
        let outcome = self.advance(next.forward.clone())?;
        self.entries.push(next);
        Ok((outcome, std::mem::take(&mut self.redo)))
    }

    fn undo(&mut self, base: &Snapshot) -> Result<Outcome, Error> {
        self.check(base)?;
        if self.entries.len() == 1 {
            return Err(Error::EmptyHistory);
        }
        self.redo.try_reserve(1).map_err(|_| Error::Unavailable)?;
        let outcome = self.advance(base.entry.inverse.clone())?;
        self.redo.push(self.entries.pop().expect("current entry"));
        Ok(outcome)
    }

    fn redo(&mut self, base: &Snapshot) -> Result<Outcome, Error> {
        self.check(base)?;
        let next = self.redo.last().ok_or(Error::EmptyHistory)?;
        self.entries
            .try_reserve(1)
            .map_err(|_| Error::Unavailable)?;
        let outcome = self.advance(next.forward.clone())?;
        self.entries
            .push(self.redo.pop().expect("checked redo entry"));
        Ok(outcome)
    }
}

impl Snapshot {
    fn prepare(self, splices: &[Splice]) -> Result<Prepared, Error> {
        let original = &self.entry.root;
        let mut tail = original.clone();
        let mut root = Tree::default();
        let mut forward = Vec::with_capacity(splices.len());
        let mut consumed = 0;

        // Only join completed output prefixes. A temporary insertion into
        // the full original could overflow before a compensating deletion.
        for group in splices.chunk_by(|a, b| a.remove.start == b.remove.start) {
            let inserts = group.iter().filter(|s| s.remove.is_empty());
            let replacements = group.iter().filter(|s| !s.remove.is_empty());
            for splice in inserts.chain(replacements) {
                let old = splice.remove.clone();
                if old.start < consumed || old.end < old.start || old.end > original.len() {
                    return Err(Error::InvalidRange);
                }
                let (gap, rest) = tail.split(old.start - consumed)?;
                (_, tail) = rest.split(old.end - old.start)?;
                consumed = old.end;
                root = root.join(&gap)?;
                let start = root.len();
                for bytes in &splice.insert {
                    root = root.join(&Tree::added(bytes.clone())?)?;
                }
                forward.push(Delta {
                    old,
                    new: start..root.len(),
                });
            }
        }
        root = root.join(&tail)?;

        // Equality may short-circuit, but every inverse must be verified
        // through its last prefix, including for length-changing edits.
        for delta in &forward {
            original.read(delta.old.clone(), &mut |_| {})?;
        }
        let next = if original.identical(&root, &forward)? {
            None
        } else {
            let inverse = forward
                .iter()
                .map(|d| Delta {
                    old: d.new.clone(),
                    new: d.old.clone(),
                })
                .collect();
            Some(Arc::new(Entry {
                root,
                forward: forward.into(),
                inverse,
            }))
        };
        Ok(Prepared { base: self, next })
    }
}

impl Tree {
    // Read one checked prefix so the two streams can advance together
    // even when their leaf and backing block boundaries differ.
    fn prefix(&self, range: Range<u64>) -> Result<(Chunk<'_>, u64), Error> {
        debug_assert!(range.start < range.end && range.end <= self.len());
        match self.0.as_deref().expect("nonempty interval") {
            Node::Leaf(span) => span.prefix(range),
            Node::Branch { left, right, .. } => {
                let cut = left.len();
                if range.start < cut {
                    left.prefix(range.start..range.end.min(cut))
                } else {
                    right.prefix(range.start - cut..range.end - cut)
                }
            }
        }
    }

    fn identical(&self, result: &Self, changes: &[Delta]) -> Result<bool, Error> {
        if self.len() != result.len() {
            return Ok(false);
        }
        // Compare from the first edit until coordinates align again.
        // Shifted gaps participate in equality. Aligned gaps need no reads.
        let mut start = None;
        for change in changes {
            let mut at = *start.get_or_insert(change.old.start);
            if change.old.end != change.new.end {
                continue;
            }
            let end = change.old.end;
            while at < end {
                let (left, n) = self.prefix(at..end)?;
                let (right, m) = result.prefix(at..end)?;
                let len = n.min(m);
                if !equal_prefix(left, right, len)? {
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

fn equal_prefix(left: Chunk<'_>, right: Chunk<'_>, len: u64) -> Result<bool, Error> {
    // Two holes can share a prefix larger than the address space.
    let size = || usize::try_from(len).map_err(|_| Error::Overflow);
    Ok(match (left, right) {
        (Chunk::Hole(_), Chunk::Hole(_)) => true,
        (Chunk::Bytes(a), Chunk::Bytes(b)) => {
            let n = size()?;
            a[..n] == b[..n]
        }
        (Chunk::Bytes(a), _) | (_, Chunk::Bytes(a)) => a[..size()?].iter().all(|&b| b == 0),
    })
}

mod tests;
