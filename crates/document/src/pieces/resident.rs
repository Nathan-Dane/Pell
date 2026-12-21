use super::{Error, Resident, Span, Storage, View, WideBranch};
use std::io::{self, Read};
use std::ops::Range;
use std::sync::Arc;

const BLOCK_BYTES: usize = 4096;
const RUN_BYTES: usize = 64;

fn slice(text: &str, range: Range<u64>) -> Result<&str, Error> {
    let start = usize::try_from(range.start).map_err(|_| Error::Overflow)?;
    let end = usize::try_from(range.end).map_err(|_| Error::Overflow)?;
    text.get(start..end).ok_or(Error::InvalidRange)
}

fn utf16_len(text: &str) -> Result<u64, Error> {
    u64::try_from(text.encode_utf16().count()).map_err(|_| Error::Overflow)
}

// Three bytes per total leave room for the height and enum tag. Wider
// subtrees carry both full totals out of line, including on 32-bit hosts.
#[derive(Clone, Copy)]
pub(crate) struct U24([u8; 3]);

impl TryFrom<u64> for U24 {
    type Error = Error;

    fn try_from(value: u64) -> Result<Self, Error> {
        match value.to_le_bytes() {
            [a, b, c, 0, 0, 0, 0, 0] => Ok(Self([a, b, c])),
            _ => Err(Error::Overflow),
        }
    }
}

impl From<U24> for u64 {
    fn from(value: U24) -> Self {
        let [a, b, c] = value.0;
        Self::from_le_bytes([a, b, c, 0, 0, 0, 0, 0])
    }
}

impl Storage for str {
    type Offset = u16;
    type LeafUnits = u16;
    type Length = U24;
    type Total = U24;
    type Wide = Box<WideBranch<Self>>;
    type Summary = u64;

    fn wide(branch: WideBranch<Self>) -> Result<Self::Wide, Error> {
        Ok(Box::new(branch))
    }

    fn unpack(wide: &Self::Wide) -> &WideBranch<Self> {
        wide
    }

    fn same(&self, other: &Self) -> bool {
        // Spans always hold an entire nonempty block, even after a split.
        std::ptr::eq(self, other)
    }

    fn summarize(&self, range: Range<u64>) -> Result<u64, Error> {
        let text = slice(self, range.clone())?;
        if text.is_ascii() {
            return Ok(range.end - range.start);
        }
        utf16_len(text)
    }

    fn combine(left: u64, right: u64) -> Result<u64, Error> {
        left.checked_add(right).ok_or(Error::Overflow)
    }
}

impl<'a> Span<'a, str> {
    fn text(&self) -> &'a str {
        slice(self.backing, self.range.clone()).expect("validated resident span")
    }

    fn byte_at_unit(&self, units: u64) -> Result<u64, Error> {
        let text = self.text();
        let reverse = units > self.summary / 2;
        let distance = if reverse { self.summary - units } else { units };
        let mut remaining = usize::try_from(distance).map_err(|_| Error::Overflow)?;
        let mut chars = text.chars();
        while remaining != 0 {
            let ch = if reverse {
                chars.next_back()
            } else {
                chars.next()
            }
            .expect("distance within validated span");
            remaining = remaining
                .checked_sub(ch.len_utf16())
                .ok_or(Error::InvalidRange)?;
        }
        let bytes = chars.as_str().len();
        u64::try_from(if reverse { bytes } else { text.len() - bytes }).map_err(|_| Error::Overflow)
    }
}

// Perfect subtrees in decreasing height order, one per set bit of the block count.
#[derive(Default)]
struct Builder {
    pending: Vec<Resident>,
}

impl Builder {
    fn push(&mut self, block: &str) -> Result<(), Error> {
        let mut tree = Resident::block(block)?;
        while let Some(left) = self.pending.last()
            && left.height() == tree.height()
        {
            tree = Resident::branch(left, &tree)?;
            self.pending.pop();
        }
        self.pending.push(tree);
        Ok(())
    }

    fn finish(mut self) -> Result<Resident, Error> {
        let mut tree = self.pending.pop().unwrap_or_default();
        while let Some(left) = self.pending.pop() {
            tree = left.concat(&tree)?;
        }
        Ok(tree)
    }
}

impl Resident {
    fn block(text: &str) -> Result<Self, Error> {
        let len = u64::try_from(text.len()).map_err(|_| Error::Overflow)?;
        Self::leaf(Arc::from(text), 0..len)
    }

    // The document has already checked both scalar boundaries and equality.
    pub(super) fn splice(&self, old: Range<u64>, value: &str) -> Result<Self, Error> {
        debug_assert!(old.start <= old.end && old.end <= self.len());
        if !value.is_empty()
            && value.len() <= BLOCK_BYTES
            && let Some(root) = self.splice_block(old.clone(), value)?
        {
            return Ok(root);
        }
        let (left, tail) = self.split(old.start)?;
        let (_, right) = tail.split(old.end - old.start)?;
        left.join(&Self::from_text(value)?)?.join(&right)
    }

    // The current entry inserted exactly 'previous'. A small insertion always
    // creates a fresh block, either alone or by extending another such block.
    // Thus any prefix in the same whole leaf is also exclusively inserted text.
    pub(super) fn extend_insertion(
        &self,
        previous: Range<u64>,
        value: &str,
    ) -> Result<Option<Self>, Error> {
        if value.len() >= RUN_BYTES {
            return Ok(None);
        }
        match self.view().expect("nonempty previous insertion") {
            View::Leaf(span) => {
                let prefix = span.text();
                if previous.end != span.len()
                    || prefix.len() != span.backing.len()
                    || prefix.len() > RUN_BYTES - value.len()
                {
                    return Ok(None);
                }
                let mut bytes = [0; RUN_BYTES];
                let run = &mut bytes[..prefix.len() + value.len()];
                run[..prefix.len()].copy_from_slice(prefix.as_bytes());
                run[prefix.len()..].copy_from_slice(value.as_bytes());
                Self::block(str::from_utf8(run).expect("two complete UTF-8 strings")).map(Some)
            }
            View::Branch { left, right, .. } => {
                // Replacing one leaf preserves height and every sibling.
                let cut = left.len();
                if previous.end <= cut {
                    left.extend_insertion(previous, value)?
                        .map(|edited| Self::branch(&edited, right))
                        .transpose()
                } else if previous.start >= cut {
                    right
                        .extend_insertion(previous.start - cut..previous.end - cut, value)?
                        .map(|edited| Self::branch(left, &edited))
                        .transpose()
                } else {
                    Ok(None)
                }
            }
        }
    }

    // A fresh block cannot coalesce with either neighbor. Every other seam
    // survives unchanged, so concat can skip the edge searches in join.
    fn splice_block(&self, old: Range<u64>, value: &str) -> Result<Option<Self>, Error> {
        if old.end == 0 {
            return Self::block(value)?.concat(self).map(Some);
        }
        if old.start == self.len() {
            return self.concat(&Self::block(value)?).map(Some);
        }
        match self.view().expect("nonempty edit target") {
            View::Leaf(span) => {
                let mut edited = Self::block(value)?;
                // Both relative offsets are bounded by the validated span.
                let Range { start, end } = span.range;
                if old.start != 0 {
                    let before = Self::leaf(span.backing.clone(), start..start + old.start)?;
                    edited = before.concat(&edited)?;
                }
                if old.end != span.len() {
                    let after = Self::leaf(span.backing.clone(), start + old.end..end)?;
                    edited = edited.concat(&after)?;
                }
                Ok(Some(edited))
            }
            View::Branch { left, right, .. } => {
                let cut = left.len();
                if old.end <= cut {
                    left.splice_block(old, value)?
                        .map(|edited| edited.concat(right))
                        .transpose()
                } else if old.start >= cut {
                    right
                        .splice_block(old.start - cut..old.end - cut, value)?
                        .map(|edited| left.concat(&edited))
                        .transpose()
                } else {
                    Ok(None)
                }
            }
        }
    }

    pub(crate) fn from_text(mut text: &str) -> Result<Self, Error> {
        if !text.is_empty() && text.len() <= BLOCK_BYTES {
            return Self::block(text);
        }
        let mut builder = Builder::default();
        while !text.is_empty() {
            let (block, rest) = text.split_at(text.floor_char_boundary(BLOCK_BYTES));
            builder.push(block)?;
            text = rest;
        }
        builder.finish()
    }

    pub(crate) fn read(reader: impl Read, max_bytes: u64) -> io::Result<Self> {
        let mut input = reader.take(max_bytes);
        let mut builder = Builder::default();
        let mut buffer = [0; BLOCK_BYTES];
        let mut filled = 0;
        let mut valid = 0;
        loop {
            let count = input.read(&mut buffer[filled..])?;
            filled += count;
            // Validate only new bytes and the incomplete scalar on short reads.
            // At a block boundary validate the whole slice to borrow it as str.
            let flush = count == 0 || filled == BLOCK_BYTES;
            let start = if flush { 0 } else { valid };
            let text = match str::from_utf8(&buffer[start..filled]) {
                Ok(text) => text,
                Err(error) if count != 0 && error.error_len().is_none() => {
                    str::from_utf8(&buffer[start..start + error.valid_up_to()])
                        .expect("valid UTF-8 prefix")
                }
                Err(_) => return Err(io::ErrorKind::InvalidData.into()),
            };
            valid = start + text.len();
            if !flush {
                continue;
            }
            if !text.is_empty() {
                builder.push(text).map_err(|_| io::ErrorKind::InvalidData)?;
            }
            if count == 0 {
                break;
            }
            // Carry at most three bytes into the next block.
            buffer.copy_within(valid..filled, 0);
            filled -= valid;
            valid = 0;
        }
        if input.limit() == 0 && input.into_inner().read(&mut [0])? != 0 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        builder
            .finish()
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }

    // Slicing needs the same boundary validation but no local unit count.
    fn byte_prefix(&self, mut byte: u64, count: bool) -> Result<u64, Error> {
        if byte > self.len() {
            return Err(Error::InvalidRange);
        }
        let mut tree = self;
        let mut skipped = 0;
        loop {
            // Every non-ASCII scalar uses more bytes than UTF-16 units.
            // All partial totals are bounded by the checked root summary.
            if byte == tree.len() {
                return Ok(skipped + tree.summary());
            }
            if byte == 0 || tree.len() == tree.summary() {
                return Ok(skipped + byte);
            }
            match tree.view().expect("byte before EOF") {
                View::Leaf(span) => {
                    let at = usize::try_from(byte).map_err(|_| Error::Overflow)?;
                    let (prefix, suffix) = span
                        .text()
                        .split_at_checked(at)
                        .ok_or(Error::InvalidRange)?;
                    if !count {
                        return Ok(skipped);
                    }
                    let local = if prefix.len() <= suffix.len() {
                        utf16_len(prefix)?
                    } else {
                        span.summary - utf16_len(suffix)?
                    };
                    return Ok(skipped + local);
                }
                View::Branch { left, right, .. } => {
                    if byte < left.len() {
                        tree = left;
                    } else {
                        byte -= left.len();
                        skipped += left.summary();
                        tree = right;
                    }
                }
            }
        }
    }

    pub(crate) fn byte_to_utf16(&self, byte: u64) -> Result<u64, Error> {
        self.byte_prefix(byte, true)
    }

    pub(crate) fn utf16_to_byte(&self, units: u64) -> Result<u64, Error> {
        if units > self.summary() {
            return Err(Error::InvalidRange);
        }
        if units == self.summary() {
            return Ok(self.len());
        }
        if units == 0 || self.summary() == self.len() {
            return Ok(units);
        }
        match self.view().expect("unit before EOF") {
            View::Leaf(span) => span.byte_at_unit(units),
            View::Branch { left, right, .. } => {
                if units < left.summary() {
                    left.utf16_to_byte(units)
                } else {
                    Ok(left.len() + right.utf16_to_byte(units - left.summary())?)
                }
            }
        }
    }

    pub(crate) fn chunks(&self, range: Range<u64>) -> Result<impl Iterator<Item = &str>, Error> {
        self.ordered_chunks(range, false)
    }

    pub(crate) fn reverse_chunks(
        &self,
        range: Range<u64>,
    ) -> Result<impl Iterator<Item = &str>, Error> {
        self.ordered_chunks(range, true)
    }

    fn ordered_chunks(
        &self,
        range: Range<u64>,
        reverse: bool,
    ) -> Result<impl Iterator<Item = &str>, Error> {
        if range.start > range.end {
            return Err(Error::InvalidRange);
        }
        self.byte_prefix(range.start, false)?;
        self.byte_prefix(range.end, false)?;

        // Two adjacent leaves fork only once, regardless of tree height.
        // Keep that sibling inline, spilling only nested forks.
        let mut current = (!range.is_empty()).then_some((self, range));
        let mut deferred = None;
        let mut overflow = Vec::new();
        Ok(std::iter::from_fn(move || {
            let (mut tree, mut range) = current.take()?;
            loop {
                match tree.view().expect("nonempty interval") {
                    View::Leaf(span) => {
                        current = overflow.pop().or_else(|| deferred.take());
                        return Some(slice(span.text(), range).expect("validated endpoints"));
                    }
                    View::Branch { left, right, .. } => {
                        let cut = left.len();
                        if range.end <= cut {
                            tree = left;
                        } else if range.start >= cut {
                            tree = right;
                            range = range.start - cut..range.end - cut;
                        } else {
                            let a = (left, range.start..cut);
                            let b = (right, 0..range.end - cut);
                            let (first, later) = if reverse { (b, a) } else { (a, b) };
                            if deferred.is_none() {
                                deferred = Some(later);
                            } else {
                                overflow.push(later);
                            }
                            (tree, range) = first;
                        }
                    }
                }
            }
        }))
    }
}

#[cfg(test)]
mod tests;
