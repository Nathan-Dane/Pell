//! Scan source rows off the input path. Keep one accumulator per column,
//! excluding headers and the source total, then cache by data revision.
use super::Places;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub from: f32,
    pub to: f32,
    pub heat: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    low: f64,
    high: f64,
    separator: char,
    most: u8,
    code: bool,
    comparable: bool,
    allow_grouping: bool,
    ambiguous: bool,
}

#[derive(Default)]
pub struct ColumnScan {
    full: usize,
    count: usize,
    low: f64,
    high: f64,
    separator: Option<char>,
    most: u8,
    non_integer: bool,
    leading_zero: bool,
    non_year: bool,
    decimal_comma: bool,
    clear_grouping: bool,
    grouped_comma: bool,
    units: Option<(String, String)>,
    mixed_units: bool,
}

struct Amount<'a> {
    prefix: &'a str,
    integer: &'a str,
    fraction: &'a str,
    suffix: &'a str,
    separator: Option<char>,
    value: f64,
}

fn parse(value: &str) -> Option<Amount<'_>> {
    // Reject oversized fields before scanning or allocating on the paint path.
    if value.len() > 512 {
        return None;
    }
    let s = value.trim();
    let digit = |c: char| c.is_ascii_digit();
    let start = s.find(digit)?;
    let end = s.rfind(digit)? + 1;
    let (prefix, suffix) = (&s[..start], &s[end..]);
    let sign = prefix.trim_end().strip_suffix(['+', '-', '−']);
    let currency = sign.unwrap_or(prefix);
    let symbol = currency.trim_end();
    if symbol.chars().count() > 3
        || !(symbol.is_empty()
            || currency != symbol && symbol.chars().all(|c| c.is_ascii_alphabetic())
            || symbol
                .chars()
                .all(|c| !c.is_alphanumeric() && !c.is_whitespace() && !"_+-−.,:".contains(c)))
    {
        return None;
    }
    let unit = suffix.trim_start();
    if unit.chars().count() > 4 || unit.chars().any(|c| c.is_whitespace() || ":/-".contains(c)) {
        return None;
    }
    let n = &s[start..end];
    let (integer, separator, fraction) = if let Some((i, f)) = n.split_once('.') {
        (i, Some('.'), f)
    } else if let Some((i, f)) = n.rsplit_once(',')
        && f.len() != 3
    {
        (i, Some(','), f)
    } else {
        (n, None, "")
    };
    if !fraction.chars().all(digit) {
        return None;
    }
    let mut separators = integer.chars().filter(|c| !c.is_ascii_digit());
    if let Some(first) = separators.next()
        && (Some(first) == separator || separators.any(|c| c != first))
    {
        return None;
    }
    let mut groups = integer.split([',', ' ', '\'', '’']);
    let first = groups.next()?;
    if first.is_empty()
        || (first.len() > 3 && first.len() != integer.len())
        || !first.chars().all(digit)
        || groups.any(|g| g.len() != 3 || !g.chars().all(digit))
    {
        return None;
    }
    let mut decimal: String = integer.chars().filter(char::is_ascii_digit).collect();
    decimal.push('.');
    decimal.push_str(fraction);
    let mut amount = decimal.parse::<f64>().ok()?;
    if !amount.is_finite() {
        return None;
    }
    if prefix.contains(['-', '−']) {
        amount = -amount
    }
    Some(Amount {
        prefix,
        integer,
        fraction,
        suffix,
        separator,
        value: amount,
    })
}

impl ColumnScan {
    pub fn push(&mut self, cell: &str) {
        if cell.trim().is_empty() {
            return;
        }
        self.full += 1;
        let Some(n) = parse(cell) else { return };
        if self.count == 0 {
            self.low = n.value;
            self.high = n.value
        }
        self.decimal_comma |= n.separator == Some(',');
        self.grouped_comma |= n.integer.contains(',');
        self.clear_grouping |= n.separator == Some('.') || n.integer.matches(',').count() > 1;
        let prefix = n
            .prefix
            .trim_end()
            .trim_end_matches(['+', '-', '−'])
            .trim_end();
        let suffix = n.suffix.trim_start();
        let (currency, unit) = self
            .units
            .get_or_insert_with(|| (prefix.to_owned(), suffix.to_owned()));
        self.mixed_units |= currency != prefix || unit != suffix;
        self.count += 1;
        self.low = self.low.min(n.value);
        self.high = self.high.max(n.value);
        // Prefer a period for unmarked integers in a mixed column, regardless of row order.
        if self.separator.is_none() || n.separator == Some('.') {
            self.separator = n.separator;
        }
        self.most = self.most.max(n.fraction.len().min(4) as u8);
        self.non_integer |= n.separator.is_some()
            || !n.prefix.is_empty()
            || !n.suffix.is_empty()
            || !n.integer.bytes().all(|b| b.is_ascii_digit());
        self.leading_zero |= n.integer.len() > 1 && n.integer.starts_with('0');
        self.non_year |=
            n.integer.len() != 4 || !(n.integer.starts_with("19") || n.integer.starts_with("20"));
    }
    pub fn finish(self) -> Option<Scale> {
        let code = !self.non_integer && (self.leading_zero || !self.non_year);
        if self.count < 2 || self.count < self.full - self.full / 5 {
            return None;
        }
        Some(Scale {
            low: self.low,
            high: self.high,
            separator: self.separator.unwrap_or('.'),
            most: self.most,
            code,
            ambiguous: self.grouped_comma && (self.decimal_comma || !self.clear_grouping),
            comparable: !self.mixed_units,
            allow_grouping: self.clear_grouping && !self.decimal_comma,
        })
    }
}

impl Scale {
    /// Starting point for the decimal stepper, capped at four places.
    pub fn places(self) -> u8 {
        self.most
    }

    fn amount(self, value: &str) -> Option<Amount<'_>> {
        let n = parse(value)?;
        // Totals are displayed with this scale but never vote in the scan.
        if n.integer.contains(',')
            && n.separator.is_none()
            && (self.separator == ','
                || (!self.allow_grouping && n.integer.matches(',').count() == 1))
        {
            return None;
        }
        Some(n)
    }

    pub fn mark(self, value: &str) -> Option<Mark> {
        if self.ambiguous || !self.comparable {
            return None;
        }
        let n = self.amount(value)?.value;
        let a = self.low.min(0.);
        let b = self.high.max(0.);
        // Normalise before subtracting opposite extremes that could overflow.
        let ratio = |v: f64, lo: f64, hi: f64| {
            let span = hi - lo;
            let x = if span.is_finite() {
                (v - lo) / span
            } else {
                (v / 2. - lo / 2.) / (hi / 2. - lo / 2.)
            };
            x.clamp(0., 1.) as f32
        };
        let bar = |v| if a == b { 0. } else { ratio(v, a, b) };
        Some(Mark {
            from: bar(n.min(0.)),
            to: bar(n.max(0.)),
            heat: if self.high == self.low {
                0.5
            } else {
                ratio(n, self.low, self.high)
            },
        })
    }

    /// Display only. Editing, copying, ordering and marks use the raw cell.
    pub fn display(self, value: &str, places: Places) -> Cow<'_, str> {
        if self.ambiguous || self.code || places == Places::Auto {
            return Cow::Borrowed(value);
        }
        let Some(n) = self.amount(value) else {
            return Cow::Borrowed(value);
        };
        let d = places as usize - 1;
        let mut digits: Vec<_> = n.integer.bytes().filter(u8::is_ascii_digit).collect();
        let whole = digits.len();
        digits.extend(n.fraction.bytes().take(d));
        digits.resize(whole + d, b'0');
        // Carry on the written digits so half ties never pass through floats.
        if n.fraction.as_bytes().get(d).is_some_and(|&b| b >= b'5') {
            let mut carry = true;
            for digit in digits.iter_mut().rev() {
                if *digit < b'9' {
                    *digit += 1;
                    carry = false;
                    break;
                }
                *digit = b'0';
            }
            if carry {
                digits.insert(0, b'1')
            }
        }
        let mut result = if digits.iter().all(|&b| b == b'0') && n.prefix.contains(['-', '−']) {
            n.prefix.trim_end().trim_end_matches(['-', '−']).to_owned()
        } else {
            n.prefix.to_owned()
        };
        let group = n.integer.chars().find(|c| !c.is_ascii_digit());
        let split = digits.len() - d;
        for (i, &digit) in digits[..split].iter().enumerate() {
            if i > 0
                && (split - i).is_multiple_of(3)
                && let Some(g) = group
            {
                result.push(g)
            }
            result.push(digit as char);
        }
        if d > 0 {
            result.push(n.separator.unwrap_or(self.separator));
            result.extend(digits[split..].iter().copied().map(char::from));
        }
        result.push_str(n.suffix);
        Cow::Owned(result)
    }
}
