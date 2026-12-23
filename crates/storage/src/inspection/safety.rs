use super::is_raw_control;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnsafeKind {
    InvalidUtf8,
    Nul,
    Control,
    Utf16,
    Utf32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unsafe {
    pub at: u64,
    pub kind: UnsafeKind,
}

/// Feed consecutive bytes from offset zero. Stop at the first error.
/// Only a verified end can turn an incomplete scalar into an error.
#[derive(Default)]
pub struct TextCheck {
    offset: u64,
    pending: [u8; 4],
    used: usize,
    failure: Option<Unsafe>,
}

impl TextCheck {
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Unsafe> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        let result = self.advance(bytes);
        self.failure = result.err();
        result
    }

    fn advance(&mut self, mut bytes: &[u8]) -> Result<(), Unsafe> {
        // Resolve an initial mark or a split scalar one byte at a time.
        while !bytes.is_empty() && (self.used != 0 || self.offset == 0) {
            self.pending[self.used] = bytes[0];
            self.used += 1;
            bytes = &bytes[1..];
            let head = &self.pending[..self.used];
            if self.offset == 0 && partial_mark(head) {
                continue;
            }
            if self.check_pending()? {
                break;
            }
        }
        let valid = check(bytes, self.offset)?.len();
        self.offset += valid as u64;
        if valid < bytes.len() {
            self.used = bytes.len() - valid;
            self.pending[..self.used].copy_from_slice(&bytes[valid..]);
        }
        Ok(())
    }

    fn check_pending(&mut self) -> Result<bool, Unsafe> {
        let head = &self.pending[..self.used];
        if self.offset == 0 {
            let kind = match head {
                [0xff, 0xfe, 0, 0] | [0, 0, 0xfe, 0xff] => Some(UnsafeKind::Utf32),
                [0xff, 0xfe, ..] | [0xfe, 0xff, ..] => Some(UnsafeKind::Utf16),
                _ => None,
            };
            if let Some(kind) = kind {
                return Err(Unsafe { at: 0, kind });
            }
        }
        if check(head, self.offset)?.len() != self.used {
            return Ok(false);
        }
        self.offset += self.used as u64;
        self.used = 0;
        Ok(true)
    }

    pub fn finish(mut self) -> Result<(), Unsafe> {
        if let Some(error) = self.failure {
            Err(error)
        } else if self.check_pending()? {
            Ok(())
        } else {
            Err(Unsafe {
                at: self.offset,
                kind: UnsafeKind::InvalidUtf8,
            })
        }
    }
}

fn partial_mark(head: &[u8]) -> bool {
    matches!(
        head,
        [0xff] | [0xfe] | [0xff, 0xfe] | [0xff, 0xfe, 0] | [0] | [0, 0] | [0, 0, 0xfe]
    )
}

pub(super) fn safe_text(bytes: &[u8]) -> Option<&str> {
    let text = check(bytes, 0).ok()?;
    (text.len() == bytes.len()).then_some(text)
}

// Check controls in the valid prefix before reporting a later encoding error.
fn check(bytes: &[u8], offset: u64) -> Result<&str, Unsafe> {
    let (text, malformed) = match std::str::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(error) => (
            std::str::from_utf8(&bytes[..error.valid_up_to()]).expect("valid prefix"),
            error.error_len().is_some(),
        ),
    };
    if let Some(index) = text.find(is_raw_control) {
        return Err(Unsafe {
            at: offset + index as u64,
            kind: if bytes[index] == 0 {
                UnsafeKind::Nul
            } else {
                UnsafeKind::Control
            },
        });
    }
    if malformed {
        return Err(Unsafe {
            at: offset + text.len() as u64,
            kind: UnsafeKind::InvalidUtf8,
        });
    }
    Ok(text)
}
