//! Bounded, read-only inspection without decoding or editing a whole document.

mod reader;
mod safety;
pub use pell_document::EDITABLE_LIMIT;
pub(crate) use pell_document::is_raw_control;
pub use reader::{Failure, Opening, Reader, WINDOW, Window};
pub use safety::{TextCheck, Unsafe, UnsafeKind};

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

const LOOKAHEAD: usize = 3;
const MIN_READ_LIMIT: usize = LOOKAHEAD + 1;
const MAX_READ_LIMIT: usize = 65_536;

/// Read from an already authorized, dedicated regular file. The caller must
/// schedule this blocking operation off the input thread and discard stale pages.
/// Seeking changes the shared cursor, including that of any cloned handles.
///
/// Request 4 through 65536 bytes (4096 for a small first page). Up to three
/// extra bytes are read to resolve UTF-8 boundaries and detect continuation.
/// A request starting inside a scalar exposes its trailing bytes as raw.
/// A seekable offset at or beyond EOF yields an empty final page. A seek
/// that lands at a different offset fails before any bytes are read.
///
/// Each page reflects the reads made on this handle. Concurrent writes or
/// truncation can mix versions even within a page. Continuation guarantees
/// lossless traversal only while the underlying content remains unchanged.
pub fn read_page(file: &mut File, offset: u64, limit: usize) -> io::Result<Page> {
    if limit > MAX_READ_LIMIT {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("inspection requires a regular file"));
    }
    read_from(file, offset, limit)
}

/// A contiguous slice of the file, possibly shortened to avoid splitting a scalar.
#[derive(Debug)]
pub struct Page {
    offset: u64,
    bytes: Vec<u8>,
    more: bool,
    // Only Reader supplies the length from the checked handle.
    stamped_len: Option<u64>,
}

/// Original content. Present raw bytes distinctly from literal text.
#[derive(Debug, PartialEq, Eq)]
pub enum Span<'a> {
    Text(&'a str),
    Raw(&'a [u8]),
}

impl Page {
    /// Return the immutable origin prefix and a detached editable body.
    /// Only a complete first page from [Reader] without raw spans qualifies.
    /// Keep the prefix (one UTF-8 BOM or nothing) outside edit coordinates.
    /// This uses the inspected bytes without checking the file again.
    pub fn editable_copy(&self) -> Option<(&'static [u8], String)> {
        if self.offset != 0
            || self.more
            || self.bytes.len() > EDITABLE_LIMIT
            || self.stamped_len? != self.bytes.len() as u64
        {
            return None;
        }
        let text = self.safe_text()?;
        match text.strip_prefix('\u{feff}') {
            Some(body) => Some(("\u{feff}".as_bytes(), body.to_owned())),
            None => Some((&[], text.to_owned())),
        }
    }

    fn safe_text(&self) -> Option<&str> {
        safety::safe_text(&self.bytes)
    }

    /// Absolute start of the next page, or None at observed EOF.
    pub fn next_offset(&self) -> Option<u64> {
        self.more.then_some(self.offset + self.bytes.len() as u64)
    }

    /// Absolute byte offsets and nonempty spans in file order. Invalid UTF-8
    /// and Unicode controls except tab, CR and LF are raw. BOMs remain in text.
    pub fn spans(&self) -> impl Iterator<Item = (u64, Span<'_>)> {
        let mut offset = self.offset;
        self.bytes
            .utf8_chunks()
            .flat_map(|chunk| {
                let mut text = chunk.valid();
                let valid = std::iter::from_fn(move || {
                    let first = text.chars().next()?;
                    if is_raw_control(first) {
                        let (control, rest) = text.split_at(first.len_utf8());
                        text = rest;
                        Some(Span::Raw(control.as_bytes()))
                    } else {
                        let end = text.find(is_raw_control).unwrap_or(text.len());
                        let (prefix, rest) = text.split_at(end);
                        text = rest;
                        Some(Span::Text(prefix))
                    }
                });
                let raw = chunk.invalid();
                valid.chain((!raw.is_empty()).then_some(Span::Raw(raw)))
            })
            .map(move |span| {
                let start = offset;
                offset += match span {
                    Span::Text(text) => text.len(),
                    Span::Raw(bytes) => bytes.len(),
                } as u64;
                (start, span)
            })
    }
}

fn read_from(source: &mut (impl Read + Seek), offset: u64, limit: usize) -> io::Result<Page> {
    if !(MIN_READ_LIMIT..=EDITABLE_LIMIT).contains(&limit) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let read_len = limit + LOOKAHEAD;
    if offset.checked_add(read_len as u64).is_none() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if source.seek(SeekFrom::Start(offset))? != offset {
        return Err(io::Error::other("seek returned an unexpected file offset"));
    }
    let mut bytes = vec![0; read_len];
    let filled = read_until_eof(source, &mut bytes)?;
    bytes.truncate(filled);
    let more = filled > limit;
    if more {
        let end = boundary(&bytes, limit);
        bytes.truncate(end);
    }
    Ok(Page {
        offset,
        bytes,
        more,
        stamped_len: None,
    })
}

fn read_until_eof(source: &mut impl Read, bytes: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < bytes.len() {
        match source.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

// Lookahead distinguishes a crossing scalar from malformed input.
fn boundary(bytes: &[u8], limit: usize) -> usize {
    for start in limit - LOOKAHEAD..limit {
        if let Some(chunk) = bytes[start..].utf8_chunks().next()
            && let Some(first) = chunk.valid().chars().next()
            && start + first.len_utf8() > limit
        {
            return start;
        }
    }
    limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn premature_eof_cannot_become_a_shorter_editable_copy() -> io::Result<()> {
        let mut page = read_from(&mut Cursor::new(b"abc"), 0, 4096)?;
        page.stamped_len = Some(4);
        assert_eq!(page.next_offset(), None);
        assert!(page.editable_copy().is_none());
        Ok(())
    }

    #[test]
    fn rejects_invalid_requests_before_seeking() {
        let mut source = Cursor::new(b"");
        for (offset, limit) in [
            (1, 3),
            (1, EDITABLE_LIMIT + 1),
            (1, usize::MAX),
            (u64::MAX - 4, 4),
        ] {
            assert_eq!(
                read_from(&mut source, offset, limit)
                    .expect_err("invalid request")
                    .kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(source.position(), 0);
    }

    struct Stream {
        position: u64,
        fail_at: u64,
        interrupt_at: Option<u64>,
    }

    impl Seek for Stream {
        fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
            let SeekFrom::Start(offset) = from else {
                panic!("expected absolute seek")
            };
            self.position = offset.min(self.fail_at);
            Ok(self.position)
        }
    }

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.interrupt_at == Some(self.position) {
                self.interrupt_at = None;
                return Err(io::ErrorKind::Interrupted.into());
            }
            if self.position >= self.fail_at {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let n = buf
                .len()
                .min(7)
                .min((self.fail_at - self.position) as usize);
            for (i, byte) in buf[..n].iter_mut().enumerate() {
                *byte = (self.position + i as u64) as u8;
            }
            self.position += n as u64;
            Ok(n)
        }
    }

    #[test]
    fn rejects_a_clamped_seek_before_reading() {
        let mut source = Stream {
            position: 0,
            fail_at: 5,
            interrupt_at: Some(5),
        };
        assert!(read_from(&mut source, 6, 4).is_err());
        assert_eq!(source.interrupt_at, Some(5));
    }

    #[test]
    fn short_reads_stop_within_budget_or_propagate_failure() -> io::Result<()> {
        let offset = 1_u64 << 40;
        for (limit, interrupt_after) in [(4096, 0), (65536, 7)] {
            let mut source = Stream {
                position: 0,
                fail_at: offset + limit as u64 + 3,
                interrupt_at: Some(offset + interrupt_after),
            };
            let page = read_from(&mut source, offset, limit)?;
            assert_eq!(source.interrupt_at, None);
            assert_eq!(source.position, source.fail_at);
            assert_eq!(page.next_offset(), Some(offset + limit as u64));
            assert!(
                page.bytes
                    .iter()
                    .copied()
                    .eq((0..=u8::MAX).cycle().take(limit))
            );

            source.fail_at = offset + 13;
            source.interrupt_at = Some(offset + 7);
            let error = read_from(&mut source, offset, limit).expect_err("read failure");
            assert_eq!(source.interrupt_at, None);
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
        Ok(())
    }

    #[test]
    fn malformed_sequences_across_pages_reassemble_losslessly() -> io::Result<()> {
        let input = b"abc\xf0\x9f!x\xe2\x82";
        let mut source = Cursor::new(input);
        let mut recovered = Vec::new();
        let mut next = Some(0);
        for offset in [0, 4, 8] {
            assert_eq!(next, Some(offset));
            let page = read_from(&mut source, offset, 4)?;
            for (at, span) in page.spans() {
                assert_eq!(at, recovered.len() as u64);
                recovered.extend_from_slice(match span {
                    Span::Text(text) => text.as_bytes(),
                    Span::Raw(bytes) => bytes,
                });
            }
            next = page.next_offset();
        }
        assert_eq!(next, None);
        assert_eq!(recovered, input);
        Ok(())
    }

    #[test]
    fn every_split_of_a_four_byte_scalar_resumes_at_its_lead() -> io::Result<()> {
        let mut source = Cursor::new("abcd🦀");
        for limit in 4..8 {
            let page = read_from(&mut source, 0, limit)?;
            assert_eq!(page.spans().collect::<Vec<_>>(), [(0, Span::Text("abcd"))]);
            assert_eq!(page.next_offset(), Some(4));
            let last = read_from(&mut source, 4, limit)?;
            assert_eq!(last.spans().collect::<Vec<_>>(), [(4, Span::Text("🦀"))]);
            assert_eq!(last.next_offset(), None);
        }
        Ok(())
    }
}
