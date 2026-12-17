/// Byte offsets in projected source. Shape start..end and retain end..next
/// as a single line ending. Only the final row has no ending.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceRow {
    pub start: usize,
    pub end: usize,
    pub next: usize,
}

impl SourceRow {
    /// The next row owns the offset after a complete break. The final row
    /// owns the end of the projection, even when that row is empty.
    pub fn precedes(self, byte: usize) -> bool {
        self.end < self.next && self.next <= byte
    }

    /// Clip to visible content. A native offset between CR and LF shares
    /// the preceding row's final caret without changing the source offset.
    pub fn column(self, byte: usize) -> usize {
        byte.min(self.end).saturating_sub(self.start)
    }
}

/// Include the empty row after a final break and the sole row of empty input.
pub fn source_rows(text: &str) -> impl Iterator<Item = SourceRow> + '_ {
    let mut cursor = Some(0);
    std::iter::from_fn(move || {
        let start = cursor.take()?;
        let Some(offset) = text[start..].find(['\r', '\n']) else {
            return Some(SourceRow {
                start,
                end: text.len(),
                next: text.len(),
            });
        };
        let end = start + offset;
        let ending = if text[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        let next = end + ending;
        cursor = Some(next);
        Some(SourceRow { start, end, next })
    })
}
