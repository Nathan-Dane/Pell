use std::{borrow::Cow, ops::Range};

use crate::{Dialect, MAX_FIELDS, scanner::State};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Form {
    Bare,
    Quoted,
    /// Text follows a closing quote. Preserve the entire source field.
    Malformed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    /// Absolute byte range including any quotes, excluding separators.
    pub range: Range<u64>,
    pub form: Form,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldError {
    OffsetOverflow,
    TooManyFields,
    RecordEnding,
    Unclosed,
    InvalidRange,
    InvalidQuotes,
}

/// Append fields from one complete record body (start..end) at its absolute
/// start. An empty body denotes a blank row. Errors leave prior output intact.
pub fn fields(
    record: &[u8],
    at: u64,
    dialect: Dialect,
    out: &mut Vec<Field>,
) -> Result<(), FieldError> {
    let end = at
        .checked_add(record.len() as u64)
        .ok_or(FieldError::OffsetOverflow)?;
    let previous = out.len();
    let mut start = at;
    let mut state = State::FieldStart;
    for (i, &byte) in record.iter().enumerate() {
        let next = state.advance(byte, dialect);
        match next {
            State::AfterCr | State::AfterLf => {
                out.truncate(previous);
                return Err(FieldError::RecordEnding);
            }
            State::FieldStart => {
                if out.len() - previous == MAX_FIELDS - 1 {
                    out.truncate(previous);
                    return Err(FieldError::TooManyFields);
                }
                let delimiter = at + i as u64;
                out.push(Field {
                    range: start..delimiter,
                    form: form(state),
                });
                start = delimiter + 1;
            }
            _ => {}
        }
        state = next;
    }
    if state == State::Quoted {
        out.truncate(previous);
        return Err(FieldError::Unclosed);
    }
    out.push(Field {
        range: start..end,
        form: form(state),
    });
    Ok(())
}

fn form(state: State) -> Form {
    match state {
        State::AfterQuote => Form::Quoted,
        State::Malformed => Form::Malformed,
        _ => Form::Bare,
    }
}

/// Decode a field from the same record body, absolute start and dialect used
/// by [fields]. Only collapsing doubled quotes requires a copy.
pub fn value<'a>(
    record: &'a [u8],
    at: u64,
    field: &Field,
    dialect: Dialect,
) -> Result<Cow<'a, [u8]>, FieldError> {
    let local = |offset: u64| {
        offset
            .checked_sub(at)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(FieldError::InvalidRange)
    };
    let raw = record
        .get(local(field.range.start)?..local(field.range.end)?)
        .ok_or(FieldError::InvalidRange)?;
    if field.form != Form::Quoted {
        return Ok(Cow::Borrowed(raw));
    }
    let quote = dialect.quote.ok_or(FieldError::InvalidQuotes)?;
    let body = raw
        .strip_prefix(&[quote])
        .and_then(|s| s.strip_suffix(&[quote]))
        .ok_or(FieldError::InvalidQuotes)?;
    let Some(first) = body.iter().position(|&b| b == quote) else {
        return Ok(Cow::Borrowed(body));
    };
    let mut decoded = Vec::with_capacity(body.len());
    decoded.extend_from_slice(&body[..first]);
    let mut bytes = body[first..].iter().copied();
    while let Some(byte) = bytes.next() {
        if byte == quote && bytes.next() != Some(quote) {
            return Err(FieldError::InvalidQuotes);
        }
        decoded.push(byte);
    }
    Ok(Cow::Owned(decoded))
}
