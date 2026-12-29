//! V1 stores five text records, then layer choices. Inherited fields use
//! 255, distinct from an explicit value equal to the parent. Named families
//! are length-prefixed UTF-8. Never allocate from an unchecked length.
use super::*;

const VERSION: u8 = 1;
const LINK: u8 = 255;
pub const MAX_BYTES: usize = 1024;
const MAX_FAMILY: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    Version,
    Length,
    Invalid,
}

pub(super) fn byte(input: &mut &[u8]) -> Result<u8, DecodeError> {
    input.split_off_first().ok_or(DecodeError::Length).copied()
}

fn family(s: &str) -> Result<(), DecodeError> {
    if s.len() > MAX_FAMILY || s.is_empty() || s.trim() != s || s.chars().any(char::is_control) {
        return Err(DecodeError::Invalid);
    }
    Ok(())
}

fn write_font(out: &mut Vec<u8>, font: Option<&Font>) -> Result<(), DecodeError> {
    match font {
        None => out.push(LINK),
        Some(Font::Sans) => out.push(0),
        Some(Font::Serif) => out.push(1),
        Some(Font::Mono) => out.push(2),
        Some(Font::Rounded) => out.push(3),
        Some(Font::Family(s)) => {
            family(s)?;
            out.extend([4, s.len() as u8]);
            out.extend(s.as_bytes())
        }
    }
    Ok(())
}

fn font(input: &mut &[u8]) -> Result<Font, DecodeError> {
    Ok(match byte(input)? {
        0 => Font::Sans,
        1 => Font::Serif,
        2 => Font::Mono,
        3 => Font::Rounded,
        4 => {
            let len = byte(input)? as usize;
            let name = input.split_off(..len).ok_or(DecodeError::Length)?;
            let s = std::str::from_utf8(name).map_err(|_| DecodeError::Invalid)?;
            family(s)?;
            Font::Family(s.into())
        }
        _ => return Err(DecodeError::Invalid),
    })
}

fn size(input: &mut &[u8]) -> Result<u8, DecodeError> {
    match byte(input)? {
        n @ 10..=18 => Ok(n),
        _ => Err(DecodeError::Invalid),
    }
}
fn flag(input: &mut &[u8]) -> Result<bool, DecodeError> {
    match byte(input)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(DecodeError::Invalid),
    }
}
fn optional<T>(
    input: &mut &[u8],
    read: fn(&mut &[u8]) -> Result<T, DecodeError>,
) -> Result<Option<T>, DecodeError> {
    if input.first() == Some(&LINK) {
        byte(input)?;
        Ok(None)
    } else {
        read(input).map(Some)
    }
}
fn text(i: &mut &[u8]) -> Result<Text, DecodeError> {
    Ok(Text {
        font: font(i)?,
        weight: Weight::read(i)?,
        italic: flag(i)?,
        underline: flag(i)?,
        case: Case::read(i)?,
        size: size(i)?,
        ink: Ink::read(i)?,
        align: Align::read(i)?,
    })
}
fn overrides(i: &mut &[u8]) -> Result<Overrides, DecodeError> {
    Ok(Overrides {
        font: optional(i, font)?,
        weight: optional(i, Weight::read)?,
        italic: optional(i, flag)?,
        underline: optional(i, flag)?,
        case: optional(i, Case::read)?,
        size: optional(i, size)?,
        ink: optional(i, Ink::read)?,
        align: optional(i, Align::read)?,
    })
}

impl Style {
    pub fn encode(&self) -> Result<Vec<u8>, DecodeError> {
        let mut out = vec![VERSION];
        for t in [&self.head, &self.row] {
            write_font(&mut out, Some(&t.font))?;
            out.extend([
                t.weight as u8,
                t.italic as u8,
                t.underline as u8,
                t.case as u8,
                t.size,
                t.ink as u8,
                t.align as u8,
            ]);
        }
        for t in [&self.number, &self.pinned, &self.total] {
            if t.size == Some(LINK) {
                return Err(DecodeError::Invalid);
            }
            write_font(&mut out, t.font.as_ref())?;
            out.extend([
                t.weight.map_or(LINK, |v| v as u8),
                t.italic.map_or(LINK, u8::from),
                t.underline.map_or(LINK, u8::from),
                t.case.map_or(LINK, |v| v as u8),
                t.size.unwrap_or(LINK),
                t.ink.map_or(LINK, |v| v as u8),
                t.align.map_or(LINK, |v| v as u8),
            ]);
        }
        out.extend([
            self.places as u8,
            self.numbers as u8,
            self.header as u8,
            self.pinned_fill as u8,
            self.total_fill as u8,
            self.total_line as u8,
            self.fill as u8,
            self.fill_shade as u8,
            self.rows as u8,
            self.columns as u8,
            self.header_line as u8,
            self.pattern as u8,
            self.line_shade as u8,
            self.edge as u8,
            self.stroke as u8,
            self.surface as u8,
            self.pieces as u8,
            self.corners as u8,
        ]);
        Self::decode(&out)?;
        Ok(out)
    }

    pub fn decode(mut bytes: &[u8]) -> Result<Self, DecodeError> {
        if bytes.len() > MAX_BYTES {
            return Err(DecodeError::Length);
        }
        let i = &mut bytes;
        if byte(i)? != VERSION {
            return Err(DecodeError::Version);
        }
        let s = Self {
            head: text(i)?,
            row: text(i)?,
            number: overrides(i)?,
            pinned: overrides(i)?,
            total: overrides(i)?,
            places: Places::read(i)?,
            numbers: Numbers::read(i)?,
            header: Header::read(i)?,
            pinned_fill: Accent::read(i)?,
            total_fill: Accent::read(i)?,
            total_line: TotalLine::read(i)?,
            fill: Fill::read(i)?,
            fill_shade: Shade::read(i)?,
            rows: RowLines::read(i)?,
            columns: ColumnLines::read(i)?,
            header_line: HeaderLine::read(i)?,
            pattern: Pattern::read(i)?,
            line_shade: Shade::read(i)?,
            edge: Edge::read(i)?,
            stroke: Stroke::read(i)?,
            surface: Surface::read(i)?,
            pieces: Pieces::read(i)?,
            corners: Corners::read(i)?,
        };
        if !bytes.is_empty() {
            return Err(DecodeError::Length);
        }
        if s.row.align == Align::Column
            || s.number.align == Some(Align::Column)
            || (s.edge == Edge::None && s.stroke != Stroke::Thin)
        {
            return Err(DecodeError::Invalid);
        }
        Ok(s)
    }
}

#[test]
fn row_rule_v1_tags_are_fixed() {
    for (tag, rows) in [
        (0, RowLines::None),
        (1, RowLines::All),
        (2, RowLines::Fifth),
    ] {
        let style = Style {
            rows,
            ..Style::default()
        };
        let mut bytes = style.encode().expect("valid style");
        let offset = bytes.len() - 10;
        assert_eq!(bytes[offset], tag);
        assert_eq!(Style::decode(&bytes).expect("v1 row rule"), style);
        bytes[offset] = 255;
        assert!(Style::decode(&bytes).is_err());
    }
}
