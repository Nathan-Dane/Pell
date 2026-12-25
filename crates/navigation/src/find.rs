//! Literal search over a snapshot's UTF-8 text, exact or case insensitive.
//!
//! Every function reads one canonical stream: the leftmost nonoverlapping
//! matches from the start of the text. In [`Case::Exact`] that is the stream
//! `str::match_indices` yields. `next` and `previous` select from that stream,
//! so they never disagree with `all`. Neither mode normalizes or treats line
//! endings as equivalent. An empty needle matches nothing. Every range is a
//! span of original text bytes on scalar boundaries.
//!
//! [`Case::Insensitive`] compares scalars by Unicode simple case folding
//! without Turkic tailoring, one scalar to one scalar. Full folding is out of
//! scope, so "ss" does not match "ß" and no match starts or ends inside an
//! expansion. Folding can change a scalar's UTF-8 width (KELVIN SIGN is three
//! bytes, "k" is one), so ranges always come from source offsets, never from
//! the needle's length. The classes follow the toolchain's Unicode version,
//! which a test pins.
//!
//! Each call does one linear pass over borrowed chunks. Work is counted in
//! units: one needle unit (a byte in Exact mode, a scalar when folding)
//! consumed while folding the needle or preparing the failure table, one text
//! unit consumed while scanning, or one fallback step in either phase. The call
//! polls `cancelled` before starting the unit that would exceed [`POLL_BYTES`]
//! units since the last poll, so a long needle with deep repeated prefixes
//! cannot delay cancellation beyond that bound. Memory grows with the needle,
//! never with the text. A cancelled call returns no partial result.
//! Scheduling, query identity and session checks belong to the caller, which
//! compares the returned revision with its current snapshot.

use pell_document::{Rejection, Revision, TextSnapshot};
use std::ops::{ControlFlow, Range};

mod fold;

/// How needle and text scalars compare.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Case {
    /// Byte-exact.
    Exact,
    /// Equal under simple case folding (see the module docs).
    Insensitive,
}

/// Most work units (see the module docs) between polls of the cancellation
/// callback. The name is historical: one unit is one byte or one scalar.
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
    case: Case,
    limit: usize,
    cancelled: impl FnMut() -> bool,
) -> Result<Matches, Error> {
    let mut ranges = Vec::new();
    let mut more = false;
    scan(text, needle, case, cancelled, |range| {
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
    case: Case,
    from: usize,
    wrap: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<Found>, Error> {
    text.chunks(from..from)?.for_each(drop);
    let mut first = None;
    let mut found = None;
    scan(text, needle, case, cancelled, |range| {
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
    case: Case,
    from: usize,
    wrap: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<Found>, Error> {
    text.chunks(from..from)?.for_each(drop);
    let mut before = None;
    let mut last = None;
    scan(text, needle, case, cancelled, |range| {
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
    case: Case,
    mut cancelled: impl FnMut() -> bool,
    found: impl FnMut(Range<usize>) -> ControlFlow<()>,
) -> Result<(), Error> {
    if needle.is_empty() {
        return Ok(());
    }
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let mut budget = Budget(POLL_BYTES);
    match case {
        Case::Exact => scan_bytes(text, needle.as_bytes(), &mut budget, &mut cancelled, found),
        Case::Insensitive => scan_folded(text, needle, &mut budget, &mut cancelled, found),
    }
}

/// Exact mode compares bytes, so a match spans exactly the needle's length.
fn scan_bytes(
    text: &TextSnapshot,
    needle: &[u8],
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
    mut found: impl FnMut(Range<usize>) -> ControlFlow<()>,
) -> Result<(), Error> {
    if needle.len() > text.len_bytes() {
        return Ok(());
    }
    let fail = failure_table(needle, budget, cancelled)?;
    let (mut state, mut at) = (0, 0);
    for chunk in text.chunks(0..text.len_bytes())? {
        for &byte in chunk.as_bytes() {
            budget.spend(cancelled)?;
            at += 1;
            if advance(needle, &fail, &mut state, byte, budget, cancelled)?
                && found(at - needle.len()..at).is_break()
            {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Insensitive mode compares folded scalars. A match's source length can
/// differ from the needle's, so a ring keeps the start offsets of the last
/// needle-length scalars.
fn scan_folded(
    text: &TextSnapshot,
    needle: &str,
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
    mut found: impl FnMut(Range<usize>) -> ControlFlow<()>,
) -> Result<(), Error> {
    // Every scalar takes at least one byte, so a needle with more scalars than
    // the text has bytes cannot match. Its byte length proves nothing.
    let mut pattern = Vec::new();
    for scalar in needle.chars() {
        if pattern.len() == text.len_bytes() {
            return Ok(());
        }
        budget.spend(cancelled)?;
        pattern.push(fold::fold(scalar));
    }
    let fail = failure_table(&pattern, budget, cancelled)?;
    let mut starts = vec![0; pattern.len()];
    let (mut state, mut slot, mut at) = (0, 0, 0);
    for chunk in text.chunks(0..text.len_bytes())? {
        for scalar in chunk.chars() {
            budget.spend(cancelled)?;
            starts[slot] = at;
            slot += 1;
            if slot == starts.len() {
                slot = 0;
            }
            at += scalar.len_utf8();
            // After a full match the oldest retained start is at `slot`.
            if advance(
                &pattern,
                &fail,
                &mut state,
                fold::fold(scalar),
                budget,
                cancelled,
            )? && found(starts[slot]..at).is_break()
            {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Feed one unit to the matcher. Returns whether it completed a match, in
/// which case the state resets so the next match cannot overlap it.
fn advance<T: Copy + Eq>(
    pattern: &[T],
    fail: &[usize],
    state: &mut usize,
    unit: T,
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<bool, Error> {
    while *state > 0 && pattern[*state] != unit {
        budget.spend(cancelled)?;
        *state = fail[*state - 1];
    }
    if pattern[*state] == unit {
        *state += 1;
    }
    if *state == pattern.len() {
        *state = 0;
        return Ok(true);
    }
    Ok(false)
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
fn failure_table<T: Copy + Eq>(
    needle: &[T],
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<usize>, Error> {
    let mut fail = Vec::with_capacity(needle.len());
    fail.push(0);
    let mut border = 0;
    for &unit in &needle[1..] {
        budget.spend(cancelled)?;
        while border > 0 && needle[border] != unit {
            budget.spend(cancelled)?;
            border = fail[border - 1];
        }
        if needle[border] == unit {
            border += 1;
        }
        fail.push(border);
    }
    Ok(fail)
}
