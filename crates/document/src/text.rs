use super::{Rejection, Revision};
use ropey::Rope;
use std::fmt;
use std::io::{self, Read};
use std::ops::Range;

/// Immutable content at one revision. Clone to retain it across edits.
/// A revision alone does not identify a session or authorize an edit.
#[derive(Clone)]
pub struct TextSnapshot {
    rope: Rope,
    pub(super) revision: Revision,
}

impl fmt::Debug for TextSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextSnapshot")
            .field("revision", &self.revision)
            .field("len_bytes", &self.len_bytes())
            .finish_non_exhaustive()
    }
}

impl TextSnapshot {
    pub(super) fn new(text: &str) -> Self {
        Self::from_rope(Rope::from_str(text))
    }

    pub(super) fn read(reader: impl Read, max_bytes: u64) -> io::Result<Self> {
        let mut input = reader.take(max_bytes);
        let rope = Rope::from_reader(&mut input)?;
        // A successful read at the limit may still be a truncated prefix.
        if input.limit() == 0 && input.into_inner().read(&mut [0])? != 0 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        Ok(Self::from_rope(rope))
    }

    fn from_rope(rope: Rope) -> Self {
        Self {
            rope,
            revision: Revision::default(),
        }
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Convert an absolute UTF-8 byte offset to UTF-16 code units in O(log N).
    /// Accept EOF and reject offsets past it or inside a scalar.
    pub fn byte_to_utf16(&self, byte: usize) -> Result<usize, Rejection> {
        let scalar = self
            .rope
            .try_byte_to_char(byte)
            .map_err(|_| Rejection::InvalidRange)?;
        if self.rope.char_to_byte(scalar) != byte {
            return Err(Rejection::InvalidRange);
        }
        Ok(self.rope.char_to_utf16_cu(scalar))
    }

    /// Convert an absolute UTF-16 code unit offset to UTF-8 bytes in O(log N).
    /// Accept EOF and reject offsets past it or inside a surrogate pair.
    pub fn utf16_to_byte(&self, units: usize) -> Result<usize, Rejection> {
        let scalar = self
            .rope
            .try_utf16_cu_to_char(units)
            .map_err(|_| Rejection::InvalidRange)?;
        if self.rope.char_to_utf16_cu(scalar) != units {
            return Err(Rejection::InvalidRange);
        }
        Ok(self.rope.char_to_byte(scalar))
    }

    /// Borrow only the requested bytes. Both endpoints must be scalar boundaries.
    pub fn chunks(&self, range: Range<usize>) -> Result<impl Iterator<Item = &str>, Rejection> {
        Ok(self.slice(range)?.chunks())
    }

    /// Borrow a scalar-aligned range from last chunk to first. Text within
    /// each chunk stays in its original order.
    pub fn reverse_chunks(
        &self,
        range: Range<usize>,
    ) -> Result<impl Iterator<Item = &str>, Rejection> {
        let slice = self.slice(range)?;
        let (chunks, ..) = slice.chunks_at_byte(slice.len_bytes());
        Ok(chunks.reversed())
    }

    fn slice(&self, range: Range<usize>) -> Result<ropey::RopeSlice<'_>, Rejection> {
        self.rope
            .get_byte_slice(range)
            .ok_or(Rejection::InvalidRange)
    }

    pub(super) fn matches(&self, range: Range<usize>, value: &str) -> Result<bool, Rejection> {
        Ok(self.slice(range)? == value)
    }

    // Only replay checked changes from the current history position.
    pub(super) fn replace_range(&mut self, range: Range<usize>, value: &str) {
        let start = self.rope.byte_to_char(range.start);
        if !range.is_empty() {
            let end = self.rope.byte_to_char(range.end);
            self.rope.remove(start..end);
        }
        if !value.is_empty() {
            self.rope.insert(start, value);
        }
    }
}
