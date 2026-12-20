use super::{Error, Node, Resident, Span, Storage};
use std::io::{self, Read};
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
