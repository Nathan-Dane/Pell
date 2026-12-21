use super::{Rejection, Revision};
use crate::pieces::{Snapshot, TypingRoot, narrow, offset};
use std::fmt;
use std::ops::Range;

/// Immutable content at one revision. Clone to retain it across edits.
/// A revision alone does not identify a session or authorize an edit.
#[derive(Clone)]
pub struct TextSnapshot(pub(super) Snapshot<TypingRoot>);

impl fmt::Debug for TextSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextSnapshot")
            .field("revision", &self.revision())
            .field("len_bytes", &self.len_bytes())
            .finish_non_exhaustive()
    }
}

impl TextSnapshot {
    pub fn revision(&self) -> Revision {
        self.0.revision()
    }

    pub fn len_bytes(&self) -> usize {
        // Construction and each replacement check the total before publication.
        narrow(self.0.root().len()).expect("validated document length")
    }

    /// Convert an absolute UTF-8 byte offset to UTF-16 code units in O(log N).
    /// Accept EOF and reject offsets past it or inside a scalar.
    pub fn byte_to_utf16(&self, byte: usize) -> Result<usize, Rejection> {
        let units = self.0.root().byte_to_utf16(offset(byte)?)?;
        narrow(units).map_err(Into::into)
    }

    /// Convert an absolute UTF-16 code unit offset to UTF-8 bytes in O(log N).
    /// Accept EOF and reject offsets past it or inside a surrogate pair.
    pub fn utf16_to_byte(&self, units: usize) -> Result<usize, Rejection> {
        let byte = self.0.root().utf16_to_byte(offset(units)?)?;
        narrow(byte).map_err(Into::into)
    }

    /// Borrow only the requested bytes. Both endpoints must be scalar boundaries.
    pub fn chunks(&self, range: Range<usize>) -> Result<impl Iterator<Item = &str>, Rejection> {
        self.0
            .root()
            .chunks(offset(range.start)?..offset(range.end)?)
            .map_err(Into::into)
    }

    /// Borrow a scalar-aligned range from last chunk to first. Text within
    /// each chunk stays in its original order.
    pub fn reverse_chunks(
        &self,
        range: Range<usize>,
    ) -> Result<impl Iterator<Item = &str>, Rejection> {
        self.0
            .root()
            .reverse_chunks(offset(range.start)?..offset(range.end)?)
            .map_err(Into::into)
    }
}
