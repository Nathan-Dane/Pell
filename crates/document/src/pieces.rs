//! Persistent byte sequence. Only leaves refer to backing storage.
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    InvalidRange,
    Overflow,
    Pending,
    Changed,
    Unavailable,
    Cancelled,
    Stale,
    EmptyHistory,
    RevisionExhausted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Chunk<'a> {
    Bytes(&'a [u8]),
    Hole(u64),
}

/// One resident, nonempty prefix of the requested backing interval.
/// The returned generation identifies the bytes actually observed. A source
/// must never reuse a generation for different content or perform I/O here.
pub(super) trait Source: Send + Sync {
    fn prefix(&self, range: Range<u64>) -> Result<(u64, Chunk<'_>), Error>;
}

enum Backing {
    Original {
        source: Arc<dyn Source>,
        generation: u64,
    },
    Added(Arc<[u8]>),
}

impl Backing {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Original {
                    source: a,
                    generation: x,
                },
                Self::Original {
                    source: b,
                    generation: y,
                },
            ) => x == y && Arc::ptr_eq(a, b),
            (Self::Added(a), Self::Added(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn prefix(&self, range: Range<u64>) -> Result<Chunk<'_>, Error> {
        match self {
            Self::Original { source, generation } => {
                let (observed, chunk) = source.prefix(range)?;
                if observed != *generation {
                    return Err(Error::Changed);
                }
                Ok(chunk)
            }
            Self::Added(bytes) => {
                let start = usize::try_from(range.start).map_err(|_| Error::Overflow)?;
                let end = usize::try_from(range.end).map_err(|_| Error::Overflow)?;
                Ok(Chunk::Bytes(&bytes[start..end]))
            }
        }
    }
}

struct Span {
    backing: Arc<Backing>,
    range: Range<u64>,
}

impl Span {
    fn len(&self) -> u64 {
        self.range.end - self.range.start
    }

    fn prefix(&self, range: Range<u64>) -> Result<(Chunk<'_>, u64), Error> {
        debug_assert!(range.start < range.end && range.end <= self.len());
        // Both relative endpoints are bounded by the span length.
        let start = self.range.start + range.start;
        let end = self.range.start + range.end;
        let chunk = self.backing.prefix(start..end)?;
        let len = match chunk {
            Chunk::Bytes(bytes) => u64::try_from(bytes.len()).map_err(|_| Error::Overflow)?,
            Chunk::Hole(len) => len,
        };
        if len == 0 || len > end - start {
            return Err(Error::Unavailable);
        }
        Ok((chunk, len))
    }
}

enum Node {
    Leaf(Span),
    Branch {
        left: Tree,
        right: Tree,
        len: u64,
        height: u8,
    },
}

/// Empty only at the root. Branches always have two nonempty children.
#[derive(Clone, Default)]
pub(super) struct Tree(Option<Arc<Node>>);

impl Tree {
    pub(super) fn original(source: Arc<dyn Source>, generation: u64, len: u64) -> Self {
        Self::from_backing(Backing::Original { source, generation }, len)
    }

    pub(super) fn added(bytes: Arc<[u8]>) -> Result<Self, Error> {
        let len = u64::try_from(bytes.len()).map_err(|_| Error::Overflow)?;
        Ok(Self::from_backing(Backing::Added(bytes), len))
    }

    fn from_backing(backing: Backing, len: u64) -> Self {
        if len == 0 {
            return Self::default();
        }
        Self::leaf(Arc::new(backing), 0..len)
    }

    fn leaf(backing: Arc<Backing>, range: Range<u64>) -> Self {
        debug_assert!(range.start < range.end);
        Self(Some(Arc::new(Node::Leaf(Span { backing, range }))))
    }

    pub(super) fn len(&self) -> u64 {
        match self.0.as_deref() {
            None => 0,
            Some(Node::Leaf(span)) => span.len(),
            Some(Node::Branch { len, .. }) => *len,
        }
    }

    fn height(&self) -> u8 {
        match self.0.as_deref() {
            None => 0,
            Some(Node::Leaf(_)) => 1,
            Some(Node::Branch { height, .. }) => *height,
        }
    }

    fn children(&self) -> (&Self, &Self) {
        let Some(Node::Branch { left, right, .. }) = self.0.as_deref() else {
            unreachable!("an AVL subtree taller than one has children")
        };
        (left, right)
    }

    fn branch(left: &Self, right: &Self) -> Result<Self, Error> {
        debug_assert!(left.0.is_some() && right.0.is_some());
        debug_assert!(left.height().abs_diff(right.height()) <= 1);
        let len = left.len().checked_add(right.len()).ok_or(Error::Overflow)?;
        // Even a tree of single-byte leaves has height < 100 at u64::MAX.
        let height = 1 + left.height().max(right.height());
        Ok(Self(Some(Arc::new(Node::Branch {
            left: left.clone(),
            right: right.clone(),
            len,
            height,
        }))))
    }

    // Descend the taller spine. On return its modified child has grown by
    // at most one level, so a single or double AVL rotation suffices.
    fn concat(&self, other: &Self) -> Result<Self, Error> {
        if self.0.is_none() {
            return Ok(other.clone());
        }
        if other.0.is_none() {
            return Ok(self.clone());
        }
        if self.height() > other.height() + 1 {
            let (a, b) = self.children();
            return Self::balance(a, &b.concat(other)?);
        }
        if other.height() > self.height() + 1 {
            let (b, c) = other.children();
            return Self::balance(&self.concat(b)?, c);
        }
        Self::branch(self, other)
    }

    fn balance(left: &Self, right: &Self) -> Result<Self, Error> {
        if left.height() > right.height() + 1 {
            let (a, b) = left.children();
            if a.height() >= b.height() {
                return Self::branch(a, &Self::branch(b, right)?);
            }
            let (x, y) = b.children();
            return Self::branch(&Self::branch(a, x)?, &Self::branch(y, right)?);
        }
        if right.height() > left.height() + 1 {
            let (b, c) = right.children();
            if c.height() >= b.height() {
                return Self::branch(&Self::branch(left, b)?, c);
            }
            let (x, y) = b.children();
            return Self::branch(&Self::branch(left, x)?, &Self::branch(y, c)?);
        }
        Self::branch(left, right)
    }

    // Both flanks must survive so only the seams inside this leaf are new.
    // Return None before allocating if the validated edit touches a boundary.
    fn splice_interior(&self, old: Range<u64>, bytes: &Arc<[u8]>) -> Result<Option<Self>, Error> {
        debug_assert!(old.start <= old.end && old.end <= self.len() && !bytes.is_empty());
        if old.start == 0 || old.end == self.len() {
            return Ok(None);
        }
        match self.0.as_deref().expect("interior splice") {
            Node::Leaf(span) => {
                let start = span.range.start;
                let before = Self::leaf(span.backing.clone(), start..start + old.start);
                let after = Self::leaf(span.backing.clone(), start + old.end..span.range.end);
                let inserted = Self::added(bytes.clone())?;
                Ok(Some(before.join(&inserted)?.join(&after)?))
            }
            Node::Branch { left, right, .. } => {
                let cut = left.len();
                if old.end < cut {
                    left.splice_interior(old, bytes)?
                        .map(|edited| edited.concat(right))
                        .transpose()
                } else if old.start > cut {
                    right
                        .splice_interior(old.start - cut..old.end - cut, bytes)?
                        .map(|edited| left.concat(&edited))
                        .transpose()
                } else {
                    Ok(None)
                }
            }
        }
    }

    pub(super) fn split(&self, at: u64) -> Result<(Self, Self), Error> {
        if at > self.len() {
            return Err(Error::InvalidRange);
        }
        if at == 0 {
            return Ok((Self::default(), self.clone()));
        }
        if at == self.len() {
            return Ok((self.clone(), Self::default()));
        }
        match self.0.as_deref().expect("interior split") {
            Node::Leaf(span) => {
                // at is strictly inside the span, so mid cannot exceed end.
                let mid = span.range.start + at;
                Ok((
                    Self::leaf(span.backing.clone(), span.range.start..mid),
                    Self::leaf(span.backing.clone(), mid..span.range.end),
                ))
            }
            Node::Branch { left, right, .. } => {
                if at < left.len() {
                    let (a, b) = left.split(at)?;
                    Ok((a, b.concat(right)?))
                } else {
                    let (b, c) = right.split(at - left.len())?;
                    Ok((left.concat(&b)?, c))
                }
            }
        }
    }

    fn edge(&self, first: bool) -> Option<&Span> {
        match self.0.as_deref()? {
            Node::Leaf(span) => Some(span),
            Node::Branch { left, right, .. } => if first { left } else { right }.edge(first),
        }
    }

    pub(super) fn join(&self, other: &Self) -> Result<Self, Error> {
        // Only this seam can be new. Merging it preserves both outer edges.
        if let (Some(a), Some(b)) = (self.edge(false), other.edge(true))
            && a.range.end == b.range.start
            && a.backing.same(&b.backing)
        {
            let (before, _) = self.split(self.len() - a.len())?;
            let (_, after) = other.split(b.len())?;
            let merged = Self::leaf(a.backing.clone(), a.range.start..b.range.end);
            return before.concat(&merged)?.concat(&after);
        }
        self.concat(other)
    }

    /// Visit a logical interval in order. An error stops the stream, so any
    /// chunks already delivered represent only a prefix of the request.
    pub(super) fn read<'a>(
        &'a self,
        range: Range<u64>,
        visit: &mut impl FnMut(Chunk<'a>),
    ) -> Result<(), Error> {
        self.try_read(range, &mut |chunk| {
            visit(chunk);
            Ok(())
        })
    }

    fn try_read<'a>(
        &'a self,
        range: Range<u64>,
        visit: &mut impl FnMut(Chunk<'a>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if range.start > range.end || range.end > self.len() {
            return Err(Error::InvalidRange);
        }
        if range.is_empty() {
            return Ok(());
        }
        match self.0.as_deref().expect("nonempty interval") {
            Node::Branch { left, right, .. } => {
                let cut = left.len();
                if range.start < cut {
                    left.try_read(range.start..range.end.min(cut), visit)?;
                }
                if range.end > cut {
                    right.try_read(range.start.saturating_sub(cut)..range.end - cut, visit)?;
                }
            }
            Node::Leaf(span) => {
                let mut start = range.start;
                while start < range.end {
                    let (chunk, len) = span.prefix(start..range.end)?;
                    visit(chunk)?;
                    start += len;
                }
            }
        }
        Ok(())
    }
}

mod tests;
mod transaction;
