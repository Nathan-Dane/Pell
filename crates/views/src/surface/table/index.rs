use super::{Dialect, IndexKey, Stop, TableError, TableState};
use pell_actions::{EDITABLE_LIMIT, files::TextCheck};
use pell_format_tabular::{End, Field, MAX_STEP_BYTES, Record, Scanner, decoded_offset, fields};
use std::{ops::Range, sync::Arc};

/// One offset per complete record. The borrowed input is the source of truth
/// for both the scanner and the decoder, including on a stopped table.
pub struct TableIndex<'a> {
    pub(super) key: IndexKey,
    // Native indexes borrow the ready revision. Standalone samples own
    // their snapshot once. Workers clone the Arc in either case.
    pub(super) bytes: std::borrow::Cow<'a, Arc<[u8]>>,
    pub(super) offsets: Arc<Offsets>,
}

pub(super) struct Offsets {
    starts: Vec<u32>,
    scanned: usize,
    columns: usize,
    state: TableState,
}

pub(super) struct Caret {
    pub cell: (usize, usize),
    pub decoded_offset: usize,
}

impl Offsets {
    pub(super) fn build(
        dialect: Dialect,
        bytes: &[u8],
        canceled: impl Fn() -> bool,
    ) -> Result<Self, TableError> {
        if bytes.len() > EDITABLE_LIMIT {
            return Err(TableError::TooLarge);
        }
        let Dialect { delimiter, quote } = dialect;
        let allowed = |b: u8| b.is_ascii() && !matches!(b, b'\r' | b'\n');
        if !allowed(delimiter) || quote == Some(delimiter) || !quote.into_iter().all(allowed) {
            return Err(TableError::InvalidDialect);
        }
        let mut check = TextCheck::default();
        for part in bytes.chunks(MAX_STEP_BYTES) {
            if canceled() {
                return Err(TableError::Stale);
            }
            check.push(part).map_err(TableError::Unsafe)?;
        }
        check.finish().map_err(TableError::Unsafe)?;

        let mut starts = Vec::new();
        let mut columns = 0;
        let mut scanned = 0;
        let mut append = |record: Record, count| {
            // Complete inputs fit in 128 KiB, even with one record per byte.
            starts.push(record.start as u32);
            columns = columns.max(count);
            scanned = record.next as usize;
        };
        let mut scanner = Scanner::new(dialect, 0);
        let mut remaining = bytes;
        while !remaining.is_empty() {
            if canceled() {
                return Err(TableError::Stale);
            }
            let step = scanner.push_with(remaining, &mut append);
            if step.limit.is_some() {
                break;
            }
            remaining = &remaining[step.consumed..];
        }
        let state = match scanner.finish_with(&mut append) {
            End::Complete => TableState::Complete,
            End::Limit(limit) => TableState::Stopped(Stop::Limit(limit)),
            End::Unclosed { start } => {
                let line = physical_line(&bytes[..start as usize], canceled)?;
                TableState::Stopped(Stop::Unclosed { line })
            }
        };
        Ok(Self {
            starts,
            scanned,
            columns,
            state,
        })
    }
}

fn physical_line(prefix: &[u8], mut canceled: impl FnMut() -> bool) -> Result<usize, TableError> {
    let mut line = 1;
    let mut after_cr = false;
    for part in prefix.chunks(MAX_STEP_BYTES) {
        if canceled() {
            return Err(TableError::Stale);
        }
        for &byte in part {
            if byte == b'\r' || (byte == b'\n' && !after_cr) {
                line += 1;
            }
            after_cr = byte == b'\r';
        }
    }
    Ok(line)
}

impl TableIndex<'_> {
    pub fn records(&self) -> usize {
        self.offsets.starts.len()
    }

    pub fn columns(&self) -> usize {
        self.offsets.columns
    }

    pub fn state(&self) -> TableState {
        self.offsets.state
    }

    /// Absolute raw bytes including quotes. An empty field can have a zero-length
    /// range. Missing cells and coordinates outside the index have no range.
    pub fn field_range(
        &self,
        file_record: usize,
        column: usize,
    ) -> Result<Option<Range<u64>>, TableError> {
        self.offsets
            .field_range(&self.bytes, self.key.dialect, file_record, column)
    }

    /// File record, column and raw range containing this source byte.
    /// Separators, empty ranges and bytes outside complete records never match.
    pub fn field_at(&self, offset: u64) -> Result<Option<(usize, usize, Range<u64>)>, TableError> {
        if offset >= self.offsets.scanned as u64 {
            return Ok(None);
        }
        let Some(file_record) = self.offsets.record_at(offset) else {
            return Ok(None);
        };
        let mut fields = Vec::new();
        self.record(file_record, &mut fields)?;
        Ok(fields
            .into_iter()
            .enumerate()
            .find(|(_, field)| field.range.contains(&offset))
            .map(|(column, field)| (file_record, column, field.range)))
    }

    pub(super) fn record(
        &self,
        row: usize,
        scratch: &mut Vec<Field>,
    ) -> Result<(&[u8], u64), TableError> {
        self.offsets
            .record(&self.bytes, self.key.dialect, row, scratch)
    }
}

impl Offsets {
    pub(super) fn clamp_cursor(&self, cursor: &mut super::GridCursor) {
        let (Some(last_row), Some(last_column)) = (
            self.starts.len().checked_sub(1),
            self.columns.checked_sub(1),
        ) else {
            *cursor = Default::default();
            return;
        };
        cursor.position.record = cursor.position.record.min(last_row as u64);
        if let Some((row, column)) = cursor.selected {
            cursor.selected = Some((row.min(last_row), column.min(last_column)));
        }
    }

    fn record_at(&self, offset: u64) -> Option<usize> {
        self.starts
            .partition_point(|&start| u64::from(start) <= offset)
            .checked_sub(1)
    }

    pub(super) fn field_range(
        &self,
        bytes: &[u8],
        dialect: Dialect,
        record: usize,
        column: usize,
    ) -> Result<Option<Range<u64>>, TableError> {
        if record >= self.starts.len() || column >= self.columns {
            return Ok(None);
        }
        let mut fields = Vec::new();
        self.record(bytes, dialect, record, &mut fields)?;
        Ok(fields.get(column).map(|field| field.range.clone()))
    }

    // Unlike exact byte lookup, a caret on a separator belongs to the field
    // before it. This includes empty fields, both bytes of CRLF and final EOF.
    pub(super) fn caret(
        &self,
        bytes: &[u8],
        dialect: Dialect,
        offset: u64,
    ) -> Result<Option<Caret>, TableError> {
        if offset > self.scanned as u64
            || (offset == self.scanned as u64 && self.state != TableState::Complete)
        {
            return Ok(None);
        }
        let Some(record) = self.record_at(offset) else {
            return Ok(None);
        };
        let mut fields = Vec::new();
        let (body, at) = self.record(bytes, dialect, record, &mut fields)?;
        let Some(column) = fields.iter().rposition(|field| field.range.start <= offset) else {
            return Ok(None);
        };
        let field = &fields[column];
        let decoded_offset = decoded_offset(body, at, field, dialect, offset.min(field.range.end))
            .map_err(TableError::Field)?;
        Ok(Some(Caret {
            cell: (record, column),
            decoded_offset,
        }))
    }

    fn record<'a>(
        &self,
        bytes: &'a [u8],
        dialect: Dialect,
        row: usize,
        scratch: &mut Vec<Field>,
    ) -> Result<(&'a [u8], u64), TableError> {
        let start = self.starts[row] as usize;
        let next = self
            .starts
            .get(row + 1)
            .map_or(self.scanned, |n| *n as usize);
        let raw = &bytes[start..next];
        // The scanner already established this boundary, so only the final
        // terminator can be outside quotes.
        let body = raw
            .strip_suffix(b"\r\n")
            .or_else(|| raw.strip_suffix(b"\r"))
            .or_else(|| raw.strip_suffix(b"\n"))
            .unwrap_or(raw);
        scratch.clear();
        fields(body, start as u64, dialect, scratch).map_err(TableError::Field)?;
        Ok((body, start as u64))
    }
}

#[test]
fn unclosed_line_counts_split_crlf_once_and_checks_each_prefix_chunk() {
    use crate::presentation::gallery_table::COMMA;

    let mut bytes = vec![b'x'; MAX_STEP_BYTES - 1];
    bytes.extend_from_slice(b"\r\na\rb\n");
    let mut checks = 0;
    let result = physical_line(&bytes, || {
        checks += 1;
        checks == 2
    });
    assert_eq!(result, Err(TableError::Stale));

    bytes.extend_from_slice(b"\"unclosed");
    let offsets = Offsets::build(COMMA, &bytes, || false).expect("safe text");
    assert_eq!(
        offsets.state,
        TableState::Stopped(Stop::Unclosed { line: 4 })
    );
}
