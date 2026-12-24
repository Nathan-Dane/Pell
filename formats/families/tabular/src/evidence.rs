use crate::{Delimited, Dialect, End, MAX_STEP_BYTES, Scanner};

const PROBE: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Evidence {
    Confident(Dialect),
    Weak(Weakness),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Weakness {
    Empty,
    OneField,
    Ambiguous,
    Unclosed,
    TooFewRecords,
    Limit,
}

/// Infer a dialect after the caller has checked text safety. Pass the entire
/// editable file with verified EOF, or a prefix with `complete = false`.
/// Only complete records in the first 64 KiB vote. For a complete file the
/// remaining bytes still have to pass quote and structural checks.
pub fn sample(bytes: &[u8], complete: bool, defaults: &Delimited) -> Evidence {
    match choose(bytes, complete, defaults) {
        Ok(dialect) => Evidence::Confident(dialect),
        Err(reason) => Evidence::Weak(reason),
    }
}

fn choose(bytes: &[u8], complete: bool, defaults: &Delimited) -> Result<Dialect, Weakness> {
    let dialect = |delimiter| Dialect {
        delimiter,
        quote: defaults.quote,
    };
    let primary = dialect(defaults.delimiter);
    let (probe, tail) = bytes.split_at(bytes.len().min(PROBE));
    let eof = complete && tail.is_empty();
    let (rows, scanner) = inspect(probe, eof, primary)?;
    let mut alternative = None;
    let mut fallback = Weakness::OneField;
    for &delimiter in defaults.alternates {
        let candidate = dialect(delimiter);
        let (other, alternate_scanner) = match inspect(probe, eof, candidate) {
            Ok(result) => result,
            Err(reason) => {
                fallback = reason;
                continue;
            }
        };
        if other.first > 1 && !other.uneven {
            if rows.split || alternative.is_some() {
                return Err(Weakness::Ambiguous);
            }
            if other.count >= 2 {
                alternative = Some((candidate, alternate_scanner));
            }
        }
    }
    let (selected, scanner) = alternative.unwrap_or((primary, scanner));
    if complete && let Some(mut scanner) = scanner {
        // Continue the selected grammar without admitting another record to the vote.
        feed(&mut scanner, tail, &mut |_, _| {})?;
        check_end(scanner.finish_with(&mut |_, _| {}))?;
    }
    if selected != primary {
        return Ok(selected);
    }
    if rows.count == 0 && eof {
        return Err(Weakness::Empty);
    }
    if rows.count == 0 || (!complete && rows.count < 2) {
        return Err(Weakness::TooFewRecords);
    }
    if rows.first < 2 {
        return Err(fallback);
    }
    Ok(primary)
}

#[derive(Default)]
struct Rows {
    count: usize,
    first: usize,
    uneven: bool,
    split: bool,
}

fn inspect(
    bytes: &[u8],
    complete: bool,
    dialect: Dialect,
) -> Result<(Rows, Option<Scanner>), Weakness> {
    let mut rows = Rows::default();
    let mut scanner = Scanner::new(dialect, 0);
    let mut observe = |_, width| {
        if rows.count == 0 {
            rows.first = width;
        }
        rows.count += 1;
        rows.uneven |= width != rows.first;
        rows.split |= width > 1;
    };
    feed(&mut scanner, bytes, &mut observe)?;
    if complete {
        check_end(scanner.finish_with(&mut observe))?;
        Ok((rows, None))
    } else {
        Ok((rows, Some(scanner)))
    }
}

fn feed(
    scanner: &mut Scanner,
    bytes: &[u8],
    observe: &mut impl FnMut(crate::Record, usize),
) -> Result<(), Weakness> {
    for chunk in bytes.chunks(MAX_STEP_BYTES) {
        if scanner.push_with(chunk, observe).limit.is_some() {
            return Err(Weakness::Limit);
        }
    }
    Ok(())
}

fn check_end(end: End) -> Result<(), Weakness> {
    match end {
        End::Complete => Ok(()),
        End::Unclosed { .. } => Err(Weakness::Unclosed),
        End::Limit(_) => Err(Weakness::Limit),
    }
}
