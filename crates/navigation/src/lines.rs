//! Logical line edges in UTF-8 bytes. Only CR, LF and CRLF end a line.

use pell_document::{Rejection, TextSnapshot};

/// First byte of the line containing the caret.
pub fn start(text: &TextSnapshot, byte: usize) -> Result<usize, Rejection> {
    let mut at = byte;
    for chunk in text.reverse_chunks(0..byte)? {
        // A caret between CR and LF still belongs to the preceding line.
        let content = if at == byte
            && let Some(prefix) = chunk.strip_suffix('\r')
            && text
                .chunks(byte..text.len_bytes())?
                .find(|s| !s.is_empty())
                .is_some_and(|s| s.starts_with('\n'))
        {
            prefix
        } else {
            chunk
        };
        at -= chunk.len();
        if let Some(i) = content.rfind(['\r', '\n']) {
            return Ok(at + i + 1);
        }
    }
    Ok(0)
}

/// Byte immediately before the line ending, or EOF for the last line.
pub fn end(text: &TextSnapshot, byte: usize) -> Result<usize, Rejection> {
    let mut at = byte;
    for chunk in text.chunks(at..text.len_bytes())? {
        if at == byte
            && chunk.starts_with('\n')
            && text
                .reverse_chunks(0..byte)?
                .find(|s| !s.is_empty())
                .is_some_and(|s| s.ends_with('\r'))
        {
            return Ok(byte - 1);
        }
        if let Some(i) = chunk.find(['\r', '\n']) {
            return Ok(at + i);
        }
        at += chunk.len();
    }
    Ok(at)
}
