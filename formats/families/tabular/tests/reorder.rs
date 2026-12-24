use pell_format_tabular::{Dialect, End, MAX_FIELDS, MAX_STEP_BYTES, MoveError, move_record};

const CSV: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};

#[test]
fn moves_both_ways_without_rewriting_fields_or_endings() {
    let file = b"\xef\xbb\xbfhead\r\n001,\xFF\n\"a\r\nb\",\"\"\rz\r\ntail";
    let moved = b"\xef\xbb\xbfhead\r\n\"a\r\nb\",\"\"\nz\r001,\xFF\r\ntail";
    for (before, after, from, to) in [(file, moved, 1, 3), (moved, file, 3, 1)] {
        let edit = move_record(before, CSV, from, to, || false)
            .expect("complete")
            .expect("change");
        assert_eq!(edit.range, 9..before.len() - 6);
        let mut result = before.to_vec();
        result.splice(edit.range, edit.replacement);
        assert_eq!(result, after.as_slice());
    }
}

#[test]
fn retains_bom_and_unterminated_last_position_with_quotes_as_text() {
    let dialect = Dialect {
        delimiter: b'\t',
        quote: None,
    };
    let edit = move_record(b"\xef\xbb\xbf\"a\tb\r\nd\nc", dialect, 2, 0, || false)
        .expect("complete")
        .expect("change");
    assert_eq!(edit.range, 3..12);
    assert_eq!(edit.replacement, b"c\r\n\"a\tb\nd");
}

#[test]
fn moves_blank_records_when_they_remain_distinct() {
    let edit = move_record(b"a\n\nb\n", CSV, 1, 2, || false)
        .expect("complete")
        .expect("change");
    assert_eq!(edit.range, 2..4);
    assert_eq!(edit.replacement, b"b\n");
}

#[test]
fn rejects_merged_endings_disappearing_final_record_and_new_bom() {
    for (file, from, to) in [
        (&b"a\rb\n\n"[..], 2, 1),
        (b"\nx", 0, 1),
        (b"x\n\xef\xbb\xbfy", 1, 0),
    ] {
        assert_eq!(
            move_record(file, CSV, from, to, || false),
            Err(MoveError::ChangedBoundaries)
        );
    }
}

#[test]
fn no_op_still_requires_valid_indices_and_a_complete_scan() {
    assert_eq!(move_record(b"a\nb", CSV, 1, 1, || false), Ok(None));
    assert_eq!(move_record(b"a\na", CSV, 0, 1, || false), Ok(None));
    for (from, to) in [(2, 2), (0, usize::MAX), (2, 0)] {
        assert_eq!(
            move_record(b"a\nb", CSV, from, to, || false),
            Err(MoveError::InvalidIndex)
        );
    }
    assert_eq!(
        move_record(b"", CSV, 0, 0, || false),
        Err(MoveError::InvalidIndex)
    );
    assert_eq!(
        move_record(b"a\nb\n\"", CSV, 0, 0, || false),
        Err(MoveError::Incomplete(End::Unclosed { start: 4 }))
    );
    assert!(matches!(
        move_record(&vec![b','; MAX_FIELDS], CSV, 0, 0, || false),
        Err(MoveError::Incomplete(End::Limit(_)))
    ));
    assert_eq!(
        move_record(
            b"a\nb",
            Dialect {
                delimiter: b'\n',
                ..CSV
            },
            0,
            1,
            || false
        ),
        Err(MoveError::InvalidDialect)
    );
}

#[test]
fn cancels_inside_a_large_record() {
    let mut file = vec![b'a'; MAX_STEP_BYTES * 3];
    file.extend_from_slice(b"\nb");
    let mut polls = 0;
    assert_eq!(
        move_record(&file, CSV, 0, 1, || {
            polls += 1;
            polls == 2
        }),
        Err(MoveError::Canceled)
    );
}
