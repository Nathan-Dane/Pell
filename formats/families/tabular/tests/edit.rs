use pell_format_tabular::{Dialect, MAX_FIELDS, MoveError, TableEdit::*, edit_table};

const CSV: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};
const TSV: Dialect = Dialect {
    delimiter: b'\t',
    ..CSV
};

fn edited(
    input: &str,
    dialect: Dialect,
    cell: (usize, usize),
    edit: pell_format_tabular::TableEdit,
) -> String {
    let plan = edit_table(input.as_bytes(), dialect, cell, &edit, || false)
        .expect("valid")
        .expect("change");
    let mut output = input.to_owned();
    output.replace_range(plan.range, str::from_utf8(&plan.replacement).expect("text"));
    output
}

#[test]
fn replace_retains_quotes_and_only_pads_the_edited_row() {
    let input = "\u{feff}a\tb\tc\r\n\"x\r\ny\"\tz\rs\nend";
    assert_eq!(
        edited(input, TSV, (1, 0), Replace("plain".into())),
        input.replace("\"x\r\ny\"", "\"plain\"")
    );
    assert_eq!(
        edited(input, TSV, (2, 2), Replace("a\t\"b\nc".into())),
        input.replace("s\n", "s\t\t\"a\t\"\"b\nc\"\n")
    );
    assert_eq!(
        edited(input, TSV, (3, 1), Replace(String::new())),
        format!("{input}\t")
    );
    assert_eq!(
        edit_table(
            input.as_bytes(),
            TSV,
            (1, 0),
            &Replace("x\r\ny".into()),
            || false
        ),
        Ok(None)
    );
}

#[test]
fn column_only_extends_the_widest_records_and_preserves_every_ending() {
    let input = "\u{feff}short\r\na,b,\r\"x\ny\",z\n,,\r\nend";
    assert_eq!(
        edited(input, CSV, (0, 0), AppendColumn),
        "\u{feff}short\r\na,b,,\r\"x\ny\",z\n,,,\r\nend"
    );
    assert_eq!(
        edited("a\tb\n\n1\t2", TSV, (0, 0), AppendColumn),
        "a\tb\t\n\n1\t2\t"
    );
}

#[test]
fn row_reuses_the_last_record_separator_and_preserves_termination() {
    for ending in ["\r\n", "\n", "\r"] {
        for trailing in ["", ending] {
            let input = format!("a,b,c{ending}\"x\ny\"{trailing}");
            assert_eq!(
                edited(&input, CSV, (0, 0), AppendRow),
                format!("a,b,c{ending}\"x\ny\"{ending},,{trailing}")
            );
            let single = format!("a{ending}b{trailing}");
            assert_eq!(
                edited(&single, TSV, (0, 0), AppendRow),
                format!("a{ending}b{ending}\"\"{trailing}")
            );
        }
    }
}

#[test]
fn edits_refuse_bad_targets_incomplete_input_and_field_overflow() {
    assert_eq!(
        edit_table(b"a,b", CSV, (0, 2), &Replace("x".into()), || false),
        Err(MoveError::InvalidIndex)
    );
    assert_eq!(
        edit_table(b"\"x\"y,b", CSV, (0, 0), &Replace("x".into()), || false),
        Err(MoveError::ChangedBoundaries)
    );
    assert!(matches!(
        edit_table(b"a,\"b", CSV, (0, 0), &AppendRow, || false),
        Err(MoveError::Incomplete(_))
    ));
    assert_eq!(
        edit_table(
            &vec![b','; MAX_FIELDS - 1],
            CSV,
            (0, 0),
            &AppendColumn,
            || false
        ),
        Err(MoveError::ChangedBoundaries)
    );
    assert_eq!(
        edit_table(b"a,b", CSV, (0, 0), &AppendColumn, || true),
        Err(MoveError::Canceled)
    );
}

#[test]
fn structural_rows_keep_mixed_endings_and_refuse_changed_neighbors() {
    let input = "\u{feff}a,b\r\n\"x\ny\",z\rlast";
    for (anchor, after) in [(0, true), (1, false)] {
        assert_eq!(
            edited(input, CSV, (0, 0), InsertRow { anchor, after }),
            "\u{feff}a,b\r\n,\r\n\"x\ny\",z\rlast"
        );
    }
    assert_eq!(
        edited(input, CSV, (0, 0), DeleteRow(2)),
        "\u{feff}a,b\r\n\"x\ny\",z"
    );
    assert_eq!(
        edited(input, CSV, (0, 0), DeleteRow(0)),
        "\u{feff}\"x\ny\",z\rlast"
    );
    for (text, edit) in [
        ("a\rb\n\nc", DeleteRow(1)),
        ("a\n\u{feff}b", DeleteRow(0)),
        ("a,\u{feff}b", DeleteColumn(0)),
        ("\na", DeleteRow(1)),
    ] {
        assert_eq!(
            edit_table(text.as_bytes(), CSV, (0, 0), &edit, || false),
            Err(MoveError::ChangedBoundaries)
        );
    }
}

#[test]
fn structural_columns_keep_sparse_records_and_quote_empty_bodies() {
    let input = "a,b,c\r\n\"x,y\",z\rs\n,";
    assert_eq!(
        edited(input, CSV, (0, 0), InsertColumn(1)),
        "a,,b,c\r\n\"x,y\",,z\rs\n,,"
    );
    assert_eq!(
        edited(input, CSV, (0, 0), InsertColumn(3)),
        edited(input, CSV, (0, 0), AppendColumn)
    );
    assert_eq!(
        edited(input, CSV, (0, 0), DeleteColumn(0)),
        "b,c\r\nz\r\"\"\n\"\""
    );
    assert_eq!(
        edited(input, CSV, (0, 0), DeleteColumn(1)),
        "a,c\r\n\"x,y\"\rs\n\"\""
    );
    for edit in [
        InsertColumn(2),
        DeleteColumn(0),
        InsertRow {
            anchor: usize::MAX,
            after: true,
        },
        DeleteRow(0),
    ] {
        assert_eq!(
            edit_table(b"a", CSV, (0, 0), &edit, || false),
            Err(MoveError::InvalidIndex)
        );
    }
}

fn bulk_values(cells: &[(usize, usize, &str)]) -> pell_format_tabular::TableEdit {
    ReplaceCells(
        cells
            .iter()
            .map(|&(record, column, text)| pell_format_tabular::CellValue {
                record,
                column,
                text: text.to_owned(),
            })
            .collect(),
    )
}

#[test]
fn range_edit_preserves_sparse_rows_spelling_and_boundaries() {
    let source = "a,b,c,d\rx\ny\rz";
    let change = bulk_values(&[
        (0, 0, "\u{feff}x"),
        (1, 0, ""),
        (2, 1, ""),
        (2, 2, "q,\"r"),
        (2, 3, "t"),
        (3, 0, ""),
    ]);
    assert_eq!(
        edited(source, CSV, (1, 0), change),
        "\"\u{feff}x\",b,c,d\r\"\"\ny,,\"q,\"\"r\",t\r\"\""
    );
    let same = bulk_values(&[(0, 1, "b"), (1, 2, "")]);
    assert_eq!(
        edit_table(source.as_bytes(), CSV, (0, 0), &same, || false),
        Ok(None)
    );
    let input = "\u{feff}\"a\"\tb\r\n1\t2\n3\t4";
    let change = bulk_values(&[(0, 0, "abc"), (1, 1, "x\t\"y\n"), (2, 0, "")]);
    assert_eq!(
        edited(input, TSV, (0, 0), change),
        "\u{feff}\"abc\"\tb\r\n1\t\"x\t\"\"y\n\"\n\t4"
    );
}

#[test]
fn range_edit_refuses_invalid_or_unrepresentable_batches() {
    for cell in [(0, 0, "b"), (0, 2, "c"), (2, 0, "d")] {
        assert_eq!(
            edit_table(
                b"a,b\nc,d",
                CSV,
                (0, 0),
                &bulk_values(&[(0, 0, "ok"), cell]),
                || false
            ),
            Err(MoveError::InvalidIndex)
        );
    }
    let change = bulk_values(&[(0, 0, "ok"), (1, 1, "bad,value")]);
    assert_eq!(
        edit_table(
            b"a,b\nc,d",
            Dialect { quote: None, ..CSV },
            (0, 0),
            &change,
            || false
        ),
        Err(MoveError::ChangedBoundaries)
    );
    assert_eq!(
        edit_table(b"a,b\nc,\"d\"x", CSV, (0, 0), &change, || false),
        Err(MoveError::ChangedBoundaries)
    );
    assert_eq!(
        edit_table(b"a,b\nc,d", CSV, (0, 0), &change, || true),
        Err(MoveError::Canceled)
    );
}

#[test]
fn range_edit_tsv_quotes_endings_and_malformed_input() {
    use pell_format_tabular::parse_tsv;
    assert_eq!(
        parse_tsv("\u{feff}a\t\"b\t\"\"c\r\nd\"\r\n\t\re\n").expect("grid"),
        vec![vec!["\u{feff}a", "b\t\"c\r\nd"], vec!["", ""], vec!["e"]]
    );
    for s in ["", "\n", "\r", "\r\n", "\"\""] {
        assert_eq!(parse_tsv(s).expect("scalar"), vec![vec![""]]);
    }
    for s in ["\"unfinished", "\"closed\"tail", "ok\t\"a\n"] {
        assert!(parse_tsv(s).is_err());
    }
}
