//! Source positions in UTF-8 bytes.
pub mod find;
pub mod grapheme;
pub mod lines;
pub mod utf16;

use pell_document::{Delta, Rejection, TextSnapshot};

/// Which side of text inserted at this offset retains the anchor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Affinity {
    Before,
    After,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Anchor {
    pub byte: usize,
    pub affinity: Affinity,
}

impl Anchor {
    pub fn check(self, text: &TextSnapshot) -> Result<(), Rejection> {
        text.chunks(self.byte..self.byte).map(|_| ())
    }

    /// Keep the outer boundaries of a nonempty replacement attached to
    /// their respective sides. Interior positions follow their affinity.
    pub fn remap(self, delta: &Delta) -> Result<Self, Rejection> {
        let byte = if self.byte < delta.old.start {
            self.byte
        } else if self.byte > delta.old.end {
            delta
                .new
                .end
                .checked_add(self.byte - delta.old.end)
                .ok_or(Rejection::InvalidRange)?
        } else if !delta.old.is_empty() && self.byte == delta.old.start {
            delta.new.start
        } else if !delta.old.is_empty() && self.byte == delta.old.end {
            delta.new.end
        } else {
            match self.affinity {
                Affinity::Before => delta.new.start,
                Affinity::After => delta.new.end,
            }
        };
        Ok(Self { byte, ..self })
    }
}
