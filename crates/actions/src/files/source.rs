use super::{ReadError, pages::classify};
use crate::SavedText;
use pell_storage::inspection;
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

#[cfg(feature = "test-support")]
mod script;
#[cfg(feature = "test-support")]
pub use script::Script;

#[derive(Clone, Debug)]
pub struct Window {
    pub offset: u64,
    pub bytes: Arc<[u8]>,
    pub more: bool,
}

impl Window {
    fn from_read(window: inspection::Window) -> Self {
        Self {
            offset: window.offset,
            bytes: window.bytes,
            more: window.more,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Opening {
    pub window: Window,
    pub len: u64,
}

/// Identifies a held reader, including across page changes. Grants no write access.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct FileGeneration(u64);

#[derive(Clone)]
pub struct HeldWindows {
    pub(super) reader: inspection::Reader,
    generation: FileGeneration,
}

impl HeldWindows {
    pub(super) fn new(reader: inspection::Reader) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("file generations exhausted");
        Self {
            reader,
            generation: FileGeneration(id),
        }
    }

    pub fn generation(&self) -> FileGeneration {
        self.generation
    }

    pub fn opening(&self) -> Result<Opening, ReadError> {
        let opening = self.reader.opening().map_err(classify)?;
        Ok(Opening {
            window: Window::from_read(opening.window),
            len: opening.len,
        })
    }

    pub fn window(&self, offset: u64) -> Result<Window, ReadError> {
        self.reader
            .window(offset)
            .map(Window::from_read)
            .map_err(classify)
    }
}

#[derive(Clone)]
pub enum ByteSource {
    Session {
        text: SavedText,
        prefix: &'static [u8],
    },
    Windows(HeldWindows),
}

impl ByteSource {
    pub fn window(&self, offset: u64) -> Result<Window, ReadError> {
        let (text, prefix) = match self {
            Self::Windows(held) => return held.window(offset),
            Self::Session { text, prefix } => (text.content(), *prefix),
        };
        let len = prefix
            .len()
            .checked_add(text.len_bytes())
            .ok_or(ReadError::Failed)?;
        let start = offset.min(len as u64) as usize;
        let end = start.saturating_add(inspection::WINDOW).min(len);
        let mut bytes = Vec::with_capacity(end - start);
        bytes.extend_from_slice(&prefix[start.min(prefix.len())..end.min(prefix.len())]);

        // Document chunks require scalar boundaries. Widen by at most three
        // bytes on either side, then copy only the requested byte range.
        let from = start.saturating_sub(prefix.len());
        let to = end.saturating_sub(prefix.len());
        if from < to {
            let left = (from.saturating_sub(3)..=from)
                .rev()
                .find(|&at| text.byte_to_utf16(at).is_ok())
                .ok_or(ReadError::Failed)?;
            let right = (to..=to.saturating_add(3).min(text.len_bytes()))
                .find(|&at| text.byte_to_utf16(at).is_ok())
                .ok_or(ReadError::Failed)?;
            let chunks = text.chunks(left..right).map_err(|_| ReadError::Failed)?;
            let mut at = left;
            for chunk in chunks {
                bytes.extend_from_slice(
                    &chunk.as_bytes()[from.saturating_sub(at)..(to - at).min(chunk.len())],
                );
                at += chunk.len();
            }
        }
        Ok(Window {
            offset,
            bytes: bytes.into(),
            more: end < len,
        })
    }

    /// Convert a file range to editable body coordinates. Reject the mark,
    /// out-of-bounds ranges and endpoints inside a scalar.
    pub fn session_range(&self, file: Range<u64>) -> Option<Range<usize>> {
        let Self::Session { text, prefix } = self else {
            return None;
        };
        let body = |offset: u64| {
            let at = usize::try_from(offset).ok()?.checked_sub(prefix.len())?;
            text.content().byte_to_utf16(at).ok()?;
            Some(at)
        };
        (file.start <= file.end).then_some(body(file.start)?..body(file.end)?)
    }
}

#[derive(Default)]
pub struct TextCheck(inspection::TextCheck);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unsafe {
    pub at: u64,
    pub kind: UnsafeKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnsafeKind {
    InvalidUtf8,
    Nul,
    Control,
    Utf16,
    Utf32,
}

fn reason(error: inspection::Unsafe) -> Unsafe {
    Unsafe {
        at: error.at,
        kind: match error.kind {
            inspection::UnsafeKind::InvalidUtf8 => UnsafeKind::InvalidUtf8,
            inspection::UnsafeKind::Nul => UnsafeKind::Nul,
            inspection::UnsafeKind::Control => UnsafeKind::Control,
            inspection::UnsafeKind::Utf16 => UnsafeKind::Utf16,
            inspection::UnsafeKind::Utf32 => UnsafeKind::Utf32,
        },
    }
}

impl TextCheck {
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Unsafe> {
        self.0.push(bytes).map_err(reason)
    }

    pub fn finish(self) -> Result<(), Unsafe> {
        self.0.finish().map_err(reason)
    }
}
