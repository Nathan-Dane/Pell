//! Portable projection of complete delimited input. All ranges are zero-based.
mod appearance;
pub mod clipboard;
pub use appearance::NumericScan;
pub(crate) mod find;
mod impact;
mod index;
pub use impact::Impact;
mod lifetime;
mod order;
mod range;
pub use range::{RangeMode, Selection, SelectionRect};
mod structure;
use super::{ContentKey, Display, SurfaceKey};
use crate::en;
pub use index::TableIndex;
pub use lifetime::{Accepted, TableReply, TableWork};
pub(crate) use lifetime::{MoveInput, Table};
pub use order::{
    Direction, Order, OrderReply, OrderRunner, OrderWork, ProjectionKey, ReadProjection, ReadWindow,
};
use pell_actions::{OpenId, files::Unsafe};
pub use pell_format_tabular::{Dialect, Limit};
use pell_format_tabular::{Field, FieldError, Form, value};
use std::{
    borrow::Cow,
    ops::{Deref, DerefMut, Range},
};

// All tests that reserve the application-wide worker slots share this lock.
#[cfg(test)]
pub(crate) static TABLE_JOB_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

// Desktop executes checked rebuilds inline only within this measured bound.
const _: () = assert!(pell_actions::EDITABLE_LIMIT <= 128 * 1024);

pub const MAX_CELLS: usize = 4096;
pub const MAX_CELL_BYTES: usize = 256;

/// Page tickets, zoom and header settings invalidate frames, not record offsets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexKey {
    pub open: OpenId,
    pub pane: u64,
    pub content: ContentKey,
    pub dialect: Dialect,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableError {
    TooLarge,
    Incomplete,
    InvalidColumn,
    InvalidDialect,
    Unsafe(Unsafe),
    Field(FieldError),
    Stale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableState {
    Loading,
    Partial,
    Complete,
    Stopped(Stop),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Unsafe { at: u64 },
    Unclosed { line: usize },
    Limit(Limit),
    ReadFailed { at: u64 },
    Changed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CellKind {
    Value,
    Empty,
    Missing,
    Malformed,
    Multiline,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Cell {
    /// Absolute source bytes, including quotes. Missing cells have no range.
    pub range: Option<Range<u64>>,
    pub kind: CellKind,
    /// Full decoded value for accessibility and copy. Paint only [Self::preview].
    pub value: String,
}

// The index checks UTF-8 and ASCII separators. Preserve the decoder's
// borrow or reuse its buffer when it collapsed doubled quotes.
fn decoded_text<'a>(
    body: &'a [u8],
    at: u64,
    field: &Field,
    dialect: Dialect,
) -> Result<Cow<'a, str>, TableError> {
    let bytes = value(body, at, field, dialect).map_err(TableError::Field)?;
    Ok(match bytes {
        Cow::Borrowed(slice) => Cow::Borrowed(std::str::from_utf8(slice).expect("safe text")),
        Cow::Owned(buffer) => Cow::Owned(String::from_utf8(buffer).expect("safe text")),
    })
}

impl Cell {
    fn decode(
        body: &[u8],
        at: u64,
        field: Option<&Field>,
        dialect: Dialect,
    ) -> Result<Self, TableError> {
        let Some(field) = field else {
            return Ok(Self {
                range: None,
                kind: CellKind::Missing,
                value: String::new(),
            });
        };
        let value = decoded_text(body, at, field, dialect)?.into_owned();
        let kind = if field.form == Form::Malformed {
            CellKind::Malformed
        } else if value.is_empty() {
            CellKind::Empty
        } else if value.contains(['\r', '\n']) {
            CellKind::Multiline
        } else {
            CellKind::Value
        };
        Ok(Self {
            range: Some(field.range.clone()),
            kind,
            value,
        })
    }

    pub fn preview(&self) -> &str {
        preview(&self.value)
    }

    pub fn clipped(&self) -> bool {
        self.preview().len() < self.value.len()
    }
}

fn preview(value: &str) -> &str {
    let text = &value[..value.floor_char_boundary(MAX_CELL_BYTES)];
    text.split(['\r', '\n']).next().expect("at least one line")
}

/// One full spoken label per visible column. Paint only the preview.
#[derive(Debug)]
pub struct ColumnLabel(String);

impl ColumnLabel {
    pub fn accessible_name(&self) -> &str {
        &self.0
    }

    pub fn preview(&self) -> &str {
        preview(&self.0)
    }

    pub fn clipped(&self) -> bool {
        self.preview().len() < self.0.len()
    }
}

#[derive(Debug)]
pub struct Window {
    pub key: SurfaceKey,
    /// Display positions, including a pinned header.
    pub records: Range<usize>,
    file_records: Option<Vec<usize>>,
    pub columns: Range<usize>,
    pub labels: Vec<ColumnLabel>,
    /// Row major, with no gaps for missing fields.
    pub cells: Vec<Cell>,
}

impl Window {
    pub fn file_record(&self, row: usize) -> Option<usize> {
        if !self.records.contains(&row) {
            return None;
        }
        Some(
            self.file_records
                .as_ref()
                .map_or(row, |ids| ids[row - self.records.start]),
        )
    }

    pub fn cell(&self, row: usize, column: usize) -> Option<&Cell> {
        if !self.records.contains(&row) || !self.columns.contains(&column) {
            return None;
        }
        self.cells
            .get((row - self.records.start) * self.columns.len() + (column - self.columns.start))
    }

    /// Borrow the header until the name is formatted for assistive technology.
    pub fn accessible_name(
        &self,
        row: usize,
        column: usize,
    ) -> Option<impl std::fmt::Display + '_> {
        let cell = self.cell(row, column)?;
        Some(en::table_cell(
            self.file_record(row)?,
            self.labels[column - self.columns.start].accessible_name(),
            cell.kind,
        ))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    /// Display position.
    pub record: u64,
    pub offset: f32,
    pub x: f32,
}

/// Live grids borrow the pane. Standalone gallery grids own their state.
pub struct GridState<'a, S = Box<TablePane>> {
    index: TableIndex<'a>,
    surface: SurfaceKey,
    state: S,
}

#[derive(Default)]
pub struct TablePane {
    style: crate::table_style::Style,
    total_row: bool,
    numeric: Option<appearance::Cache>,
    epoch: u64,
    header: bool,
    compact: bool,
    hide_numbers: bool,
    requested_pins: usize,
    pinned_preview: bool,
    preview_mount: Option<std::sync::Weak<()>>,
    column_widths: Vec<Option<f32>>,
    cursor: GridCursor,
    selection_generation: u64,
    range: Option<range::Multi>,
    sweep: Option<range::Sweep>,
    reveal: bool,
    // Absolute directed endpoints for this selection, or the baseline
    // while Source is displayed before a rebuild.
    source: Option<(u64, u64)>,
    // Survives content revisions. Only the live Source pane can supply
    // endpoints for a new index, including after Undo during a rebuild.
    follow_source: bool,
    movement: Option<std::sync::Arc<()>>,
    projection: Option<order::Projection>,
    order_cleared: bool,
    pending: Option<order::Pending>,
    runner: std::sync::Weak<std::sync::Mutex<order::Slot>>,
    /// Retained only while the projection has no visible rows.
    empty_column: Option<usize>,
}

#[derive(Default)]
pub struct GridCursor {
    pub position: Position,
    /// File record and column, independent of display order.
    pub selected: Option<(usize, usize)>,
    /// UTF-8 byte position of the Source head within the decoded cell.
    /// Absent for a missing field or a selection made in the grid.
    pub decoded_offset: Option<usize>,
}

impl<S: Deref<Target = TablePane>> Deref for GridState<'_, S> {
    type Target = GridCursor;

    fn deref(&self) -> &GridCursor {
        &self.state.cursor
    }
}

impl TablePane {
    fn set_selected(&mut self, selected: Option<(usize, usize)>) {
        if self.range.is_some() || self.cursor.selected != selected {
            self.movement = None;
            self.selection_generation = self
                .selection_generation
                .checked_add(1)
                .expect("selection generation exhausted");
        }
        self.range = None;
        self.sweep = None;
        if self.cursor.selected != selected {
            self.source = None;
            self.follow_source = false;
            self.cursor.decoded_offset = None;
            self.cursor.selected = selected;
        }
    }
}

impl<'a> GridState<'a> {
    pub(crate) fn new(
        surface: SurfaceKey,
        pane: u64,
        dialect: Dialect,
        bytes: &'a [u8],
    ) -> Result<Self, TableError> {
        let key = IndexKey {
            open: surface.open,
            pane,
            content: surface.content,
            dialect,
        };
        let offsets = index::Offsets::build(dialect, bytes, || false)?;
        Ok(Self {
            surface,
            index: TableIndex {
                key,
                bytes: std::borrow::Cow::Owned(bytes.into()),
                offsets: offsets.into(),
            },
            state: Box::default(),
        })
    }
}

impl<'a, S: Deref<Target = TablePane>> GridState<'a, S> {
    pub fn index(&self) -> &TableIndex<'a> {
        &self.index
    }

    /// Decode an original file cell, independent of display order. Sparse cells are empty.
    /// Malformed fields have no editable value.
    pub fn cell_text(&self, record: usize, column: usize) -> Option<String> {
        if record >= self.index.records() || column >= self.index.columns() {
            return None;
        }
        let mut fields = Vec::new();
        let (body, at) = self.index.record(record, &mut fields).ok()?;
        let Some(field) = fields.get(column) else {
            return Some(String::new());
        };
        if field.form == Form::Malformed {
            return None;
        }
        let text = value(body, at, field, self.index.key.dialect).ok()?;
        String::from_utf8(text.into_owned()).ok()
    }

    pub fn index_key(&self) -> IndexKey {
        self.index.key
    }

    pub fn surface_key(&self) -> SurfaceKey {
        self.surface
    }

    pub fn accessible_name(&self) -> String {
        en::table_name(
            self.display_rows(),
            self.index.columns(),
            self.index.state(),
        )
    }

    /// Sample file order independently of the current projection. Include all
    /// columns, reducing the sample for wide records to fit one window.
    pub fn width_sample(&self, key: SurfaceKey) -> Result<Window, TableError> {
        let columns = self.index.columns();
        let rows = 128.min(MAX_CELLS / columns.max(1));
        self.window(key, 0..rows, 0..columns, false)
    }

    pub fn header(&self) -> bool {
        self.state.header
    }

    pub fn selection_generation(&self) -> u64 {
        self.state.selection_generation
    }

    pub fn row_numbers(&self) -> bool {
        !self.state.hide_numbers
    }

    pub fn compact(&self) -> bool {
        self.state.compact
    }

    /// Manual widths in file column order. Missing entries use automatic sizing.
    pub fn column_widths(&self) -> &[Option<f32>] {
        &self.state.column_widths
    }

    /// Layout may temporarily show fewer pinned columns in a narrow pane.
    pub fn requested_pins(&self) -> usize {
        self.state.requested_pins
    }

    /// Intersect with known records and columns. Keep the requested rows
    /// first, narrowing the right edge to stay within the preparation budget.
    pub fn visible(
        &self,
        key: SurfaceKey,
        rows: Range<usize>,
        columns: Range<usize>,
    ) -> Result<Window, TableError> {
        self.window(key, rows, columns, true)
    }

    fn window(
        &self,
        key: SurfaceKey,
        rows: Range<usize>,
        columns: Range<usize>,
        projected: bool,
    ) -> Result<Window, TableError> {
        if key != self.surface
            || key.display != Display::Table
            || key.open != self.index.key.open
            || key.content != self.index.key.content
        {
            return Err(TableError::Stale);
        }
        let count = if projected {
            self.display_rows()
        } else {
            self.index.records()
        };
        let mut records = intersect(rows, count, MAX_CELLS);
        let columns = intersect(
            columns,
            self.index.columns(),
            MAX_CELLS / records.len().max(1),
        );
        if columns.is_empty() {
            records.end = records.start;
        }
        let mut fields = Vec::new();
        let mut labels: Vec<_> = columns
            .clone()
            .map(|column| ColumnLabel((column + 1).to_string()))
            .collect();
        let dialect = self.index.key.dialect;
        if self.state.header && !columns.is_empty() {
            let (body, at) = self.index.record(0, &mut fields)?;
            for (column, label) in columns.clone().zip(&mut labels) {
                let cell = Cell::decode(body, at, fields.get(column), dialect)?;
                if !cell.value.is_empty() {
                    *label = ColumnLabel(cell.value);
                }
            }
        }
        // Cells and labels each decode at most 128 KiB of input. With up to
        // 4096 cells and numbered fallbacks the window stays below 4 MiB.
        let mut cells = Vec::with_capacity(records.len() * columns.len());
        let mut file_records = (projected && self.state.projection.is_some())
            .then(|| Vec::with_capacity(records.len()));
        for row in records.clone() {
            let record = if let Some(ids) = &mut file_records {
                let record = self.file_record(row).expect("intersected display range");
                ids.push(record);
                record
            } else {
                row
            };
            let (body, at) = self.index.record(record, &mut fields)?;
            for column in columns.clone() {
                cells.push(Cell::decode(body, at, fields.get(column), dialect)?);
            }
        }
        Ok(Window {
            key,
            records,
            file_records,
            columns,
            labels,
            cells,
        })
    }
}

impl<S: DerefMut<Target = TablePane>> GridState<'_, S> {
    /// Changing the file record or column retires a move even if selection returns.
    pub fn set_selected(&mut self, selected: Option<(usize, usize)>) {
        self.state.set_selected(selected);
    }

    /// Request a one-shot reveal even when keyboard travel did not change the file.
    pub fn reveal_selected(&mut self) {
        self.state.reveal = self.selected.is_some();
    }

    /// Consume a layout change once the pane can show its selection.
    pub fn take_reveal(&mut self) -> bool {
        std::mem::take(&mut self.state.reveal)
    }

    /// Drag autoscroll changes only the viewport.
    pub fn set_position(&mut self, position: Position) {
        self.state.cursor.position = position;
    }

    pub fn toggle_row_numbers(&mut self) {
        self.state.hide_numbers = !self.state.hide_numbers;
    }

    pub fn set_compact(&mut self, compact: bool) {
        if self.state.compact != compact {
            self.state.compact = compact;
            self.invalidate_layout();
        }
    }

    pub fn set_column_widths(&mut self, mut widths: Vec<Option<f32>>) {
        widths.truncate(self.index.columns());
        self.state.column_widths = widths;
    }

    pub fn set_requested_pins(&mut self, pins: usize) {
        if self.state.requested_pins != pins {
            self.state.pinned_preview = false;
            self.state.requested_pins = pins;
            self.invalidate_layout();
        }
    }

    pub fn set_header(&mut self, header: bool) {
        if self.state.header != header {
            self.state.header = header;
            self.state.numeric = None;
            self.state.reveal = true;
            self.invalidate_frame();
            if self.state.projection.is_some() {
                self.reconcile_selection();
            }
        }
    }

    // Header changes and accepted projections replace display coordinates.
    fn invalidate_frame(&mut self) {
        self.state.range = None;
        self.state.sweep = None;
        self.invalidate_layout();
    }

    fn invalidate_layout(&mut self) {
        self.state.pending = None;
        self.state.epoch = self.state.epoch.checked_add(1).expect("settings exhausted");
        self.surface.settings = self
            .surface
            .settings
            .checked_add(1)
            .expect("settings exhausted");
    }
}

fn intersect(range: Range<usize>, total: usize, budget: usize) -> Range<usize> {
    let start = range.start.min(total);
    start..range.end.min(total).max(start).min(start + budget)
}

#[test]
fn page_turns_invalidate_frames_but_preserve_record_identity() {
    let mut grid = crate::presentation::gallery_table::example();
    let first = grid.surface_key();
    let index = grid.index_key();
    grid.surface.generation += 1;
    assert_eq!(grid.index_key(), index);
    assert!(matches!(
        grid.visible(first, 0..1, 0..1),
        Err(TableError::Stale)
    ));
    assert!(grid.visible(grid.surface_key(), 0..1, 0..1).is_ok());
    grid.surface.content = ContentKey::Custom(1);
    assert!(matches!(
        grid.visible(grid.surface_key(), 0..1, 0..1),
        Err(TableError::Stale)
    ));
}
