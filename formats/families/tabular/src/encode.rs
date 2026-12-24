use std::borrow::Cow;

use crate::{Dialect, Field, Form, fields, scanner::BOM, value};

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

/// Return just the replacement field text for a complete record body at
/// absolute byte offset `at`, excluding its ending and any initial BOM.
/// Without an ending, a sole empty field must survive even at EOF.
pub fn replace(
    record: &[u8],
    at: u64,
    field: &Field,
    text: &str,
    dialect: Dialect,
) -> Result<String, Unrepresentable> {
    validate(field.form, dialect)?;
    if at == 0 && record.starts_with(BOM) {
        return Err(Unrepresentable);
    }
    let mut row = Vec::new();
    fields(record, at, dialect, &mut row).map_err(|_| Unrepresentable)?;
    let index = row.iter().position(|f| f == field).ok_or(Unrepresentable)?;
    let start = (field.range.start - at) as usize;
    let end = (field.range.end - at) as usize;

    let source = str::from_utf8(&record[start..end]).map_err(|_| Unrepresentable)?;
    if value(record, at, field, dialect)
        .map_err(|_| Unrepresentable)?
        .as_ref()
        == text.as_bytes()
    {
        return Ok(source.to_owned());
    }

    // A leading U+FEFF would be consumed by the scanner at file offset zero.
    let form = if field.form == Form::Bare
        && ((row.len() == 1 && text.is_empty())
            || (field.range.start == 0 && text.as_bytes().starts_with(BOM)))
    {
        Form::Quoted
    } else {
        field.form
    };
    let encoded = encode(text, form, dialect)?;
    let prefix = &record[..start];
    let suffix = &record[end..];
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
    Ok(encoded.into_owned())
}
