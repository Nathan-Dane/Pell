//! Frozen accepted order, independent of pending sort and filter work.
use super::{GridState, TableIndex, TablePane, decoded_text, order::DisplayRecords};
use pell_actions::Rejection;
use pell_navigation::find::{Error, Needle};
use std::{borrow::Cow, ops::Deref, sync::Arc};

pub(crate) struct Scan {
    index: TableIndex<'static>,
    records: DisplayRecords<Arc<Vec<usize>>>,
}

pub(crate) struct Matches {
    pub cells: Vec<(usize, usize)>,
    pub rows: Vec<usize>,
    pub hidden: usize,
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    pub(crate) fn find_snapshot(&self) -> Scan {
        Scan {
            index: TableIndex {
                key: self.index.key,
                bytes: Cow::Owned(Arc::clone(&self.index.bytes)),
                offsets: self.index.offsets.clone(),
            },
            records: self.shared_records(),
        }
    }
}

impl Scan {
    pub(crate) fn run(
        self,
        needle: &mut Needle<'_>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Result<Matches, Error> {
        let mut hits = Matches {
            cells: Vec::new(),
            rows: Vec::new(),
            hidden: self.index.records() - self.records.len(),
        };
        let mut fields = Vec::new();
        for row in 0..self.records.len() {
            if cancelled() {
                return Err(Error::Cancelled);
            }
            let record = self.records.file_record(row).ok_or(Rejection::Stale)?;
            let (body, at) = self
                .index
                .record(record, &mut fields)
                .map_err(|_| Rejection::InvalidRange)?;
            for (column, field) in fields.iter().enumerate() {
                let text = decoded_text(body, at, field, self.index.key.dialect)
                    .map_err(|_| Rejection::InvalidRange)?;
                if needle.contains(&text, &mut cancelled)? {
                    hits.cells.push((record, column));
                    hits.rows.push(row);
                }
            }
        }
        Ok(hits)
    }
}

#[test]
fn same_surface_with_a_different_dialect_refuses_delivery() {
    use crate::presentation::{
        find::{Find, Mode},
        gallery_table::example,
    };
    let mut grid = example();
    let mut find = Find::open("Ribe").expect("query");
    let pending = grid.find_request(&mut find, Mode::Query).expect("capture");
    grid.index.key.dialect.delimiter = b';';
    let reply = pending.run(|| false).expect("scan").expect("complete");
    assert!(!reply.matches(&find, &grid.find_capture()));
}

#[test]
fn find_borrows_display_values_except_when_unescaping_quotes() {
    use crate::presentation::gallery_table::{COMMA, synthetic};
    use pell_navigation::find::Case;

    let csv = "A,B,C,D,E,F\nplain,\"quoted, text\",\"say \"\"hi\"\"\",\"bad\"!,東京,\"café\n茶\"";
    let grid = synthetic(csv.as_bytes(), COMMA).expect("table");
    let expected = [
        ("plain", false),
        ("quoted, text", false),
        ("say \"hi\"", true),
        ("\"bad\"!", false),
        ("東京", false),
        ("café\n茶", false),
    ];
    let display = grid
        .visible(grid.surface_key(), 1..2, 0..expected.len())
        .expect("display");
    let mut fields = Vec::new();
    let (body, at) = grid.index.record(1, &mut fields).expect("record");
    assert_eq!(fields.len(), expected.len());
    for (column, (value, owned)) in expected.into_iter().enumerate() {
        let text = decoded_text(body, at, &fields[column], COMMA).expect("decoded");
        assert_eq!(matches!(text, Cow::Owned(_)), owned, "{value}");
        if let Cow::Borrowed(slice) = &text {
            assert!(body.as_ptr_range().contains(&slice.as_ptr()));
        }
        assert_eq!(text, value);
        let cell = display.cell(1, column).expect("cell");
        assert_eq!(cell.value, text.as_ref());

        let mut needle = Needle::new(value, Case::Exact, || false).expect("needle");
        let matches = grid
            .find_snapshot()
            .run(&mut needle, || false)
            .expect("scan");
        assert_eq!(matches.cells, [(1, column)]);
        assert_eq!(matches.rows, [1]);
        assert_eq!(matches.hidden, 0);
    }
}
