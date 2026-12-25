use std::borrow::Cow;

use pell_format_tabular::{
    Dialect, End, Field, FieldError,
    Form::{Bare, Malformed, Quoted},
    MAX_FIELDS, Scanner, decoded_offset, fields, value,
};

const COMMA: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};

#[test]
fn absolute_fields_and_values_across_dialects() {
    let at = (1_u64 << 32) + 17;
    for &delimiter in b",;\t" {
        for &quote in b"\"'" {
            let d = Dialect {
                delimiter,
                quote: Some(quote),
            };
            let record: Vec<_> =
                b"a\"b,\"a\"b\"x,\"\",\"\"\"\",\"a,\r\n\rb\n\xff\",\"a\"\"b\"\"c\",,"
                    .iter()
                    .map(|&b| match b {
                        b',' => delimiter,
                        b'"' => quote,
                        _ => b,
                    })
                    .collect();
            let mut row = Vec::new();
            fields(&record, at, d, &mut row).expect("complete");
            assert_eq!(row.len(), 8);
            let expected: &[_] = &[
                (Bare, vec![b'a', quote, b'b']),
                (Malformed, vec![quote, b'a', quote, b'b', quote, b'x']),
                (Quoted, vec![]),
                (Quoted, vec![quote]),
                (
                    Quoted,
                    vec![b'a', delimiter, b'\r', b'\n', b'\r', b'b', b'\n', 0xff],
                ),
                (Quoted, vec![b'a', quote, b'b', quote, b'c']),
                (Bare, vec![]),
                (Bare, vec![]),
            ];
            for (i, (field, (form, bytes))) in row.iter().zip(expected).enumerate() {
                assert_eq!(field.form, *form);
                let decoded = value(&record, at, field, d).expect("valid");
                assert_eq!(decoded.as_ref(), bytes);
                assert_eq!(matches!(decoded, Cow::Owned(_)), matches!(i, 3 | 5));
            }
            assert_eq!(row[0].range, at..at + 3);
            assert_eq!(row[1].range, at + 4..at + 10);
            assert_eq!(row[7].range.start, at + record.len() as u64);
        }
    }
}

#[test]
fn bom_blank_short_and_final_records() {
    let bytes = b"\xef\xbb\xbf\"a\"b,\r\n\r\nlast";
    let mut scanner = Scanner::new(COMMA, 0);
    let mut records = Vec::new();
    assert_eq!(scanner.push(bytes, &mut records).consumed, bytes.len());
    assert_eq!(scanner.finish(&mut records), End::Complete);
    assert_eq!(records.len(), 3);
    let mut row = Vec::new();
    for (record, expected) in records.iter().zip([2, 1, 1]) {
        let body = &bytes[record.start as usize..record.end as usize];
        let previous = row.len();
        fields(body, record.start, COMMA, &mut row).expect("complete");
        assert_eq!(row.len() - previous, expected);
    }
    assert_eq!(row[0].range, 3..7);
    assert_eq!(row[0].form, Malformed);
    assert_eq!(
        value(&bytes[3..8], 3, &row[0], COMMA)
            .expect("raw")
            .as_ref(),
        b"\"a\"b"
    );
    assert_eq!(row[1].range, 8..8);
    assert_eq!(row[2].range, 10..10);
    assert_eq!(row[3].range, 12..16);
}

#[test]
fn literal_quotes_never_hide_separators() {
    for &delimiter in b",;\t" {
        let d = Dialect {
            delimiter,
            quote: None,
        };
        let body = [b'"', delimiter, b'"', b'"'];
        let mut row = Vec::new();
        fields(&body, 0, d, &mut row).expect("literal");
        assert_eq!(row.len(), 2);
        assert!(row.iter().all(|f| f.form == Bare));
        assert_eq!(
            value(&body, 0, &row[1], d).expect("literal").as_ref(),
            b"\"\""
        );
    }
}

#[test]
fn failed_appends_preserve_previous_fields() {
    let mut out = Vec::new();
    fields(&vec![b','; MAX_FIELDS - 1], 0, COMMA, &mut out).expect("at limit");
    assert_eq!(out.len(), MAX_FIELDS);
    fields(b"x,", u64::MAX - 2, COMMA, &mut out).expect("last offset");
    assert_eq!(out.last().expect("empty").range, u64::MAX..u64::MAX);
    let before = out.clone();
    for (input, at, error) in [
        (b"a,\"x".as_slice(), 0, FieldError::Unclosed),
        (b"a,b\rc", 0, FieldError::RecordEnding),
        (b"a,b\n", 0, FieldError::RecordEnding),
        (b"a,", u64::MAX - 1, FieldError::OffsetOverflow),
        (&vec![b','; MAX_FIELDS], 0, FieldError::TooManyFields),
    ] {
        assert_eq!(fields(input, at, COMMA, &mut out), Err(error));
        assert_eq!(out, before);
    }
}

#[test]
fn invalid_offsets_and_quotes_are_errors() {
    let at = 1_u64 << 33;
    for range in [at - 1..at, at + 1..at, at..at + 2, at..u64::MAX] {
        let field = Field { range, form: Bare };
        assert_eq!(
            value(b"x", at, &field, COMMA),
            Err(FieldError::InvalidRange)
        );
    }
    for raw in [b"".as_slice(), b"\"", b"x", b"\"a\"b\""] {
        let field = Field {
            range: at..at + raw.len() as u64,
            form: Quoted,
        };
        assert_eq!(
            value(raw, at, &field, COMMA),
            Err(FieldError::InvalidQuotes)
        );
    }
}

#[test]
fn decoded_offsets_count_complete_escapes_in_absolute_byte_coordinates() {
    let at = 1_u64 << 33;
    let record = "x,\"港\"\"b\",,tail".as_bytes();
    let mut row = Vec::new();
    fields(record, at, COMMA, &mut row).expect("complete");
    let offset =
        |column: usize, byte: u64| decoded_offset(record, at, &row[column], COMMA, at + byte);
    for (byte, decoded) in [(2, 0), (3, 0), (6, 3), (7, 3), (8, 4), (9, 5), (10, 5)] {
        assert_eq!(offset(1, byte), Ok(decoded));
    }
    assert_eq!(offset(1, 1), Err(FieldError::InvalidRange));
    assert_eq!(offset(1, 11), Err(FieldError::InvalidRange));
    assert_eq!(offset(2, 11), Ok(0));
    assert_eq!(offset(3, 14), Ok(2));
}
