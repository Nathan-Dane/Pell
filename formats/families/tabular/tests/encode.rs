use pell_format_tabular::{
    Dialect, End, Field,
    Form::{Bare, Malformed, Quoted},
    MAX_FIELDS, MAX_STEP_BYTES, Scanner, Unrepresentable, encode, fields, replace, value,
};

const CSV: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};
const LITERAL: Dialect = Dialect { quote: None, ..CSV };

fn row(body: &[u8], at: u64, d: Dialect) -> Vec<Field> {
    let mut result = Vec::new();
    fields(body, at, d, &mut result).expect("complete body");
    result
}

#[test]
fn quote_any_position_or_write_literally() {
    for (text, expected) in [
        ("a\"b", "\"a\"\"b\""),
        ("\"a", "\"\"\"a\""),
        ("a\"", "\"a\"\"\""),
        ("\"\"", "\"\"\"\"\"\""),
    ] {
        assert_eq!(encode(text, Bare, CSV).expect("quoted"), expected);
        assert_eq!(encode(text, Bare, LITERAL).expect("literal"), text);
    }
    for text in [",", "\r", "\n", "\r\n"] {
        assert_eq!(
            encode(text, Bare, CSV).expect("quoted"),
            format!("\"{text}\"")
        );
        assert_eq!(encode(text, Bare, LITERAL), Err(Unrepresentable));
    }
    assert_eq!(encode(" x\t", Bare, CSV).expect("bare"), " x\t");
    assert_eq!(encode("x", Quoted, CSV).expect("quoted"), "\"x\"");
    assert_eq!(encode("x", Quoted, LITERAL), Err(Unrepresentable));
    assert_eq!(encode("x", Malformed, CSV), Err(Unrepresentable));
}

#[test]
fn unchanged_source_and_boundary_sensitive_values() {
    for (body, at, d, text, expected) in [
        ("a\"b", 0, CSV, "a\"b", "a\"b"),
        ("\"a\"\"b\"", 7, CSV, "a\"b", "\"a\"\"b\""),
        ("", 0, LITERAL, "", ""),
        ("", 3, CSV, "new", "new"),
        ("x", 0, CSV, "", "\"\""),
        ("x", 3, CSV, "", "\"\""),
        ("x,", 0, LITERAL, "", ""),
        ("x", 0, CSV, "\u{feff}x", "\"\u{feff}x\""),
        ("x", 3, LITERAL, "\u{feff}x", "\u{feff}x"),
    ] {
        let field = &row(body.as_bytes(), at, d)[0];
        assert_eq!(
            replace(body.as_bytes(), at, field, text, d).expect("valid"),
            expected
        );
    }
    for text in ["", "\u{feff}", "\u{feff}x"] {
        assert_eq!(
            replace(b"x", 0, &row(b"x", 0, LITERAL)[0], text, LITERAL),
            Err(Unrepresentable)
        );
    }
}

#[test]
fn invalid_targets_fail_even_for_apparent_no_ops() {
    let first = Field {
        range: 8..9,
        form: Bare,
    };
    for range in [
        7..9,
        8..8,
        8..10,
        8..11,
        9..10,
        std::ops::Range { start: 9, end: 8 },
        12..12,
        8..u64::MAX,
    ] {
        assert_eq!(
            replace(b"x,y", 8, &Field { range, form: Bare }, "x", CSV),
            Err(Unrepresentable)
        );
    }
    for body in [b"x,\"".as_slice(), b"x\r", b"x\ny", b"\xff", b"\"x\""] {
        assert_eq!(replace(body, 8, &first, "x", CSV), Err(Unrepresentable));
    }
    let body = b"\"x\"z,y";
    let malformed = &row(body, 8, CSV)[0];
    assert_eq!(
        replace(body, 8, malformed, "\"x\"z", CSV),
        Err(Unrepresentable)
    );
    assert_eq!(
        replace(
            body,
            8,
            &Field {
                form: Bare,
                ..malformed.clone()
            },
            "x",
            CSV
        ),
        Err(Unrepresentable)
    );
    let bom = b"\xef\xbb\xbfx";
    assert_eq!(
        replace(bom, 0, &row(bom, 0, CSV)[0], "x", CSV),
        Err(Unrepresentable)
    );
    for (delimiter, quote) in [
        (b',', Some(b',')),
        (b'\n', None),
        (255, None),
        (b',', Some(255)),
        (b',', Some(b'\r')),
    ] {
        let d = Dialect { delimiter, quote };
        assert_eq!(replace(b"x", 8, &first, "x", d), Err(Unrepresentable));
        assert_eq!(encode("x", Bare, d), Err(Unrepresentable));
    }
    let at = u64::MAX - 1;
    let last = &row(b"x", at, CSV)[0];
    assert_eq!(replace(b"x", at, last, "xx", CSV), Err(Unrepresentable));
    assert_eq!(replace(b"x,", at, last, "x", CSV), Err(Unrepresentable));
    let mut too_many = vec![b','; MAX_FIELDS + 1];
    too_many[0] = b'x';
    assert_eq!(
        replace(&too_many, 8, &first, "x", CSV),
        Err(Unrepresentable)
    );
    too_many.pop();
    assert_eq!(replace(&too_many, 8, &first, "xx", CSV), Ok("xx".into()));
}

// Apply only the returned field and independently rediscover the row from file bytes.
fn check(body: &str, prefix: &str, ending: &str, index: usize, text: &str, d: Dialect) {
    let at = prefix.len() as u64;
    let original = row(body.as_bytes(), at, d);
    let field = &original[index];
    let result = replace(body.as_bytes(), at, field, text, d);
    let needs_quotes = text
        .bytes()
        .any(|b| b == d.delimiter || matches!(b, b'\r' | b'\n'))
        || (original.len() == 1 && text.is_empty() && !body.is_empty())
        || (field.range.start == 0 && text.starts_with('\u{feff}'));
    if field.form == Malformed || (d.quote.is_none() && needs_quotes) {
        assert_eq!(result, Err(Unrepresentable));
        return;
    }
    let encoded = result.expect("representable");
    let before = format!("{prefix}{body}{ending}");
    let start = field.range.start as usize;
    let end = field.range.end as usize;
    let mut after = before.clone();
    after.replace_range(start..end, &encoded);
    let mut scanner = Scanner::new(d, 0);
    let mut records = Vec::new();
    for chunk in after.as_bytes().chunks(MAX_STEP_BYTES) {
        assert_eq!(scanner.push(chunk, &mut records).consumed, chunk.len());
    }
    assert_eq!(scanner.finish(&mut records), End::Complete);
    assert_eq!(records.len(), 1);
    let record = records[0];
    assert_eq!(record.start, at);
    assert_eq!(&after[record.end as usize..], ending);
    let bytes = &after.as_bytes()[prefix.len()..record.end as usize];
    let parsed = row(bytes, at, d);
    assert_eq!(parsed.len(), original.len());
    let target = &parsed[index];
    assert_ne!(target.form, Malformed);
    assert_eq!(
        value(bytes, at, target, d).expect("decoded").as_ref(),
        text.as_bytes()
    );
    assert_eq!(&after[..target.range.start as usize], &before[..start]);
    assert_eq!(&after[target.range.end as usize..], &before[end..]);
    if field.form == Quoted || needs_quotes || d.quote.is_some_and(|q| text.as_bytes().contains(&q))
    {
        assert_eq!(target.form, Quoted);
    } else {
        assert_eq!(target.form, Bare);
    }
}

#[test]
fn short_combinations_and_seeded_values_round_trip_across_dialects() {
    let alphabet = [
        "", "a", ",", ";", "\t", "'", "\"", "\r", "\n", "\u{feff}", "ø", "🌊", "\0",
    ];
    let mut seed = 0x7b23_4931_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    for &delimiter in b",;\t" {
        for quote in [Some(b'"'), Some(b'\''), None] {
            let d = Dialect { delimiter, quote };
            let sep = char::from(delimiter);
            let q = char::from(quote.unwrap_or(b'"'));
            let body = format!("x{sep}{q}a{q}{q}b{q}{sep}{q}c{q}z{sep}");
            let samples: Vec<String> = (0..256)
                .map(|_| {
                    (0..next() % 128)
                        .map(|_| alphabet[next() % alphabet.len()])
                        .collect()
                })
                .collect();
            let mut exercise = |text: &str| {
                check("x", "", "", 0, text, d);
                for index in 0..4 {
                    let prefix = ["", "\u{feff}"][next() % 2];
                    let ending = ["", "\r", "\n", "\r\n"][next() % 4];
                    check(&body, prefix, ending, index, text, d);
                }
            };
            for sample in samples {
                exercise(&sample);
            }
            exercise(&"ø".repeat(MAX_STEP_BYTES));
            for a in alphabet {
                for b in alphabet {
                    for c in alphabet {
                        exercise(&format!("{a}{b}{c}"));
                    }
                }
            }
        }
    }
}
