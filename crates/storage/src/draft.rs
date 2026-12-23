//! Replay a self-contained draft into independent text, without a file binding.
//!
//! The provisional PD02 frame contains a four-byte tag, draft identity
//! (16 bytes), kind (u8), payload length (u32), sequence (u64), previous CRC
//! (u32), payload and CRC-32 (u32) over all preceding bytes of this frame.
//! Integers are little-endian. Every frame repeats the identity because equal
//! checkpoints have equal checksums, so the CRC chain cannot tell drafts apart.
//! The first frame (kind 0, sequence 1, previous CRC zero) holds complete
//! UTF-8 bytes including any BOM. Each edit (kind 1) replaces a half-open
//! byte range in its predecessor with the remaining payload after two u32
//! offsets. Checksums detect accidental damage, not malicious substitution.

use pell_document::{EDITABLE_LIMIT, is_raw_control};

#[cfg(test)]
mod tests;

/// Names one draft for its whole lifetime. The creator must supply a fresh
/// unpredictable value for each draft, including one restored from another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DraftId(pub [u8; 16]);

/// Coverage describes only the supplied bytes. It proves neither durability
/// nor that the draft includes the latest live edit.
pub struct Prefix {
    pub text: String,
    pub sequence: u64,
    pub verified_bytes: usize,
    /// None only at an exact frame boundary at the end of the input.
    pub stopped: Option<Stop>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Torn,
    Unsupported,
    Checksum,
    /// An intact frame that belongs to a different draft.
    OtherDraft,
    Disconnected,
    InvalidRange,
    InvalidText,
    TooLarge,
    Budget,
}

/// Verify at most `max_records` frames of `draft`, including the checkpoint.
/// Take the identity from outside `input`, or a wholly exchanged draft would
/// vouch for itself. Each frame costs at most one editable note's worth of
/// text validation and movement. A missing or rejected checkpoint yields no
/// text. A rejected suffix leaves the last complete prefix intact. Never infer
/// permission to trim the input.
pub fn recover(mut input: &[u8], draft: DraftId, max_records: usize) -> Result<Prefix, Stop> {
    let mut prefix = Prefix {
        text: String::new(),
        sequence: 0,
        verified_bytes: 0,
        stopped: None,
    };
    let mut previous = 0;
    for _ in 0..max_records {
        match replay(
            input,
            draft,
            prefix.sequence + 1,
            previous,
            &mut prefix.text,
        ) {
            Ok((length, checksum)) => {
                prefix.sequence += 1;
                prefix.verified_bytes += length;
                previous = checksum;
                input = &input[length..];
                if input.is_empty() {
                    return Ok(prefix);
                }
            }
            Err(reason) => return prefix.stop(reason),
        }
    }
    prefix.stop(Stop::Budget)
}

impl Prefix {
    fn stop(mut self, reason: Stop) -> Result<Self, Stop> {
        if self.sequence == 0 {
            return Err(reason);
        }
        self.stopped = Some(reason);
        Ok(self)
    }
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], Stop> {
    let (field, rest) = input.split_first_chunk().ok_or(Stop::Torn)?;
    *input = rest;
    Ok(*field)
}

fn replay(
    input: &[u8],
    draft: DraftId,
    expected: u64,
    previous: u32,
    text: &mut String,
) -> Result<(usize, u32), Stop> {
    let mut rest = input;
    if take::<4>(&mut rest)? != *b"PD02" {
        return Err(Stop::Unsupported);
    }
    let identity = DraftId(take(&mut rest)?);
    let [kind] = take(&mut rest)?;
    let length = u32::from_le_bytes(take(&mut rest)?) as usize;
    let sequence = u64::from_le_bytes(take(&mut rest)?);
    let predecessor = u32::from_le_bytes(take(&mut rest)?);
    if length > EDITABLE_LIMIT + 8 {
        return Err(Stop::TooLarge);
    }
    let (mut payload, mut trailer) = rest.split_at_checked(length).ok_or(Stop::Torn)?;
    let checksum = u32::from_le_bytes(take(&mut trailer)?);
    let consumed = input.len() - trailer.len();
    if crc32(&input[..consumed - 4]) != checksum {
        return Err(Stop::Checksum);
    }
    if identity != draft {
        return Err(Stop::OtherDraft);
    }
    if sequence != expected || predecessor != previous {
        return Err(Stop::Disconnected);
    }

    let range = match (kind, sequence) {
        (0, 1) => 0..0,
        (1, 2..) if payload.len() < 8 => return Err(Stop::InvalidRange),
        (1, 2..) => {
            let start = u32::from_le_bytes(take(&mut payload)?) as usize;
            let end = u32::from_le_bytes(take(&mut payload)?) as usize;
            start..end
        }
        _ => return Err(Stop::Unsupported),
    };
    let added = str::from_utf8(payload).map_err(|_| Stop::InvalidText)?;
    if added.chars().any(is_raw_control) {
        return Err(Stop::InvalidText);
    }
    let removed = text.get(range.clone()).ok_or(Stop::InvalidRange)?;
    if text.len() - removed.len() + added.len() > EDITABLE_LIMIT {
        return Err(Stop::TooLarge);
    }
    text.replace_range(range, added);
    Ok((consumed, checksum))
}

// Reflected IEEE CRC-32.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    !crc
}
