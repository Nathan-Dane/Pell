//! Replay a self-contained draft into independent text, without a file binding.
//!
//! The PD03 frame contains a four-byte tag, draft identity
//! (16 bytes), kind (u8), payload length (u32), sequence (u64), previous CRC
//! (u32), payload and CRC-32 (u32) over all preceding bytes of this frame.
//! Integers are little-endian. Every frame repeats the identity because equal
//! checkpoints have equal checksums, so the CRC chain cannot tell drafts apart.
//! The first frame (kind 0, previous CRC zero) is a checkpoint. It holds
//! a u16 label byte count, a UTF-8 display label and the
//! complete UTF-8 bytes including any BOM at its own sequence. Later frames
//! count on from there. Each edit (kind 1) replaces a half-open
//! byte range in its predecessor with the remaining payload after two u32
//! offsets. Checksums detect accidental damage, not malicious substitution.

use pell_document::{EDITABLE_LIMIT, is_raw_control};

pub mod store;
#[cfg(test)]
mod tests;

/// Maximum UTF-8 byte length of a display label.
pub const LABEL_BYTES: usize = 1024;
const SUFFIX_BYTES: usize = 256 * 1024;
const LABEL_FIELD: usize = 2 + LABEL_BYTES;
const CHECKPOINT: u8 = 0;
const EDIT: u8 = 1;
/// Bytes a frame adds to its payload.
const FRAME_BYTES: usize = 41;

/// Names one draft for its whole lifetime. The creator must supply a fresh
/// unpredictable value for each draft, including one restored from another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DraftId(pub [u8; 16]);

/// Coverage describes only the supplied bytes. It proves neither durability
/// nor that the draft includes the latest live edit.
pub struct Prefix {
    /// Untrusted display hint, never a path.
    pub label: String,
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

/// Verify at most `max_records` frames of `draft`, including the checkpoint at
/// `start`. Take both from outside `input`, or an exchanged journal would vouch
/// for itself. A draft must never reuse a sequence: that alone separates its
/// journals when their checkpoints hold equal text. Each frame costs at most
/// one editable note's worth of text validation and movement. A missing or
/// rejected checkpoint yields no text. A rejected suffix leaves the last
/// complete prefix intact. Never infer permission to trim the input.
pub fn recover(
    mut input: &[u8],
    draft: DraftId,
    start: u64,
    max_records: usize,
) -> Result<Prefix, Stop> {
    let mut prefix = Prefix {
        label: String::new(),
        text: String::new(),
        sequence: start,
        verified_bytes: 0,
        stopped: None,
    };
    let mut sequence = start;
    let mut previous = None;
    for _ in 0..max_records {
        match replay(input, draft, sequence, previous, &mut prefix.text) {
            Ok((length, checksum, label)) => {
                if previous.is_none() {
                    prefix.label = label.to_owned();
                    // A small checkpoint never buys extra space for edits.
                    if input.len() - length > SUFFIX_BYTES {
                        input = &input[..length + SUFFIX_BYTES];
                        prefix.stopped = Some(Stop::TooLarge);
                    }
                }
                prefix.sequence = sequence;
                prefix.verified_bytes += length;
                previous = Some(checksum);
                input = &input[length..];
                if input.is_empty() {
                    return Ok(prefix);
                }
                let Some(next) = sequence.checked_add(1) else {
                    return prefix.stop(Stop::Disconnected);
                };
                sequence = next;
            }
            Err(reason) => return prefix.stop(reason),
        }
    }
    prefix.stop(Stop::Budget)
}

impl Prefix {
    fn stop(mut self, reason: Stop) -> Result<Self, Stop> {
        if self.verified_bytes == 0 {
            return Err(reason);
        }
        self.stopped.get_or_insert(reason);
        Ok(self)
    }
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], Stop> {
    let (field, rest) = input.split_first_chunk().ok_or(Stop::Torn)?;
    *input = rest;
    Ok(*field)
}

/// Apply one frame to `text`, or leave it unchanged. Without a previous CRC
/// only a checkpoint is acceptable.
fn replay<'a>(
    input: &'a [u8],
    draft: DraftId,
    expected: u64,
    previous: Option<u32>,
    text: &mut String,
) -> Result<(usize, u32, &'a str), Stop> {
    let mut rest = input;
    if take::<4>(&mut rest)? != *b"PD03" {
        return Err(Stop::Unsupported);
    }
    let identity = DraftId(take(&mut rest)?);
    let [kind] = take(&mut rest)?;
    let length = u32::from_le_bytes(take(&mut rest)?) as usize;
    let sequence = u64::from_le_bytes(take(&mut rest)?);
    let predecessor = u32::from_le_bytes(take(&mut rest)?);
    let overhead = if kind == CHECKPOINT { LABEL_FIELD } else { 8 };
    if length > EDITABLE_LIMIT + overhead {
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
    if sequence != expected || predecessor != previous.unwrap_or(0) {
        return Err(Stop::Disconnected);
    }

    let mut label = "";
    let range = match (kind, previous) {
        (CHECKPOINT, None) => {
            // The whole frame passed CRC. A missing field is malformed, never torn.
            let count =
                u16::from_le_bytes(take(&mut payload).map_err(|_| Stop::InvalidText)?) as usize;
            if count > LABEL_BYTES {
                return Err(Stop::TooLarge);
            }
            let (bytes, body) = payload.split_at_checked(count).ok_or(Stop::InvalidText)?;
            label = str::from_utf8(bytes).map_err(|_| Stop::InvalidText)?;
            payload = body;
            0..0
        }
        (EDIT, Some(_)) if payload.len() < 8 => return Err(Stop::InvalidRange),
        (EDIT, Some(_)) => {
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
    Ok((consumed, checksum, label))
}

/// Build the frame that `replay` reads. The field holds a bounded checkpoint label or edit offsets.
fn encode(
    draft: DraftId,
    sequence: u64,
    previous: Option<u32>,
    field: &[u8],
    text: &str,
) -> Vec<u8> {
    let length = field.len() + text.len() + if previous.is_none() { 2 } else { 0 };
    let mut frame = Vec::with_capacity(FRAME_BYTES + length);
    frame.extend(b"PD03");
    frame.extend(draft.0);
    frame.push(if previous.is_some() { EDIT } else { CHECKPOINT });
    frame.extend((length as u32).to_le_bytes());
    frame.extend(sequence.to_le_bytes());
    frame.extend(previous.unwrap_or(0).to_le_bytes());
    if previous.is_none() {
        frame.extend((field.len() as u16).to_le_bytes());
    }
    frame.extend(field);
    frame.extend(text.as_bytes());
    let checksum = crc32(&frame);
    frame.extend(checksum.to_le_bytes());
    frame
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
