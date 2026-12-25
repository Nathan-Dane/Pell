//! Exact literal search over a snapshot's UTF-8 bytes.
//!
//! Every function reads one canonical stream: the nonoverlapping matches that
//! `str::match_indices` yields from the start of the text. `next` and
//! `previous` select from that stream, so they never disagree with `all`.
//! Matching is byte-exact: no case folding, normalization or line-ending
//! equivalence. An empty needle matches nothing. A valid UTF-8 needle can only
//! match on scalar boundaries of valid UTF-8, so every range is scalar-aligned.
//!
//! Each call does one linear pass over borrowed chunks. Work is counted in
//! units: one needle byte consumed while preparing the failure table, one text
//! byte consumed while scanning, or one fallback step in either phase. The call
//! polls `cancelled` before starting the unit that would exceed [`POLL_BYTES`]
//! units since the last poll, so a long needle with deep repeated prefixes
//! cannot delay cancellation beyond that bound. A cancelled call returns no
//! partial result. Scheduling, query identity and session checks belong to the
//! caller, which compares the returned revision with its current snapshot.

use pell_document::{Rejection, Revision, TextSnapshot};
use std::ops::{ControlFlow, Range};

/// Most work units (see the module docs) between polls of the cancellation
/// callback. The name is historical: one unit is usually one byte.
pub const POLL_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Cancelled,
    /// `from` is past the end or inside a scalar.
    Range(Rejection),
}

impl From<Rejection> for Error {
    fn from(rejection: Rejection) -> Self {
        Self::Range(rejection)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Found {
    pub revision: Revision,
    pub range: Range<usize>,
    /// The search crossed the end (`next`) or start (`previous`) of the text.
    pub wrapped: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Matches {
    pub revision: Revision,
    /// At most the requested limit, in text order.
    pub ranges: Vec<Range<usize>>,
    /// More matches follow the last range.
    pub more: bool,
}

/// The first `limit` matches. Scanning stops once one further match proves
/// `more`.
pub fn all(
    text: &TextSnapshot,
    needle: &str,
    limit: usize,
    cancelled: impl FnMut() -> bool,
) -> Result<Matches, Error> {
    let mut ranges = Vec::new();
    let mut more = false;
    scan(text, needle, cancelled, |range| {
        if ranges.len() == limit {
            more = true;
            ControlFlow::Break(())
        } else {
            ranges.push(range);
            ControlFlow::Continue(())
        }
    })?;
    Ok(Matches {
        revision: text.revision(),
        ranges,
        more,
    })
}

/// The first match starting at or after `from`. With `wrap`, fall back to the
/// first match of the text.
pub fn next(
    text: &TextSnapshot,
    needle: &str,
    from: usize,
    wrap: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<Found>, Error> {
    text.chunks(from..from)?.for_each(drop);
    let mut first = None;
    let mut found = None;
    scan(text, needle, cancelled, |range| {
        if range.start >= from {
            found = Some(range);
            return ControlFlow::Break(());
        }
        if wrap && first.is_none() {
            first = Some(range);
        }
        ControlFlow::Continue(())
    })?;
    Ok(select(
        text,
        found.map(|r| (r, false)).or(first.map(|r| (r, true))),
    ))
}

/// The last match ending at or before `from`. With `wrap`, fall back to the
/// last match of the text.
pub fn previous(
    text: &TextSnapshot,
    needle: &str,
    from: usize,
    wrap: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<Found>, Error> {
    text.chunks(from..from)?.for_each(drop);
    let mut before = None;
    let mut last = None;
    scan(text, needle, cancelled, |range| {
        if range.end <= from {
            before = Some(range);
            ControlFlow::Continue(())
        } else if wrap && before.is_none() {
            last = Some(range);
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })?;
    Ok(select(
        text,
        before.map(|r| (r, false)).or(last.map(|r| (r, true))),
    ))
}

fn select(text: &TextSnapshot, hit: Option<(Range<usize>, bool)>) -> Option<Found> {
    hit.map(|(range, wrapped)| Found {
        revision: text.revision(),
        range,
        wrapped,
    })
}

/// Stream each match to `found` until it breaks. Knuth-Morris-Pratt state
/// carries across chunk seams, and a match resets it so matches never overlap.
fn scan(
    text: &TextSnapshot,
    needle: &str,
    mut cancelled: impl FnMut() -> bool,
    mut found: impl FnMut(Range<usize>) -> ControlFlow<()>,
) -> Result<(), Error> {
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return Ok(());
    }
    if cancelled() {
        return Err(Error::Cancelled);
    }
    if needle.len() > text.len_bytes() {
        return Ok(());
    }
    let mut budget = Budget(POLL_BYTES);
    let fail = failure_table(needle, &mut budget, &mut cancelled)?;
    let (mut state, mut at) = (0, 0);
    for chunk in text.chunks(0..text.len_bytes())? {
        for &byte in chunk.as_bytes() {
            budget.spend(&mut cancelled)?;
            while state > 0 && needle[state] != byte {
                budget.spend(&mut cancelled)?;
                state = fail[state - 1];
            }
            if needle[state] == byte {
                state += 1;
            }
            at += 1;
            if state == needle.len() {
                state = 0;
                if found(at - needle.len()..at).is_break() {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

/// Work units left before the next poll of the cancellation callback.
struct Budget(usize);

impl Budget {
    fn spend(&mut self, cancelled: &mut impl FnMut() -> bool) -> Result<(), Error> {
        if self.0 == 0 {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            self.0 = POLL_BYTES;
        }
        self.0 -= 1;
        Ok(())
    }
}

/// For each prefix, the length of its longest proper border. Entries are
/// pushed as they are computed, so memory is touched only as far as the work
/// has progressed.
fn failure_table(
    needle: &[u8],
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<usize>, Error> {
    let mut fail = Vec::with_capacity(needle.len());
    fail.push(0);
    let mut border = 0;
    for &byte in &needle[1..] {
        budget.spend(cancelled)?;
        while border > 0 && needle[border] != byte {
            budget.spend(cancelled)?;
            border = fail[border - 1];
        }
        if needle[border] == byte {
            border += 1;
        }
        fail.push(border);
    }
    Ok(fail)
}
