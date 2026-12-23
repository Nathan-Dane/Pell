//! Extended grapheme boundaries at absolute UTF-8 byte offsets.
//!
//! The starting offset must be a scalar boundary, but may be inside a
//! grapheme. `max_bytes` bounds the span available to the cursor, including
//! lookahead and earlier context. Retry with a larger limit on `Incomplete`.

use pell_document::TextSnapshot;
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidOffset,
    Incomplete,
}

/// Each grapheme of a short label with its byte offset. This reads all of the
/// text, so use the bounded queries below for documents.
pub fn indices(text: &str) -> impl DoubleEndedIterator<Item = (usize, &str)> {
    text.grapheme_indices(true)
}

/// Strictly earlier boundary, or `None` at the start of the snapshot.
pub fn previous(
    text: &TextSnapshot,
    byte: usize,
    max_bytes: usize,
) -> Result<Option<usize>, Error> {
    let mut cursor = checked_cursor(text, byte)?;
    if byte == 0 {
        return Ok(None);
    }
    let floor = byte.saturating_sub(max_bytes);
    let mut end = byte;
    loop {
        let chunk = before(text, end, floor)?;
        let start = end - chunk.len();
        match cursor.prev_boundary(chunk, start) {
            Ok(answer) => return Ok(answer),
            Err(GraphemeIncomplete::PrevChunk) => end = start,
            Err(GraphemeIncomplete::PreContext(offset)) => {
                provide(text, &mut cursor, offset, floor)?;
            }
            Err(_) => return Err(Error::InvalidOffset),
        }
    }
}

/// Strictly later boundary, or `None` at the end of the snapshot.
pub fn next(text: &TextSnapshot, byte: usize, max_bytes: usize) -> Result<Option<usize>, Error> {
    let mut cursor = checked_cursor(text, byte)?;
    if byte == text.len_bytes() {
        return Ok(None);
    }
    let mut left = byte;
    let mut start = byte;
    loop {
        let chunk = after(text, start, left.saturating_add(max_bytes))?;
        match cursor.next_boundary(chunk, start) {
            Ok(answer) => return Ok(answer),
            Err(GraphemeIncomplete::NextChunk) => start += chunk.len(),
            Err(GraphemeIncomplete::PreContext(offset)) => {
                // Keep the scalar following the pending boundary. Earlier
                // context consumes space otherwise available for lookahead.
                let at = cursor.cur_cursor();
                let end = at + first_len(&chunk[at - start..])?;
                let floor = end.saturating_sub(max_bytes);
                // Charge only the requested scalars before the origin.
                // A whole block of unrelated prefix could otherwise take
                // all remaining space from a short forward step.
                if offset <= byte {
                    let prefix = before(text, offset, floor)?;
                    let (i, _) = prefix.char_indices().next_back().ok_or(Error::Incomplete)?;
                    let scalar = &prefix[i..];
                    let from = offset - scalar.len();
                    cursor.provide_context(scalar, from);
                    left = left.min(from);
                } else {
                    provide(text, &mut cursor, offset, byte)?;
                }
            }
            Err(_) => return Err(Error::InvalidOffset),
        }
    }
}

/// Both ends of the snapshot are boundaries, even with a zero limit.
pub fn is_boundary(text: &TextSnapshot, byte: usize, max_bytes: usize) -> Result<bool, Error> {
    let mut cursor = checked_cursor(text, byte)?;
    if byte == 0 || byte == text.len_bytes() {
        return Ok(true);
    }
    let chunk = after(text, byte, byte.saturating_add(max_bytes))?;
    let end = byte + first_len(chunk)?;
    loop {
        match cursor.is_boundary(chunk, byte) {
            Ok(answer) => return Ok(answer),
            Err(GraphemeIncomplete::PreContext(offset)) => {
                provide(text, &mut cursor, offset, end.saturating_sub(max_bytes))?;
            }
            Err(_) => return Err(Error::InvalidOffset),
        }
    }
}

fn checked_cursor(text: &TextSnapshot, byte: usize) -> Result<GraphemeCursor, Error> {
    let _ = text.chunks(byte..byte).map_err(|_| Error::InvalidOffset)?;
    Ok(GraphemeCursor::new(byte, text.len_bytes(), true))
}

fn first_len(chunk: &str) -> Result<usize, Error> {
    chunk
        .chars()
        .next()
        .map(char::len_utf8)
        .ok_or(Error::Incomplete)
}

fn provide(
    text: &TextSnapshot,
    cursor: &mut GraphemeCursor,
    offset: usize,
    floor: usize,
) -> Result<(), Error> {
    let chunk = before(text, offset, floor)?;
    let start = offset - chunk.len();
    cursor.provide_context(chunk, start);
    Ok(())
}

// Bound each lookup independently of the caller's limit. Only the far
// endpoint can be inside a scalar. Round inward by at most three bytes,
// and require a nonempty chunk so each request makes progress.
const BLOCK: usize = 256;

fn before(text: &TextSnapshot, end: usize, floor: usize) -> Result<&str, Error> {
    let start = floor.max(end.saturating_sub(BLOCK));
    (start..end)
        .take(4)
        .find_map(|start| text.chunks(start..end).ok())
        .and_then(|chunks| chunks.filter(|s| !s.is_empty()).last())
        .ok_or(Error::Incomplete)
}

fn after(text: &TextSnapshot, start: usize, ceiling: usize) -> Result<&str, Error> {
    let end = ceiling
        .min(text.len_bytes())
        .min(start.saturating_add(BLOCK));
    (start..end)
        .rev()
        .take(4)
        .find_map(|last| text.chunks(start..last + 1).ok())
        .and_then(|mut chunks| chunks.find(|s| !s.is_empty()))
        .ok_or(Error::Incomplete)
}

#[test]
fn label_graphemes_keep_accents_joined_emoji_and_flags_whole() {
    let found: Vec<_> = indices("e\u{301}👩\u{200D}🚀🇩🇰x").collect();
    assert_eq!(
        found,
        [(0, "e\u{301}"), (3, "👩\u{200D}🚀"), (14, "🇩🇰"), (22, "x")]
    );
    assert_eq!(indices("").next(), None);
}
