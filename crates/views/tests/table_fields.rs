use pell_views::presentation::gallery_table::{COMMA, synthetic};

#[test]
fn raw_field_bytes_round_trip_in_file_order() {
    let bytes = "\u{feff}a,\"Ø\"\"x\r\ny\",z\r\nb,\r\n,\"\"".as_bytes();
    let grid = synthetic(bytes, COMMA).expect("safe text");
    let index = grid.index();
    let window = grid.visible(grid.surface_key(), 0..3, 0..3).expect("frame");
    let ranges = [
        [Some(3..4), Some(5..15), Some(16..17)],
        [Some(19..20), Some(21..21), None],
        [Some(23..23), Some(24..26), None],
    ];
    let mut expected = vec![None; bytes.len()];
    for (record, row) in ranges.into_iter().enumerate() {
        for (column, range) in row.into_iter().enumerate() {
            assert_eq!(index.field_range(record, column), Ok(range.clone()));
            assert_eq!(window.cell(record, column).expect("cell").range, range);
            if let Some(range) = range {
                for byte in range.clone() {
                    expected[byte as usize] = Some((record, column, range.clone()));
                }
            }
        }
    }
    for (byte, field) in expected.into_iter().enumerate() {
        assert_eq!(index.field_at(byte as u64), Ok(field), "byte {byte}");
    }
    assert_eq!(index.field_at(bytes.len() as u64), Ok(None));
    assert_eq!(index.field_at(u64::MAX), Ok(None));
    assert_eq!(index.field_range(usize::MAX, 0), Ok(None));
    assert_eq!(index.field_range(0, usize::MAX), Ok(None));
}

#[test]
fn incomplete_tail_has_no_fields_even_before_the_unclosed_quote() {
    let bytes = b"x,y\r\nz,\"unfinished";
    let grid = synthetic(bytes, COMMA).expect("safe text");
    let index = grid.index();
    assert_eq!(index.field_at(2), Ok(Some((0, 1, 2..3))));
    assert_eq!(index.field_range(1, 0), Ok(None));
    for byte in 5..bytes.len() {
        assert_eq!(index.field_at(byte as u64), Ok(None));
    }
}
