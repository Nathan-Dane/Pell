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

    /// Borrow only the requested bytes. Both endpoints must be scalar boundaries.
    pub fn chunks(&self, range: Range<usize>) -> Result<impl Iterator<Item = &str>, Rejection> {
        Ok(self.slice(range)?.chunks())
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
