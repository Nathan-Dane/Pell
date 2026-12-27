use crate::{Dialect, Field, FieldError, Form, scanner::State, value};

pub const TSV: Dialect = Dialect {
    delimiter: b'\t',
    quote: Some(b'"'),
};

/// Parse bounded clipboard text with the table quote rules. Preserve a leading
/// U+FEFF as data and count columns beyond MAX_FIELDS for a precise room error.
/// A final line ending terminates the last record. Empty text is one empty cell.
pub fn parse_tsv(text: &str) -> Result<Vec<Vec<String>>, FieldError> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut start = 0;
    let mut state = State::FieldStart;
    let mut after_cr = false;
    for (i, byte) in text.bytes().chain(std::iter::once(b'\n')).enumerate() {
        if after_cr && byte == b'\n' {
            start = i + 1;
            after_cr = false;
            continue;
        }
        after_cr = false;
        if i == text.len() && start == i && row.is_empty() && !rows.is_empty() {
            break;
        }
        let next = state.advance(byte, TSV);
        if next == State::Malformed {
            return Err(FieldError::InvalidQuotes);
        }
        if matches!(next, State::FieldStart | State::AfterCr | State::AfterLf) {
            let field = Field {
                range: start as u64..i as u64,
                form: if state == State::AfterQuote {
                    Form::Quoted
                } else {
                    Form::Bare
                },
            };
            let decoded = value(text.as_bytes(), 0, &field, TSV)?;
            row.push(String::from_utf8(decoded.into_owned()).expect("ASCII TSV syntax"));
            if next != State::FieldStart {
                rows.push(std::mem::take(&mut row));
                after_cr = next == State::AfterCr;
            }
            start = i + 1;
            state = State::FieldStart;
        } else {
            state = next;
        }
    }
    if state == State::Quoted {
        return Err(FieldError::Unclosed);
    }
    Ok(rows)
}
