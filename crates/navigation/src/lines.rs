//! Logical line edges in UTF-8 bytes. Only CR, LF and CRLF end a line.

use pell_document::{Rejection, TextSnapshot};

/// First byte of the line containing the caret.
pub fn start(text: &TextSnapshot, byte: usize) -> Result<usize, Rejection> {
    let mut at = caret(text, byte)?;
    while at > 0 {
        let chunk = previous_chunk(text, at)?;
        at -= chunk.len();
        if let Some(i) = chunk.rfind(['\r', '\n']) {
            return Ok(at + i + 1);
        }
    }
    Ok(0)
}

/// Byte immediately before the line ending, or EOF for the last line.
pub fn end(text: &TextSnapshot, byte: usize) -> Result<usize, Rejection> {
    let mut at = caret(text, byte)?;
    for chunk in text.chunks(at..text.len_bytes())? {
        if let Some(i) = chunk.find(['\r', '\n']) {
            return Ok(at + i);
        }
        at += chunk.len();
    }
    Ok(at)
}

// A native caret between CR and LF still belongs to the preceding line.
fn caret(text: &TextSnapshot, byte: usize) -> Result<usize, Rejection> {
    let mut suffix = text.chunks(byte..text.len_bytes())?;
    if byte > 0
        && suffix
            .find(|s| !s.is_empty())
            .is_some_and(|s| s.starts_with('\n'))
        && previous_chunk(text, byte)?.ends_with('\r')
    {
        return Ok(byte - 1);
    }
    Ok(byte)
}

// Chunks iterate forwards. Seek within a bounded window so a backwards
// step never walks the full prefix. Only the left endpoint needs rounding.
fn previous_chunk(text: &TextSnapshot, end: usize) -> Result<&str, Rejection> {
    const WINDOW: usize = 1024;
    (end.saturating_sub(WINDOW)..end)
        .take(4)
        .find_map(|start| text.chunks(start..end).ok())
        .and_then(|chunks| chunks.filter(|s| !s.is_empty()).last())
        .ok_or(Rejection::InvalidRange)
}
