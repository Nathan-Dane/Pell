use super::{Error, Node, Resident, Span, Storage};
use std::ops::Range;
use std::sync::Arc;

const BLOCK_BYTES: usize = 4096;

fn slice(text: &str, range: Range<u64>) -> Result<&str, Error> {
    let start = usize::try_from(range.start).map_err(|_| Error::Overflow)?;
    let end = usize::try_from(range.end).map_err(|_| Error::Overflow)?;
    text.get(start..end).ok_or(Error::InvalidRange)
}

fn utf16_len(text: &str) -> Result<u64, Error> {
    u64::try_from(text.encode_utf16().count()).map_err(|_| Error::Overflow)
}

impl Storage for str {
    type Summary = u64;

    fn same(&self, other: &Self) -> bool {
        // Spans always hold an entire nonempty block, even after a split.
        std::ptr::eq(self, other)
    }

    fn summarize(&self, range: Range<u64>) -> Result<u64, Error> {
        utf16_len(slice(self, range)?)
    }

    fn combine(left: u64, right: u64) -> Result<u64, Error> {
        left.checked_add(right).ok_or(Error::Overflow)
    }
}

impl Span<str> {
    fn text(&self) -> &str {
        slice(&self.backing, self.range.clone()).expect("validated resident span")
    }
}

impl Resident {
    pub(crate) fn from_text(mut text: &str) -> Result<Self, Error> {
        let mut blocks = Vec::with_capacity(text.len().div_ceil(BLOCK_BYTES));
        while !text.is_empty() {
            let (block, rest) = text.split_at(text.floor_char_boundary(BLOCK_BYTES));
            let len = u64::try_from(block.len()).map_err(|_| Error::Overflow)?;
            blocks.push(Self::leaf(Arc::from(block), 0..len)?);
            text = rest;
        }
        Self::balanced(&blocks)
    }

    fn balanced(blocks: &[Self]) -> Result<Self, Error> {
        match blocks {
            [] => Ok(Self::default()),
            [only] => Ok(only.clone()),
            _ => {
                let (left, right) = blocks.split_at(blocks.len() / 2);
                Self::branch(&Self::balanced(left)?, &Self::balanced(right)?)
            }
        }
    }

    // Validate the boundary without counting units when only slicing.
    // The skipped totals are bounded by the root's checked summary.
    fn byte_prefix(&self, mut byte: u64) -> Result<(u64, &str), Error> {
        if byte > self.len() {
            return Err(Error::InvalidRange);
        }
        if byte == self.len() {
            return Ok((self.summary(), ""));
        }
        let mut tree = self;
        let mut skipped = 0;
        loop {
            match tree.0.as_deref().expect("byte before EOF") {
                Node::Leaf(span) => return Ok((skipped, slice(span.text(), 0..byte)?)),
                Node::Branch { left, right, .. } => {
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
        let (skipped, prefix) = self.byte_prefix(byte)?;
        str::combine(skipped, utf16_len(prefix)?)
    }

    pub(crate) fn utf16_to_byte(&self, units: u64) -> Result<u64, Error> {
        if units > self.summary() {
            return Err(Error::InvalidRange);
        }
        if units == self.summary() {
            return Ok(self.len());
        }
        match self.0.as_deref().expect("unit before EOF") {
            Node::Leaf(span) => {
                let mut remaining = usize::try_from(units).map_err(|_| Error::Overflow)?;
                for (byte, ch) in span.text().char_indices() {
                    if remaining == 0 {
                        return u64::try_from(byte).map_err(|_| Error::Overflow);
                    }
                    remaining = remaining
                        .checked_sub(ch.len_utf16())
                        .ok_or(Error::InvalidRange)?;
                }
                unreachable!("unit precedes the validated span end")
            }
            Node::Branch { left, right, .. } => {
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
        self.byte_prefix(range.start)?;
        self.byte_prefix(range.end)?;

        // Keep only intersecting subtrees on the path to the next leaf.
        let mut stack = Vec::new();
        if !range.is_empty() {
            stack.push((self, range));
        }
        Ok(std::iter::from_fn(move || {
            while let Some((tree, range)) = stack.pop() {
                match tree.0.as_deref().expect("nonempty interval") {
                    Node::Leaf(span) => {
                        return Some(slice(span.text(), range).expect("validated endpoints"));
                    }
                    Node::Branch { left, right, .. } => {
                        let cut = left.len();
                        let a = (left, range.start..range.end.min(cut));
                        let b = (
                            right,
                            range.start.saturating_sub(cut)..range.end.saturating_sub(cut),
                        );
                        for item in if reverse { [a, b] } else { [b, a] } {
                            if !item.1.is_empty() {
                                stack.push(item);
                            }
                        }
                    }
                }
            }
            None
        }))
    }
}

mod tests;
