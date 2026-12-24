use super::{Dialect, IndexKey, Stop, TableError, TableState};
use pell_actions::{EDITABLE_LIMIT, files::TextCheck};
use pell_format_tabular::{End, Field, Record, Scanner, fields};

/// One offset per complete record. The borrowed input is the source of truth
/// for both the scanner and the decoder, including on a stopped table.
pub struct TableIndex<'a> {
    pub(super) key: IndexKey,
    bytes: &'a [u8],
    starts: Vec<u32>,
    scanned: usize,
    columns: usize,
    state: TableState,
}

impl<'a> TableIndex<'a> {
    pub(super) fn build(key: IndexKey, bytes: &'a [u8]) -> Result<Self, TableError> {
        if bytes.len() > EDITABLE_LIMIT {
            return Err(TableError::TooLarge);
        }
        let Dialect { delimiter, quote } = key.dialect;
        let allowed = |b: u8| b.is_ascii() && !matches!(b, b'\r' | b'\n');
        if !allowed(delimiter) || quote == Some(delimiter) || !quote.into_iter().all(allowed) {
            return Err(TableError::InvalidDialect);
        }
        let mut check = TextCheck::default();
        check
            .push(bytes)
            .and_then(|()| check.finish())
            .map_err(TableError::Unsafe)?;

        let mut starts = Vec::new();
        let mut columns = 0;
        let mut scanned = 0;
        let mut append = |record: Record, count| {
            // Complete inputs fit in 128 KiB, even with one record per byte.
            starts.push(record.start as u32);
            columns = columns.max(count);
            scanned = record.next as usize;
        };
        let mut scanner = Scanner::new(key.dialect, 0);
        let mut remaining = bytes;
        while !remaining.is_empty() {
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
                let prefix = &bytes[..start as usize];
                let line = 1 + prefix
                    .iter()
                    .enumerate()
                    .filter(|&(i, b)| {
                        *b == b'\n' || (*b == b'\r' && prefix.get(i + 1) != Some(&b'\n'))
                    })
                    .count();
                TableState::Stopped(Stop::Unclosed { line })
            }
        };
        Ok(Self {
            key,
            bytes,
            starts,
            scanned,
            columns,
            state,
        })
    }

    pub fn records(&self) -> usize {
        self.starts.len()
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn state(&self) -> TableState {
        self.state
    }

    pub(super) fn record(
        &self,
        row: usize,
        scratch: &mut Vec<Field>,
    ) -> Result<(&[u8], u64), TableError> {
        let start = self.starts[row] as usize;
        let next = self
            .starts
            .get(row + 1)
            .map_or(self.scanned, |n| *n as usize);
        let raw = &self.bytes[start..next];
        // The scanner already established this boundary, so only the final
        // terminator can be outside quotes.
        let body = raw
            .strip_suffix(b"\r\n")
            .or_else(|| raw.strip_suffix(b"\r"))
            .or_else(|| raw.strip_suffix(b"\n"))
            .unwrap_or(raw);
        scratch.clear();
        fields(body, start as u64, self.key.dialect, scratch).map_err(TableError::Field)?;
        Ok((body, start as u64))
    }
}
