use std::ops::Range;

use crate::{Dialect, End, Form, MAX_STEP_BYTES, Record, Scanner, encode};

#[derive(Debug, Eq, PartialEq)]
pub struct RecordMove {
    /// Absolute file byte range, excluding the last affected record's ending.
    pub range: Range<usize>,
    pub replacement: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MoveError {
    InvalidDialect,
    InvalidIndex,
    Incomplete(End),
    ChangedBoundaries,
    Canceled,
}

/// Plan one replacement against a complete file. Both indices are zero-based
/// file records, with destination measured after the move. The caller owns
/// revision checks and header, sort and filter policy. Unchanged bytes yield None.
pub fn move_record(
    file: &[u8],
    dialect: Dialect,
    source: usize,
    destination: usize,
    mut canceled: impl FnMut() -> bool,
) -> Result<Option<RecordMove>, MoveError> {
    // Use the same dialect admission as cell edits.
    encode("", Form::Bare, dialect).map_err(|_| MoveError::InvalidDialect)?;
    let mut records = Vec::new();
    scan(&[file], dialect, &mut canceled, |r| records.push(r))?;
    let first = source.min(destination);
    let last = source.max(destination);
    if last >= records.len() {
        return Err(MoveError::InvalidIndex);
    }
    if source == destination {
        return Ok(None);
    }

    let range = records[first].start as usize..records[last].end as usize;
    let mut replacement = Vec::with_capacity(range.len());
    let body_at = |i: usize| {
        if i == destination {
            records[source]
        } else if (source..destination).contains(&i) {
            records[i + 1]
        } else if destination < i && i <= source {
            records[i - 1]
        } else {
            records[i]
        }
    };
    let mut changed = false;
    let mut append = |bytes: &[u8]| {
        for chunk in bytes.chunks(MAX_STEP_BYTES) {
            if canceled() {
                return Err(MoveError::Canceled);
            }
            let at = range.start + replacement.len();
            changed |= chunk != &file[at..at + chunk.len()];
            replacement.extend_from_slice(chunk);
        }
        Ok(())
    };
    for (i, slot) in records.iter().enumerate().take(last + 1).skip(first) {
        let body = body_at(i);
        append(&file[body.start as usize..body.end as usize])?;
        if i != last {
            append(&file[slot.end as usize..slot.next as usize])?;
        }
    }
    if !changed {
        return Ok(None);
    }

    // The first offset fixes the BOM. From there each body length and
    // terminator length determines the next absolute boundary.
    let mut expected = records.iter().enumerate();
    let mut valid = true;
    let parts = [&file[..range.start], &replacement, &file[range.end..]];
    scan(&parts, dialect, &mut canceled, |actual| {
        valid &= expected.next().is_some_and(|(i, slot)| {
            let body = body_at(i);
            (i != 0 || actual.start == slot.start)
                && actual.end - actual.start == body.end - body.start
                && actual.next - actual.end == slot.next - slot.end
        });
    })?;
    if !valid || expected.next().is_some() {
        return Err(MoveError::ChangedBoundaries);
    }
    Ok(Some(RecordMove { range, replacement }))
}

fn scan(
    parts: &[&[u8]],
    dialect: Dialect,
    canceled: &mut impl FnMut() -> bool,
    mut record: impl FnMut(Record),
) -> Result<(), MoveError> {
    let mut scanner = Scanner::new(dialect, 0);
    let mut emit = |r, _| record(r);
    for &part in parts {
        let mut remaining = part;
        while !remaining.is_empty() {
            if canceled() {
                return Err(MoveError::Canceled);
            }
            let step = scanner.push_with(remaining, &mut emit);
            if let Some(limit) = step.limit {
                return Err(MoveError::Incomplete(End::Limit(limit)));
            }
            remaining = &remaining[step.consumed..];
        }
    }
    if canceled() {
        return Err(MoveError::Canceled);
    }
    match scanner.finish_with(&mut emit) {
        End::Complete => Ok(()),
        end => Err(MoveError::Incomplete(end)),
    }
}
