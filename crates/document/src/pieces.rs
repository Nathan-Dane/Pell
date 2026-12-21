//! Persistent byte sequence. Only leaves refer to backing storage.
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    InvalidRange,
    Overflow,
    #[cfg(test)]
    Pending,
    #[cfg(test)]
    Changed,
    Unavailable,
    #[cfg(test)]
    Cancelled,
    Stale,
    EmptyHistory,
    RevisionExhausted,
    RetirementBusy,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Chunk<'a> {
    Bytes(&'a [u8]),
    Hole(u64),
}

#[cfg(test)]
/// One resident, nonempty prefix of the requested backing interval.
/// The returned generation identifies the bytes actually observed. A source
/// must never reuse a generation for different content or perform I/O here.
pub(super) trait Source: Send + Sync {
    fn prefix(&self, range: Range<u64>) -> Result<(u64, Chunk<'_>), Error>;
}

#[cfg(test)]
pub(super) enum Backing {
    Original {
        source: Arc<dyn Source>,
        generation: u64,
    },
    Added(Arc<[u8]>),
}

// The raw tree needs only byte lengths. Additional coordinates belong to
// the backing that can validate them, including when a leaf is split.
pub(super) trait Storage {
    // Only the stored representation is compact. All arithmetic and views
    // use full logical coordinates, including when rebuilding a split path.
    type LeafUnits: Copy + TryFrom<Self::Summary> + Into<Self::Summary>;
    type Length: Copy + TryFrom<u64> + Into<u64>;
    type Total: Copy + TryFrom<Self::Summary> + Into<Self::Summary>;
    type Wide;
    fn wide(branch: WideBranch<Self>) -> Result<Self::Wide, Error>;
    fn unpack(wide: &Self::Wide) -> &WideBranch<Self>;

    type Offset: Copy + TryFrom<u64> + Into<u64>;
    type Summary: Copy + Default;

    fn same(&self, other: &Self) -> bool;
    fn summarize(&self, range: Range<u64>) -> Result<Self::Summary, Error>;
    fn combine(left: Self::Summary, right: Self::Summary) -> Result<Self::Summary, Error>;
}

#[cfg(test)]
impl Storage for Backing {
    type Offset = u64;
    type Summary = ();
    type LeafUnits = ();
    type Length = u64;
    type Total = ();
    type Wide = std::convert::Infallible;

    fn wide(_: WideBranch<Self>) -> Result<Self::Wide, Error> {
        Err(Error::Overflow)
    }

    fn unpack(wide: &Self::Wide) -> &WideBranch<Self> {
        match *wide {}
    }

    fn summarize(&self, _: Range<u64>) -> Result<(), Error> {
        Ok(())
    }

    fn combine(_: (), _: ()) -> Result<(), Error> {
        Ok(())
    }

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
}

#[cfg(test)]
impl Backing {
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

// A borrowed projection avoids retaining a second backing handle or storing
// the padding of a nested span in every node. Chunks borrow the root directly.
struct Span<'a, B: Storage + ?Sized> {
    backing: &'a Arc<B>,
    summary: B::Summary,
    range: Range<u64>,
}

impl<B: Storage + ?Sized> Span<'_, B> {
    fn len(&self) -> u64 {
        self.range.end - self.range.start
    }
}

#[cfg(test)]
impl<'a> Span<'a, Backing> {
    fn prefix(&self, range: Range<u64>) -> Result<(Chunk<'a>, u64), Error> {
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

enum Node<B: Storage + ?Sized> {
    Leaf {
        backing: Arc<B>,
        start: B::Offset,
        end: B::Offset,
        units: B::LeafUnits,
    },
    Branch {
        left: Sequence<B>,
        right: Sequence<B>,
        len: B::Length,
        total: B::Total,
        height: u8,
    },
    Wide(B::Wide),
}

pub(super) struct WideBranch<B: Storage + ?Sized> {
    left: Sequence<B>,
    right: Sequence<B>,
    len: u64,
    summary: B::Summary,
    height: u8,
}

enum View<'a, B: Storage + ?Sized> {
    Leaf(Span<'a, B>),
    Branch {
        left: &'a Sequence<B>,
        right: &'a Sequence<B>,
        len: u64,
        summary: B::Summary,
        height: u8,
    },
}

/// Empty only at the root. Branches always have two nonempty children.
pub(super) struct Sequence<B: Storage + ?Sized>(Option<Arc<Node<B>>>);

#[cfg(test)]
pub(super) type Tree = Sequence<Backing>;
pub(super) type Resident = Sequence<str>;

impl<B: Storage + ?Sized> Clone for Sequence<B> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<B: Storage + ?Sized> Default for Sequence<B> {
    fn default() -> Self {
        Self(None)
    }
}

#[cfg(test)]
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
        Self::leaf(Arc::new(backing), 0..len).expect("raw spans have no extra summary")
    }
}

impl<B: Storage + ?Sized> Sequence<B> {
    fn leaf(backing: Arc<B>, range: Range<u64>) -> Result<Self, Error> {
        debug_assert!(range.start < range.end);
        let summary = backing.summarize(range.clone())?;
        let start = B::Offset::try_from(range.start).map_err(|_| Error::Overflow)?;
        let end = B::Offset::try_from(range.end).map_err(|_| Error::Overflow)?;
        let units = B::LeafUnits::try_from(summary).map_err(|_| Error::Overflow)?;
        Ok(Self(Some(Arc::new(Node::Leaf {
            backing,
            start,
            end,
            units,
        }))))
    }

    fn view(&self) -> Option<View<'_, B>> {
        Some(match self.0.as_deref()? {
            Node::Leaf {
                backing,
                start,
                end,
                units,
            } => View::Leaf(Span {
                backing,
                range: (*start).into()..(*end).into(),
                summary: (*units).into(),
            }),
            Node::Branch {
                left,
                right,
                len,
                total,
                height,
            } => View::Branch {
                left,
                right,
                len: (*len).into(),
                summary: (*total).into(),
                height: *height,
            },
            Node::Wide(wide) => {
                let branch = B::unpack(wide);
                View::Branch {
                    left: &branch.left,
                    right: &branch.right,
                    len: branch.len,
                    summary: branch.summary,
                    height: branch.height,
                }
            }
        })
    }

    fn summary(&self) -> B::Summary {
        match self.view() {
            None => B::Summary::default(),
            Some(View::Leaf(span)) => span.summary,
            Some(View::Branch { summary, .. }) => summary,
        }
    }

    pub(super) fn len(&self) -> u64 {
        match self.view() {
            None => 0,
            Some(View::Leaf(span)) => span.len(),
            Some(View::Branch { len, .. }) => len,
        }
    }

    fn height(&self) -> u8 {
        match self.view() {
            None => 0,
            Some(View::Leaf(_)) => 1,
            Some(View::Branch { height, .. }) => height,
        }
    }

    fn children(&self) -> (&Self, &Self) {
        let Some(View::Branch { left, right, .. }) = self.view() else {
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
        let summary = B::combine(left.summary(), right.summary())?;
        let node = match (B::Length::try_from(len), B::Total::try_from(summary)) {
            (Ok(len), Ok(total)) => Node::Branch {
                left: left.clone(),
                right: right.clone(),
                len,
                total,
                height,
            },
            _ => Node::Wide(B::wide(WideBranch {
                left: left.clone(),
                right: right.clone(),
                len,
                summary,
                height,
            })?),
        };
        Ok(Self(Some(Arc::new(node))))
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
}

#[cfg(test)]
impl Tree {
    // Both flanks must survive so only the seams inside this leaf are new.
    // Return None before allocating if the validated edit touches a boundary.
    fn splice_interior(&self, old: Range<u64>, bytes: &Arc<[u8]>) -> Result<Option<Self>, Error> {
        debug_assert!(old.start <= old.end && old.end <= self.len() && !bytes.is_empty());
        if old.start == 0 || old.end == self.len() {
            return Ok(None);
        }
        match self.view().expect("interior splice") {
            View::Leaf(span) => {
                let start = span.range.start;
                let before = Self::leaf(span.backing.clone(), start..start + old.start)?;
                let after = Self::leaf(span.backing.clone(), start + old.end..span.range.end)?;
                let inserted = Self::added(bytes.clone())?;
                Ok(Some(before.join(&inserted)?.join(&after)?))
            }
            View::Branch { left, right, .. } => {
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
}

impl<B: Storage + ?Sized> Sequence<B> {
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
        match self.view().expect("interior split") {
            View::Leaf(span) => {
                // at is strictly inside the span, so mid cannot exceed end.
                let range = span.range;
                let mid = range.start + at;
                Ok((
                    Self::leaf(span.backing.clone(), range.start..mid)?,
                    Self::leaf(span.backing.clone(), mid..range.end)?,
                ))
            }
            View::Branch { left, right, .. } => {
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

    fn edge(&self, first: bool) -> Option<Span<'_, B>> {
        match self.view()? {
            View::Leaf(span) => Some(span),
            View::Branch { left, right, .. } => if first { left } else { right }.edge(first),
        }
    }

    pub(super) fn join(&self, other: &Self) -> Result<Self, Error> {
        // Only this seam can be new. Merging it preserves both outer edges.
        if let (Some(a), Some(b)) = (self.edge(false), other.edge(true))
            && a.range.end == b.range.start
            && a.backing.same(b.backing)
        {
            let (before, _) = self.split(self.len() - a.len())?;
            let (_, after) = other.split(b.len())?;
            let merged = Self::leaf(a.backing.clone(), a.range.start..b.range.end)?;
            return before.concat(&merged)?.concat(&after);
        }
        self.concat(other)
    }
}

#[cfg(test)]
impl Tree {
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
        match self.view().expect("nonempty interval") {
            View::Branch { left, right, .. } => {
                let cut = left.len();
                if range.start < cut {
                    left.try_read(range.start..range.end.min(cut), visit)?;
                }
                if range.end > cut {
                    right.try_read(range.start.saturating_sub(cut)..range.end - cut, visit)?;
                }
            }
            View::Leaf(span) => {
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

mod resident;
#[cfg(test)]
mod tests;
mod transaction;
mod typing;
pub(crate) use transaction::{ResidentDocument, RetiredBranch, Snapshot, narrow, offset};
pub(crate) use typing::TypingRoot;
