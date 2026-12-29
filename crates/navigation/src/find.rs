//! Literal search over a snapshot's UTF-8 text, exact or case insensitive.
//!
//! Every function reads one canonical stream: the leftmost nonoverlapping
//! matches from the start of the text. In [`Case::Exact`] that is the stream
//! `str::match_indices` yields. Neither mode normalizes or treats line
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
//! cannot delay cancellation beyond that bound. Scratch space grows with the
//! needle, independently of text length. A cancelled call returns no partial result.
//! Scheduling, query identity and session checks belong to the caller.
//! [`all`] also reports the revision of the snapshot it searched.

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
    /// Snapshot range rejected.
    Range(Rejection),
}

impl From<Rejection> for Error {
    fn from(rejection: Rejection) -> Self {
        Self::Range(rejection)
    }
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
    mut cancelled: impl FnMut() -> bool,
) -> Result<Matches, Error> {
    let mut ranges = Vec::new();
    let mut more = false;
    let mut matcher = Needle::prepare(needle, case, text.len_bytes(), &mut cancelled)?;
    matcher.scan(text.chunks(0..text.len_bytes())?, &mut cancelled, |range| {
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

/// Reuse the failure table and scalar offset ring. Each string starts
/// a new stream, even after an early match or a cancelled scan.
pub struct Needle<'a> {
    pattern: Pattern<'a>,
    fail: Vec<usize>,
    budget: Budget,
}

enum Pattern<'a> {
    Empty,
    Bytes(&'a [u8]),
    Folded {
        units: Vec<char>,
        starts: Vec<usize>,
    },
}

impl<'a> Needle<'a> {
    pub fn new(
        needle: &'a str,
        case: Case,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Self, Error> {
        Self::prepare(needle, case, usize::MAX, &mut cancelled)
    }

    fn prepare(
        needle: &'a str,
        case: Case,
        max_units: usize,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, Error> {
        let mut matcher = Self {
            pattern: Pattern::Empty,
            fail: Vec::new(),
            budget: Budget(POLL_BYTES),
        };
        if needle.is_empty() {
            return Ok(matcher);
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        matcher.pattern = match case {
            Case::Exact => {
                if needle.len() > max_units {
                    return Ok(matcher);
                }
                matcher.fail = failure_table(needle.as_bytes(), &mut matcher.budget, cancelled)?;
                Pattern::Bytes(needle.as_bytes())
            }
            Case::Insensitive => {
                // A scalar always occupies at least one source byte.
                let mut units = Vec::new();
                for scalar in needle.chars() {
                    if units.len() == max_units {
                        return Ok(matcher);
                    }
                    matcher.budget.spend(cancelled)?;
                    units.push(fold::fold(scalar));
                }
                matcher.fail = failure_table(&units, &mut matcher.budget, cancelled)?;
                Pattern::Folded {
                    starts: vec![0; units.len()],
                    units,
                }
            }
        };
        Ok(matcher)
    }

    pub fn contains(
        &mut self,
        text: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<bool, Error> {
        let mut matched = false;
        self.string(text, &mut cancelled, |_| {
            matched = true;
            ControlFlow::Break(())
        })?;
        Ok(matched)
    }

    pub fn ranges(
        &mut self,
        text: &str,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Vec<Range<usize>>, Error> {
        let mut ranges = Vec::new();
        self.string(text, &mut cancelled, |range| {
            ranges.push(range);
            ControlFlow::Continue(())
        })?;
        Ok(ranges)
    }

    fn string(
        &mut self,
        text: &str,
        cancelled: &mut impl FnMut() -> bool,
        found: impl FnMut(Range<usize>) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        self.scan([text], cancelled, found)
    }

    // KMP state spans chunk seams but never crosses strings.
    fn scan<'t>(
        &mut self,
        chunks: impl IntoIterator<Item = &'t str>,
        cancelled: &mut impl FnMut() -> bool,
        mut found: impl FnMut(Range<usize>) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        let (mut state, mut at) = (0, 0);
        let budget = &mut self.budget;
        match &mut self.pattern {
            Pattern::Empty => {}
            Pattern::Bytes(bytes) => {
                let bytes = *bytes;
                for chunk in chunks {
                    for &byte in chunk.as_bytes() {
                        budget.spend(cancelled)?;
                        at += 1;
                        if advance(bytes, &self.fail, &mut state, byte, budget, cancelled)?
                            && found(at - bytes.len()..at).is_break()
                        {
                            return Ok(());
                        }
                    }
                }
            }
            Pattern::Folded { units, starts } => {
                let mut slot = 0;
                for chunk in chunks {
                    for scalar in chunk.chars() {
                        budget.spend(cancelled)?;
                        starts[slot] = at;
                        slot += 1;
                        if slot == starts.len() {
                            slot = 0;
                        }
                        at += scalar.len_utf8();
                        // A full match has overwritten every slot since reset.
                        if advance(
                            units,
                            &self.fail,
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
            }
        }
        Ok(())
    }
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
