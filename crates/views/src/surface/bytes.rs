use crate::presentation::{SourcePage, SourceSpan};
use std::ops::Range;

#[derive(Debug, Eq, PartialEq)]
pub struct ByteRow<'a> {
    /// Absolute file offset of the first byte in this row.
    pub offset: u64,
    pub runs: Vec<ByteRun<'a>>,
}

#[derive(Debug, Eq, PartialEq)]
pub enum ByteRun<'a> {
    Text(&'a str),
    Raw(&'a [u8]),
}

fn span_len(span: &SourceSpan) -> usize {
    match span {
        SourceSpan::Text(text) => text.len(),
        SourceSpan::Raw(raw) => raw.len(),
    }
}

pub(crate) fn rows(
    page: &SourcePage,
    columns: usize,
    visible: Range<usize>,
) -> Option<Vec<ByteRow<'_>>> {
    const PAGE: usize = 8 * 1024;
    if !matches!(columns, 8 | 16) || page.spans.len() > PAGE {
        return None;
    }
    // Validate the entire page from span lengths before returning any prefix.
    let mut total = 0;
    for len in page.spans.iter().map(span_len) {
        if len > PAGE - total {
            return None;
        }
        total += len;
    }
    page.offset.checked_add(total as u64)?;

    let mut rows = Vec::new();
    if visible.is_empty() || visible.start >= total {
        return Some(rows);
    }

    // A scalar can push the next row back by up to three bytes. Walk only
    // this page's prefix and allocate runs only for requested rows.
    let mut index = 0;
    let mut used = 0;
    let mut position = 0;
    for span in &page.spans {
        let len = span_len(span);
        let mut start = 0;
        while start < len {
            let mut end = len.min(start + columns - used);
            if let SourceSpan::Text(text) = span {
                end = text.floor_char_boundary(end);
            }
            if end == start {
                index += 1;
                if index == visible.end {
                    return Some(rows);
                }
                used = 0;
                continue;
            }
            if index >= visible.start {
                if used == 0 {
                    rows.push(ByteRow {
                        offset: page.offset + position as u64,
                        runs: Vec::new(),
                    });
                }
                let run = match span {
                    SourceSpan::Text(text) => ByteRun::Text(&text[start..end]),
                    SourceSpan::Raw(raw) => ByteRun::Raw(&raw[start..end]),
                };
                rows.last_mut()?.runs.push(run);
            }
            position += end - start;
            used += end - start;
            start = end;
        }
    }
    Some(rows)
}
