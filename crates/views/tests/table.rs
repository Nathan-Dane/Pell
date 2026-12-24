use pell_actions::EDITABLE_LIMIT;
use pell_views::{
    presentation::gallery_table::{COMMA, example, synthetic},
    surface::{Builtin, Display, resolve, table::*},
};
use std::path::Path;

#[test]
fn descriptor_is_only_a_hint() {
    static DEFAULT: pell_format_tabular::Delimited = pell_format_tabular::Delimited {
        format: pell_format_core::Format {
            id: "sample",
            extensions: &["sample"],
        },
        delimiter: b',',
        quote: Some(b'"'),
        alternates: &[],
    };
    let entry = Builtin::Delimited(&DEFAULT);
    assert_eq!(resolve(Path::new("test.SAMPLE"), &[entry]), Some(entry));
    assert_eq!(resolve(Path::new("test.txt"), &[entry]), None);
}

#[test]
fn visible_ranges_preserve_original_bytes_and_distinguish_absence() {
    let bytes = "\u{feff}a,b,c\r\n\"Ø\"\"x\",\r\"a\"b,\"first\r\nsecond\",\"\"\n\n".as_bytes();
    let grid = synthetic(bytes, COMMA).expect("safe");
    let key = grid.surface_key();
    assert_eq!(grid.index().records(), 4);
    assert_eq!(grid.index().columns(), 3);
    let all = grid.visible(key, 0..4, 0..3).expect("frame");
    assert_eq!(all.cell(0, 0).expect("first").range, Some(3..4));
    let quoted = all.cell(1, 0).expect("escaped quote");
    assert_eq!(quoted.value, "Ø\"x");
    assert_eq!(quoted.range, Some(10..17));
    assert_eq!(all.cell(1, 1).expect("empty").range, Some(18..18));
    assert_eq!(all.cell(1, 2).expect("missing").range, None);
    assert_eq!(all.cell(2, 0).expect("malformed").value, "\"a\"b");
    assert_eq!(all.cell(2, 0).expect("malformed").kind, CellKind::Malformed);
    let multiline = all.cell(2, 1).expect("multiline");
    assert_eq!(multiline.kind, CellKind::Multiline);
    assert_eq!(multiline.value, "first\r\nsecond");
    assert_eq!(multiline.preview(), "first");
    assert!(multiline.clipped());
    assert_eq!(all.cell(2, 2).expect("quoted empty").kind, CellKind::Empty);
    assert_eq!(all.cell(3, 0).expect("blank").kind, CellKind::Empty);
    assert_eq!(all.cell(3, 1).expect("absent").kind, CellKind::Missing);
    assert_eq!(
        all.accessible_name(1, 1).expect("cell name").to_string(),
        "Record 2, column 2, empty"
    );
    assert_eq!(
        all.accessible_name(1, 2).expect("cell name").to_string(),
        "Record 2, column 3, missing"
    );
    for row in 0..=4 {
        for col in 0..=3 {
            let part = grid
                .visible(key, row..usize::MAX, col..usize::MAX)
                .expect("suffix");
            assert_eq!(part.cells.len(), (4 - row) * (3 - col));
            for r in 0..4 {
                for c in 0..3 {
                    assert_eq!(
                        part.cell(r, c),
                        all.cell(r, c).filter(|_| r >= row && c >= col)
                    );
                }
            }
        }
    }
    assert!(
        grid.visible(key, usize::MAX..usize::MAX, 0..2)
            .expect("past")
            .cells
            .is_empty()
    );
}

#[test]
fn header_changes_labels_only_and_retires_old_frames() {
    let mut grid = example();
    grid.set_position(Position {
        record: 2,
        offset: 3.5,
        x: 10.0,
    });
    grid.set_selected(Some((2, 1)));
    let first = grid.surface_key();
    let index = grid.index_key();
    let before = grid.visible(first, 0..4, 0..3).expect("frame");
    assert_eq!(
        before
            .labels
            .iter()
            .map(ColumnLabel::preview)
            .collect::<Vec<_>>(),
        ["1", "2", "3"]
    );
    grid.set_header(true);
    let after = grid.visible(grid.surface_key(), 0..4, 0..3).expect("frame");
    assert_eq!(
        after
            .labels
            .iter()
            .map(ColumnLabel::preview)
            .collect::<Vec<_>>(),
        ["City", "Region", "Notes"]
    );
    assert_eq!(
        after.accessible_name(0, 0).expect("cell name").to_string(),
        "Record 1, column City"
    );
    assert_eq!(before.cells, after.cells);
    assert_eq!(grid.position.offset, 3.5);
    assert_eq!(grid.selected, Some((2, 1)));
    grid.set_header(false);
    assert_eq!(grid.index_key(), index);
    for stale in [first, after.key, example().surface_key()] {
        assert!(matches!(
            grid.visible(stale, 0..1, 0..1),
            Err(TableError::Stale)
        ));
    }
    let mut wrong = grid.surface_key();
    wrong.display = Display::Text;
    assert!(matches!(
        grid.visible(wrong, 0..1, 0..1),
        Err(TableError::Stale)
    ));
}

#[test]
fn clipping_keeps_full_decoded_values() {
    for n in [252, 253, 255, 256] {
        let input = format!("{}🌊", "a".repeat(n));
        let grid = synthetic(input.as_bytes(), COMMA).expect("safe");
        let window = grid.visible(grid.surface_key(), 0..1, 0..1).expect("frame");
        let cell = &window.cells[0];
        assert_eq!(cell.value, input);
        assert_eq!(cell.preview().len(), if n == 252 { 256 } else { n });
        assert_eq!(cell.clipped(), n > 252);
    }
}

#[test]
fn only_complete_records_contribute_to_extent() {
    for bytes in [&b""[..], b"\xef\xbb\xbf"] {
        let grid = synthetic(bytes, COMMA).expect("safe");
        assert_eq!(grid.index().records(), 0);
        assert_eq!(grid.index().columns(), 0);
    }
    let grid = synthetic(b"\"x\ny\"\r\na,b\r\"unclosed\n", COMMA).expect("safe");
    assert_eq!(
        grid.index().state(),
        TableState::Stopped(Stop::Unclosed { line: 4 })
    );
    assert_eq!(grid.index().records(), 2);
    assert!(grid.accessible_name().contains("Unclosed quote on line 4"));
    let input = format!("ok\n{}", ",".repeat(4096));
    let grid = synthetic(input.as_bytes(), COMMA).expect("safe");
    assert_eq!(
        grid.index().state(),
        TableState::Stopped(Stop::Limit(Limit::Fields { start: 3 }))
    );
    assert_eq!(grid.index().columns(), 1);
    let window = grid
        .visible(grid.surface_key(), 0..2, 0..2)
        .expect("prefix");
    assert_eq!(window.cells.len(), 1);
    assert_eq!(window.cells[0].value, "ok");
    assert!(matches!(
        synthetic(b"a\n\0", COMMA),
        Err(TableError::Unsafe(_))
    ));
    assert!(matches!(
        synthetic(&vec![b'a'; EDITABLE_LIMIT + 1], COMMA),
        Err(TableError::TooLarge)
    ));
}

#[test]
fn wide_and_dense_tables_bound_the_window() {
    let input = format!("{}last\n", ",".repeat(3999)).repeat(30);
    let grid = synthetic(input.as_bytes(), COMMA).expect("safe");
    assert_eq!(grid.index().columns(), 4000);
    let key = grid.surface_key();
    let widths = grid.width_sample(key).expect("width sample");
    assert_eq!(widths.records, 0..1);
    assert_eq!(widths.columns, 0..4000);
    let narrow = grid.visible(key, 29..30, 3998..4001).expect("edge");
    assert_eq!(
        narrow
            .labels
            .iter()
            .map(ColumnLabel::preview)
            .collect::<Vec<_>>(),
        ["3999", "4000"]
    );
    assert_eq!(narrow.cells.len(), 2);
    assert_eq!(narrow.cells[1].value, "last");
    let large = grid
        .visible(key, 0..usize::MAX, 0..usize::MAX)
        .expect("bounded");
    assert_eq!(large.cells.len(), 30 * (MAX_CELLS / 30));
    let blanks = vec![b'\n'; 131072];
    let grid = synthetic(&blanks, COMMA).expect("exact limit");
    assert_eq!(grid.index().records(), 131072);
    assert_eq!(grid.index().state(), TableState::Complete);
    assert_eq!(
        grid.width_sample(grid.surface_key())
            .expect("width sample")
            .records,
        0..128
    );
    let last = grid
        .visible(grid.surface_key(), 131071..usize::MAX, 0..1)
        .expect("last");
    assert_eq!(last.cells[0].range, Some(131071..131071));
    let page = grid
        .visible(grid.surface_key(), 0..usize::MAX, 0..1)
        .expect("bounded");
    assert_eq!(page.cells.len(), MAX_CELLS);
}

#[test]
fn headers_keep_full_names_even_when_the_painted_line_is_identical_or_blank() {
    let prefix = "a".repeat(255);
    let input =
        format!("skip,\"A\r\n\"\"B\"\"\",\"\nC\",{prefix}🌊,{prefix}🌍,\"\"\nx,a,b,c,d,e,f");
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("safe");
    grid.set_header(true);
    let window = grid.visible(grid.surface_key(), 1..2, 1..7).expect("frame");
    let expected = [
        ("A\r\n\"B\"", "A", true),
        ("\nC", "", true),
        (&format!("{prefix}🌊"), prefix.as_str(), true),
        (&format!("{prefix}🌍"), prefix.as_str(), true),
        ("6", "6", false),
        ("7", "7", false),
    ];
    for (i, (name, preview, clipped)) in expected.into_iter().enumerate() {
        let label = &window.labels[i];
        assert_eq!(label.accessible_name(), name);
        assert_eq!(label.preview(), preview);
        assert_eq!(label.clipped(), clipped);
        assert_eq!(
            window
                .accessible_name(1, i + 1)
                .expect("cell name")
                .to_string(),
            format!("Record 2, column {name}")
        );
    }
    let row = grid
        .visible(grid.surface_key(), 0..1, 1..2)
        .expect("record one");
    assert_eq!(row.cells[0].value, "A\r\n\"B\"");
}

#[test]
fn table_names_distinguish_exact_counts_from_stopped_counts() {
    for (input, expected) in [
        ("", "Table, 0 records, 0 columns"),
        ("a", "Table, 1 record, 1 column"),
        ("a,b\nc,d", "Table, 2 records, 2 columns"),
        (
            "a\n\"",
            "Table, at least 1 record, 1 column. Unclosed quote on line 2",
        ),
        (
            "a,b\nc,d\n\"",
            "Table, at least 2 records, 2 columns. Unclosed quote on line 3",
        ),
    ] {
        let grid = synthetic(input.as_bytes(), COMMA).expect("safe");
        assert_eq!(grid.accessible_name(), expected);
    }
}
