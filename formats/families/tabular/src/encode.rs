use std::borrow::Cow;

use crate::{Dialect, Field, Form, Record, fields, scanner::BOM, value};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unrepresentable;

fn validate(was: Form, dialect: Dialect) -> Result<(), Unrepresentable> {
    let syntax = |b: u8| b.is_ascii() && !matches!(b, b'\r' | b'\n');
    if was == Form::Malformed
        || (was == Form::Quoted && dialect.quote.is_none())
        || !syntax(dialect.delimiter)
        || dialect
            .quote
            .is_some_and(|q| !syntax(q) || q == dialect.delimiter)
    {
        return Err(Unrepresentable);
    }
    Ok(())
}

/// Encode a value in isolation. Use [replace] to preserve unchanged source
/// spelling and handle record boundaries and the file prefix.
pub fn encode(text: &str, was: Form, dialect: Dialect) -> Result<Cow<'_, str>, Unrepresentable> {
    validate(was, dialect)?;
    if was == Form::Bare
        && !text.bytes().any(|b| {
            b == dialect.delimiter || Some(b) == dialect.quote || matches!(b, b'\r' | b'\n')
        })
    {
        return Ok(Cow::Borrowed(text));
    }

    let quote = char::from(dialect.quote.ok_or(Unrepresentable)?);
    let mut encoded = String::with_capacity(text.len() + 2);
    encoded.push(quote);
    for ch in text.chars() {
        if ch == quote {
            encoded.push(quote);
        }
        encoded.push(ch);
    }
    encoded.push(quote);
    Ok(Cow::Owned(encoded))
}

/// Return just the replacement field text. Supply the scanner record and
/// field from the same file snapshot and dialect. Only the target record
/// and its immediate boundaries are inspected.
pub fn replace(
    file: &[u8],
    record: Record,
    field: &Field,
    text: &str,
    dialect: Dialect,
) -> Result<String, Unrepresentable> {
    validate(field.form, dialect)?;
    let at = record.start;
    let offset = |n| usize::try_from(n).map_err(|_| Unrepresentable);
    let start = offset(at)?;
    let end = offset(record.end)?;
    let next = offset(record.next)?;
    let body = file.get(start..end).ok_or(Unrepresentable)?;
    let ending = file.get(end..next).ok_or(Unrepresentable)?;
    let preceding = &file[..start];
    let after_cr = preceding.ends_with(b"\r");
    let first = if file.starts_with(BOM) { BOM.len() } else { 0 };
    if start != first && !after_cr && !preceding.ends_with(b"\n")
        || after_cr && file.get(start) == Some(&b'\n')
    {
        return Err(Unrepresentable);
    }
    match ending {
        b"" if next == file.len() && !body.is_empty() => {}
        b"\r" if file.get(next) != Some(&b'\n') => {}
        b"\n" | b"\r\n" => {}
        _ => return Err(Unrepresentable),
    }
    let mut row = Vec::new();
    fields(body, at, dialect, &mut row).map_err(|_| Unrepresentable)?;
    let index = row.iter().position(|f| f == field).ok_or(Unrepresentable)?;
    let start = (field.range.start - at) as usize;
    let end = (field.range.end - at) as usize;

    let encoded = encode_field(file, record, field, text, dialect, row.len() == 1)?;
    let prefix = &body[..start];
    let suffix = &body[end..];
    let candidate = [prefix, encoded.as_bytes(), suffix].concat();
    let count = row.len();
    row.clear();
    fields(&candidate, at, dialect, &mut row).map_err(|_| Unrepresentable)?;
    if row.len() != count {
        return Err(Unrepresentable);
    }
    let edited = &row[index];
    if edited.form == Form::Malformed
        || &candidate[..(edited.range.start - at) as usize] != prefix
        || &candidate[(edited.range.end - at) as usize..] != suffix
        || value(&candidate, at, edited, dialect)
            .map_err(|_| Unrepresentable)?
            .as_ref()
            != text.as_bytes()
    {
        return Err(Unrepresentable);
    }
    Ok(encoded)
}

// Caller has already decoded the row and validated these absolute offsets.
pub(crate) fn encode_field(
    file: &[u8],
    record: Record,
    field: &Field,
    text: &str,
    dialect: Dialect,
    single: bool,
) -> Result<String, Unrepresentable> {
    validate(field.form, dialect)?;
    let at = record.start;
    let body = &file[at as usize..record.end as usize];
    let start = (field.range.start - at) as usize;
    let end = (field.range.end - at) as usize;
    let source = str::from_utf8(&body[start..end]).map_err(|_| Unrepresentable)?;
    if value(body, at, field, dialect)
        .map_err(|_| Unrepresentable)?
        .as_ref()
        == text.as_bytes()
    {
        return Ok(source.to_owned());
    }

    // Clearing the body can erase an unterminated row or merge two endings.
    let loses_row = single
        && text.is_empty()
        && (record.end == record.next
            || (file[..at as usize].ends_with(b"\r")
                && file[record.end as usize..record.next as usize] == *b"\n"));
    // A leading U+FEFF would be consumed by the scanner at file offset zero.
    let form = if field.form == Form::Bare
        && (loses_row || (field.range.start == 0 && text.as_bytes().starts_with(BOM)))
    {
        Form::Quoted
    } else {
        field.form
    };
    let encoded = encode(text, form, dialect)?;
    Ok(encoded.into_owned())
}
