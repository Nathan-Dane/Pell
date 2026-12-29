//! Portable data planning only. The host owns selection and the system clipboard.
use super::{GridState, TableIndex, TablePane, index::Offsets};
use pell_actions::EDITABLE_LIMIT;
use pell_format_tabular::{CellValue, Form, TSV, TableEdit, encode, parse_tsv, value};
use std::{
    ops::{Deref, Range},
    sync::Arc,
};

// Allow quoted expansion while bounding sparse rectangular output and input.
pub const TEXT_LIMIT: usize = EDITABLE_LIMIT * 3;
/// Native transfers share the byte budget of an editable document.
pub const EXCHANGE_LIMIT: usize = EDITABLE_LIMIT;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    InvalidRange,
    InvalidText,
    TooLarge,
    Canceled,
    NoRoom { rows: usize, columns: usize },
}

#[derive(Debug, Eq, PartialEq)]
pub struct Paste {
    pub edit: TableEdit,
    /// Display rectangle for a grid paste. Scalar paste keeps the selection.
    pub rectangle: Option<(Range<usize>, Range<usize>)>,
}

pub struct Clipboard {
    key: super::IndexKey,
    bytes: Arc<[u8]>,
    offsets: Arc<Offsets>,
    records: super::order::DisplayRecords<Arc<Vec<usize>>>,
    first: usize,
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    /// Capture the complete display-to-file mapping, including any heading.
    /// Keep the original surface key and selection generation for delivery.
    pub fn clipboard(&self, records: Vec<usize>) -> Result<Clipboard, Failure> {
        if records.len() != self.display_rows()
            || records
                .iter()
                .enumerate()
                .any(|(i, &r)| self.file_record(i) != Some(r))
        {
            return Err(Failure::InvalidRange);
        }
        Ok(self.clipboard_snapshot())
    }

    /// Constant-time capture. Retain the delivery key and selection generation
    /// at the call site, and perform all range processing off the input thread.
    pub fn clipboard_snapshot(&self) -> Clipboard {
        Clipboard {
            key: self.index.key,
            bytes: Arc::clone(&self.index.bytes),
            offsets: self.index.offsets.clone(),
            records: self.shared_records(),
            first: usize::from(self.header()),
        }
    }
}

/// Display row and half-open column range. Supply sorted, disjoint intervals.
pub type Interval = (usize, Range<usize>);

impl Clipboard {
    fn record(&self, row: usize) -> Result<usize, Failure> {
        self.records.file_record(row).ok_or(Failure::InvalidRange)
    }

    fn index(&self) -> TableIndex<'_> {
        TableIndex {
            key: self.key,
            bytes: std::borrow::Cow::Borrowed(&self.bytes),
            offsets: self.offsets.clone(),
        }
    }

    fn validate(&self, spans: &[Interval]) -> Result<(), Failure> {
        let width = self.index().columns();
        if spans.is_empty()
            || spans.iter().any(|(r, c)| {
                *r < self.first || *r >= self.records.len() || c.is_empty() || c.end > width
            })
            || spans
                .windows(2)
                .any(|s| (s[0].0, s[0].1.end) > (s[1].0, s[1].1.start))
        {
            return Err(Failure::InvalidRange);
        }
        Ok(())
    }

    /// Run off the input thread. Pack touched rows and columns, preserving holes.
    pub fn copy(
        &self,
        spans: &[Interval],
        mut canceled: impl FnMut() -> bool,
    ) -> Result<String, Failure> {
        self.validate(spans)?;
        let index = self.index();
        let mut columns = vec![false; index.columns()];
        let mut rows = 0;
        let mut remaining = TEXT_LIMIT + 1;
        for group in spans.chunk_by(|a, b| a.0 == b.0) {
            if canceled() {
                return Err(Failure::Canceled);
            }
            rows += 1;
            for (_, range) in group {
                remaining = remaining
                    .checked_sub(range.len())
                    .ok_or(Failure::TooLarge)?;
                columns[range.clone()].fill(true);
            }
        }
        let columns: Vec<_> = columns
            .iter()
            .enumerate()
            .filter_map(|(i, &used)| used.then_some(i))
            .collect();
        if rows > (TEXT_LIMIT + 1) / columns.len() {
            return Err(Failure::TooLarge);
        }
        let mut text = String::new();
        let mut fields = Vec::new();
        for (i, group) in spans.chunk_by(|a, b| a.0 == b.0).enumerate() {
            if canceled() {
                return Err(Failure::Canceled);
            }
            if i > 0 {
                text.push('\n');
            }
            let (body, at) = index
                .record(self.record(group[0].0)?, &mut fields)
                .map_err(|_| Failure::InvalidText)?;
            let mut selected = group.iter().peekable();
            for (j, &c) in columns.iter().enumerate() {
                if j > 0 {
                    text.push('\t');
                }
                while selected.peek().is_some_and(|(_, range)| range.end <= c) {
                    selected.next();
                }
                if selected.peek().is_some_and(|(_, range)| range.contains(&c))
                    && let Some(field) = fields.get(c)
                {
                    let bytes = value(body, at, field, self.key.dialect)
                        .map_err(|_| Failure::InvalidText)?;
                    let cell = str::from_utf8(&bytes).map_err(|_| Failure::InvalidText)?;
                    text.push_str(
                        &encode(cell, Form::Bare, TSV).map_err(|_| Failure::InvalidText)?,
                    );
                }
            }
            if text.len() > TEXT_LIMIT {
                return Err(Failure::TooLarge);
            }
        }
        // Distinguish a final blank record from a terminating newline.
        if text.ends_with('\n') {
            text.push_str("\"\"");
        }
        if text.len() > TEXT_LIMIT {
            return Err(Failure::TooLarge);
        }
        Ok(text)
    }

    pub fn clear(
        &self,
        spans: &[Interval],
        canceled: impl FnMut() -> bool,
    ) -> Result<TableEdit, Failure> {
        self.paste_value(spans, "", canceled)
    }

    /// Broadcast a literal value, including any embedded line breaks, when
    /// the host has plain text rather than a tabular clipboard payload.
    pub fn paste_value(
        &self,
        spans: &[Interval],
        text: &str,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<TableEdit, Failure> {
        self.validate(spans)?;
        let index = self.index();
        let mut fields = Vec::new();
        let mut cells = Vec::new();
        for group in spans.chunk_by(|a, b| a.0 == b.0) {
            if canceled() {
                return Err(Failure::Canceled);
            }
            let record = self.record(group[0].0)?;
            let (body, at) = index
                .record(record, &mut fields)
                .map_err(|_| Failure::InvalidText)?;
            for (_, range) in group {
                let end = if text.is_empty() {
                    range.end.min(fields.len())
                } else {
                    range.end
                };
                for column in range.start..end {
                    if let Some(field) = fields.get(column) {
                        if field.form == Form::Malformed {
                            return Err(Failure::InvalidText);
                        }
                        if value(body, at, field, self.key.dialect)
                            .map_err(|_| Failure::InvalidText)?
                            .as_ref()
                            == text.as_bytes()
                        {
                            continue;
                        }
                    }
                    if !text.is_empty() && cells.len() >= EDITABLE_LIMIT / text.len() {
                        return Err(Failure::TooLarge);
                    }
                    cells.push(CellValue {
                        record,
                        column,
                        text: text.to_owned(),
                    });
                }
            }
        }
        Ok(replacements(cells))
    }

    pub fn paste(
        &self,
        spans: &[Interval],
        text: &str,
        mut canceled: impl FnMut() -> bool,
    ) -> Result<Paste, Failure> {
        if canceled() {
            return Err(Failure::Canceled);
        }
        if text.len() > TEXT_LIMIT {
            return Err(Failure::TooLarge);
        }
        let grid = parse_tsv(text).map_err(|_| Failure::InvalidText)?;
        let height = grid.len();
        let width = grid
            .iter()
            .map(Vec::len)
            .max()
            .ok_or(Failure::InvalidText)?;
        if height == 1 && width == 1 {
            return Ok(Paste {
                edit: self.paste_value(spans, &grid[0][0], canceled)?,
                rectangle: None,
            });
        }
        self.validate(spans)?;
        let top = spans[0].0;
        let left = spans
            .iter()
            .map(|(_, c)| c.start)
            .min()
            .expect("nonempty selection");
        let rows = (top + height).saturating_sub(self.records.len());
        let columns = (left + width).saturating_sub(self.index().columns());
        if rows > 0 || columns > 0 {
            return Err(Failure::NoRoom { rows, columns });
        }
        let mut cells = Vec::new();
        for (i, row) in grid.into_iter().enumerate() {
            if canceled() {
                return Err(Failure::Canceled);
            }
            for (j, text) in row.into_iter().enumerate() {
                cells.push(CellValue {
                    record: self.record(top + i)?,
                    column: left + j,
                    text,
                });
            }
        }
        Ok(Paste {
            edit: replacements(cells),
            rectangle: Some((top..top + height, left..left + width)),
        })
    }
}

fn replacements(mut cells: Vec<CellValue>) -> TableEdit {
    cells.sort_unstable_by_key(|cell| (cell.record, cell.column));
    TableEdit::ReplaceCells(cells)
}

// Validate raw TableEdit callers too. Share only a filtered projection and
// build its membership map off-thread, after window admission.
pub(crate) struct Targets {
    first: usize,
    rows: usize,
    columns: usize,
    filtered: Option<Arc<Vec<usize>>>,
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    pub(crate) fn bulk_targets(&self) -> Targets {
        Targets {
            first: usize::from(self.header()),
            rows: self.index.records(),
            columns: self.index.columns(),
            filtered: self
                .state
                .projection
                .as_ref()
                .filter(|p| p.records.len() < self.index.records())
                .map(|p| p.records.clone()),
        }
    }
}

impl Targets {
    pub(crate) fn check(self, cells: &[CellValue]) -> Result<(), pell_actions::Rejection> {
        use pell_actions::Rejection;
        let visible = self.filtered.map(|records| {
            let mut selected = vec![false; self.rows];
            for &record in records.iter() {
                selected[record] = true;
            }
            selected
        });
        // A nonempty cell in column c requires at least c separators in
        // this record. Bound padding before allocating the candidate splice.
        let mut minimum = 0usize;
        for row in cells.chunk_by(|a, b| a.record == b.record) {
            let r = row[0].record;
            if !(self.first..self.rows).contains(&r) || visible.as_ref().is_some_and(|v| !v[r]) {
                return Err(Rejection::InvalidRange);
            }
            let mut separators = 0;
            for cell in row {
                if cell.column >= self.columns {
                    return Err(Rejection::InvalidRange);
                }
                if !cell.text.is_empty() {
                    separators = separators.max(cell.column);
                    minimum = minimum.saturating_add(cell.text.len());
                }
            }
            minimum = minimum.saturating_add(separators);
            if minimum > EDITABLE_LIMIT {
                return Err(Rejection::TooLarge);
            }
        }
        Ok(())
    }
}

#[test]
fn range_edit_sparse_expansion_is_bounded_and_missing_clears_are_empty() {
    use crate::presentation::gallery_table;
    let key = gallery_table::example().surface_key();
    let input = format!("{}\n{}", "\t".repeat(4095), "x\n".repeat(1000));
    let grid = GridState::new(key, 1, TSV, input.as_bytes()).expect("sparse grid");
    let data = grid.clipboard((0..1001).collect()).expect("mapping");
    let spans: Vec<_> = (1..1001).map(|row| (row, 1..4096)).collect();
    assert_eq!(data.copy(&spans, || false), Err(Failure::TooLarge));
    assert_eq!(
        data.clear(&spans, || false),
        Ok(TableEdit::ReplaceCells(Vec::new()))
    );
    let far: Vec<_> = (1..1001).map(|row| (row, 4095..4096)).collect();
    let TableEdit::ReplaceCells(cells) = data.paste_value(&far, "x", || false).expect("values")
    else {
        unreachable!()
    };
    assert_eq!(
        grid.bulk_targets().check(&cells),
        Err(pell_actions::Rejection::TooLarge)
    );
    let text = data
        .copy(&[(0, 1..2), (1, 1..2)], || false)
        .expect("blank records");
    assert_eq!(
        parse_tsv(&text).expect("round trip"),
        vec![vec![""], vec![""]]
    );
}

#[test]
fn clipboard_snapshot_shares_ranks_and_freezes_the_display_mapping() {
    use super::{Direction, Order, order::DisplayRecords};
    use crate::presentation::gallery_table::{COMMA, synthetic};
    let mut grid = synthetic(b"Item,Group\nZ,keep\nC,omit\nA,keep", COMMA).expect("fixture");
    grid.set_header(false);
    let raw = grid.clipboard_snapshot();
    assert!(matches!(raw.records, DisplayRecords::Identity(4)));
    assert!(Arc::ptr_eq(&raw.bytes, &grid.index.bytes));
    assert!(Arc::ptr_eq(&raw.offsets, &grid.index.offsets));
    grid.set_header(true);
    for filter in [Some((1, "keep".into())), None] {
        let filtered = filter.is_some();
        let order = Order {
            sort: Some((0, Direction::Ascending)),
            filter,
        };
        let reply = grid
            .start_order(order)
            .expect("start")
            .run(|| false)
            .expect("sort");
        grid.accept_order(reply).expect("accept");
        let captured = grid.clipboard_snapshot();
        let DisplayRecords::Projected { records, .. } = &captured.records else {
            panic!("expected projection")
        };
        assert!(Arc::ptr_eq(
            records,
            &grid.state.projection.as_ref().expect("active").records
        ));
        for row in 0..=grid.display_rows() {
            assert_eq!(captured.records.file_record(row), grid.file_record(row));
        }
        assert_eq!(
            captured.copy(&[(0, 0..1)], || false),
            Err(Failure::InvalidRange)
        );
        grid.set_header(false);
        assert_eq!(captured.copy(&[(1, 0..1)], || false).expect("frozen"), "A");
        assert_eq!(captured.record(0), Ok(0));
        assert_eq!(captured.record(1), Ok(3));
        let expected = if filtered {
            vec![0, 3, 1]
        } else {
            vec![0, 3, 2, 1]
        };
        assert_eq!(captured.records.len(), expected.len());
        for (row, record) in expected.into_iter().enumerate() {
            assert_eq!(captured.record(row), Ok(record));
        }
        let ordinary = grid.clipboard_snapshot();
        assert_eq!(ordinary.record(0), Ok(3));
        if !filtered {
            assert_eq!(ordinary.record(2), Ok(0));
        }
        assert!(grid.clipboard(vec![0]).is_err());
        grid.set_header(true);
    }
    assert_eq!(raw.copy(&[(0, 0..1)], || false).expect("identity"), "Item");
}
