use pell_format_core::Format;
use pell_format_tabular::{
    Delimited, Dialect,
    Evidence::{Confident, Weak},
    MAX_FIELDS,
    Weakness::*,
    sample,
};

const DEFAULT: Delimited = Delimited {
    format: Format {
        id: "example",
        extensions: &[],
    },
    delimiter: b',',
    quote: Some(b'"'),
    alternates: b";",
};
const TAB: Delimited = Delimited {
    delimiter: b'\t',
    alternates: &[],
    ..DEFAULT
};
const PROBE: usize = 64 * 1024;

fn quoted(delimiter: u8) -> Dialect {
    Dialect {
        delimiter,
        quote: Some(b'"'),
    }
}

#[test]
fn only_consistent_alternatives_without_primary_separators_win() {
    let comma = Confident(quoted(b','));
    let semi = Confident(quoted(b';'));
    for (input, expected) in [
        ("", Weak(Empty)),
        ("\u{feff}", Weak(Empty)),
        ("a\nb", Weak(OneField)),
        ("a\tb\n1\t2", Weak(OneField)),
        ("a,b", comma),
        ("a,b\n1\n2,3,4", comma),
        ("a,b;c\n1,2", comma),
        ("a;b\n1;2", semi),
        ("a;b", Weak(OneField)),
        ("a;b\n1;\"open", Weak(Unclosed)),
        ("a,b;c", Weak(Ambiguous)),
        ("a;b\n1;2;3", Weak(OneField)),
        ("a;b\n1,5;2,5", Weak(Ambiguous)),
        ("1,5;2,5\n3,5;4,5", Weak(Ambiguous)),
        ("a,b;c\n1,2;3", Weak(Ambiguous)),
        ("\u{feff}\"a,b\";c\r\"d,e\";f", semi),
        ("\"a;b\n\"\"c\";d\r\n1;2", semi),
        ("\"a;b\",c\n\"d;e\",f", comma),
        ("a,b\n1,\"open", Weak(Unclosed)),
    ] {
        assert_eq!(
            sample(input.as_bytes(), true, &DEFAULT),
            expected,
            "{input:?}"
        );
    }
}

#[test]
fn preferences_change_only_the_interpretation() {
    let input = b"a\tb\n1\t\"open";
    assert_eq!(sample(input, true, &TAB), Weak(Unclosed));
    let literal = Delimited { quote: None, ..TAB };
    assert_eq!(
        sample(input, true, &literal),
        Confident(Dialect {
            delimiter: b'\t',
            quote: None
        })
    );
    assert_eq!(sample(b"a,b\n1,2", true, &TAB), Weak(OneField));
    let explicit = Delimited {
        delimiter: b';',
        alternates: &[],
        ..DEFAULT
    };
    assert_eq!(
        sample(b"a;b\n1,5;2,5", true, &explicit),
        Confident(quoted(b';'))
    );
}

#[test]
fn only_verified_eof_publishes_the_final_record() {
    for input in [b"a,b\n1,2".as_slice(), b"a,b\n1,2\r", b"a,b\n\"1\",2"] {
        assert_eq!(sample(input, false, &DEFAULT), Weak(TooFewRecords));
        assert_eq!(sample(input, true, &DEFAULT), Confident(quoted(b',')));
    }
    assert_eq!(sample(b"a,b\n", false, &DEFAULT), Weak(TooFewRecords));
    assert_eq!(
        sample(b"a;b\n1;2\n3,4;", false, &DEFAULT),
        Confident(quoted(b';'))
    );
    assert_eq!(
        sample(b"a,b\n1,2\n\"", false, &DEFAULT),
        Confident(quoted(b','))
    );
}

#[test]
fn split_quotes_crlf_and_utf8_do_not_end_records_early() {
    for defaults in [&DEFAULT, &TAB] {
        let sep = defaults.delimiter;
        for edge in [8191, 8192, 8193] {
            let mut input = vec![b'"'];
            input.resize(edge, b'x');
            input.extend_from_slice(b"\"\"\n");
            input.resize(edge + 8192, b'x');
            input.extend_from_slice("ø\"".as_bytes());
            input.push(sep);
            input.resize(edge + 16384, b'x');
            input.extend_from_slice(b"\r\n1");
            assert_eq!(sample(&input, false, defaults), Weak(TooFewRecords));
            input.extend_from_slice(&[sep, b'2', b'\n']);
            input.resize(PROBE - 1, b'x');
            input.extend_from_slice(b"\xc3\xb8");
            assert_eq!(
                sample(&input[..PROBE], false, defaults),
                Confident(quoted(sep))
            );
            assert_eq!(sample(&input, false, defaults), Confident(quoted(sep)));
        }
    }
}

#[test]
fn complete_tail_validates_the_selected_dialect_without_voting() {
    let mut input = b"a;b\n1;2\n".to_vec();
    input.resize(PROBE - 1, b'x');
    input.extend_from_slice(b";\"a,b\n");
    assert_eq!(sample(&input, false, &DEFAULT), Confident(quoted(b';')));
    assert_eq!(sample(&input, true, &DEFAULT), Weak(Unclosed));
    input.push(b'"');
    assert_eq!(sample(&input, true, &DEFAULT), Confident(quoted(b';')));

    let mut long = vec![b'x'; PROBE];
    long.extend_from_slice(b",y\n1,2\n");
    assert_eq!(sample(&long, true, &DEFAULT), Weak(TooFewRecords));
}

#[test]
fn field_limits_apply_even_to_an_unfinished_record() {
    let mut input = b"a,b\n1,2\n".to_vec();
    input.extend(std::iter::repeat_n(b',', MAX_FIELDS - 1));
    assert_eq!(sample(&input, true, &DEFAULT), Confident(quoted(b',')));
    input.push(b',');
    assert_eq!(sample(&input, false, &DEFAULT), Weak(Limit));
    input.splice(8..8, std::iter::repeat_n(b'x', PROBE));
    assert_eq!(sample(&input, false, &DEFAULT), Confident(quoted(b',')));
    assert_eq!(sample(&input, true, &DEFAULT), Weak(Limit));
}
