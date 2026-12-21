//! Sparse UTF-16 conversions for immutable UTF-8 strings.
use pell_document::Rejection;
use std::ops::Range;

const STRIDE: usize = 256;

/// Keep checkpoints with the exact bytes they describe. The origin and end
/// are implicit, so short strings need no checkpoint allocation.
#[derive(Default, Eq, PartialEq)]
pub struct IndexedText {
    text: Box<str>,
    units: usize,
    checkpoints: Vec<(usize, usize)>,
}

impl IndexedText {
    pub fn new(text: &str) -> Self {
        let mut checkpoints = Vec::with_capacity(text.len().saturating_sub(1) / STRIDE);
        let mut units = 0;
        let mut byte = 0;
        // Round forward to keep each span between STRIDE and STRIDE + 3
        // bytes, except for the final span.
        while text.len() - byte > STRIDE {
            let next = text.ceil_char_boundary(byte + STRIDE);
            if next == text.len() {
                break;
            }
            units += text[byte..next].encode_utf16().count();
            checkpoints.push((next, units));
            byte = next;
        }
        units += text[byte..].encode_utf16().count();
        Self {
            text: text.into(),
            units,
            checkpoints,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len_utf16(&self) -> usize {
        self.units
    }

    pub fn byte_to_utf16(&self, byte: usize) -> Result<usize, Rejection> {
        if byte == self.text.len() {
            return Ok(self.units);
        }
        let i = self.checkpoints.partition_point(|&(b, _)| b <= byte);
        let (start, units) = self.checkpoints[..i].last().copied().unwrap_or_default();
        let tail = self.text.get(start..byte).ok_or(Rejection::InvalidRange)?;
        Ok(units + tail.encode_utf16().count())
    }

    fn utf16_to_byte(&self, units: usize) -> Result<usize, Rejection> {
        if units == self.units {
            return Ok(self.text.len());
        }
        let i = self.checkpoints.partition_point(|&(_, u)| u <= units);
        let (mut byte, mut offset) = self.checkpoints[..i].last().copied().unwrap_or_default();
        let mut chars = self.text[byte..].chars();
        while offset < units {
            let ch = chars.next().ok_or(Rejection::InvalidRange)?;
            byte += ch.len_utf8();
            offset += ch.len_utf16();
        }
        (offset == units)
            .then_some(byte)
            .ok_or(Rejection::InvalidRange)
    }

    /// Reject reversed ranges, surrogate interiors and offsets past EOF.
    pub fn byte_range(&self, range: Range<usize>) -> Result<Range<usize>, Rejection> {
        if range.start > range.end || range.end > self.units {
            return Err(Rejection::InvalidRange);
        }
        Ok(self.utf16_to_byte(range.start)?..self.utf16_to_byte(range.end)?)
    }
}
