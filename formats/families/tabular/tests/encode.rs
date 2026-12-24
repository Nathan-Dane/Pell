use pell_format_tabular::{
    Dialect, End, Field,
    Form::{Bare, Malformed, Quoted},
    MAX_FIELDS, MAX_STEP_BYTES, Record, Scanner, Unrepresentable, encode, fields, replace, value,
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

fn scan(file: &str, d: Dialect) -> Vec<Record> {
    let mut scanner = Scanner::new(d, 0);
    let mut records = Vec::new();
    for chunk in file.as_bytes().chunks(MAX_STEP_BYTES) {
        assert_eq!(scanner.push(chunk, &mut records).consumed, chunk.len());
    }
    assert_eq!(scanner.finish(&mut records), End::Complete);
    records
}

#[test]
fn unchanged_source_and_boundary_sensitive_values() {
    for (file, d, text, expected) in [
        ("a\"b", CSV, "a\"b", "a\"b"),
        ("\"a\"\"b\"", CSV, "a\"b", "\"a\"\"b\""),
        ("\n", LITERAL, "", ""),
        ("\u{feff}\r", CSV, "new", "new"),
        ("x,", LITERAL, "", ""),
        ("x", CSV, "\u{feff}x", "\"\u{feff}x\""),
        ("\u{feff}x", LITERAL, "\u{feff}x", "\u{feff}x"),
    ] {
        let r = scan(file, d)[0];
        let field = &row(
            &file.as_bytes()[r.start as usize..r.end as usize],
            r.start,
            d,
        )[0];
        assert_eq!(
            replace(file.as_bytes(), r, field, text, d).expect("valid"),
            expected
        );
    }
    for text in ["", "\u{feff}", "\u{feff}x"] {
        assert_eq!(
            replace(
                b"x",
                scan("x", LITERAL)[0],
                &row(b"x", 0, LITERAL)[0],
                text,
                LITERAL
            ),
            Err(Unrepresentable)
        );
    }
}

#[test]
fn clear_sole_field_preserves_every_record_and_ending() {
    for prefix in ["", "\u{feff}", "a\n", "a\r", "a\r\n"] {
        for suffix in ["", "\n", "\r", "\r\n", "\nb", "\rb", "\r\nb"] {
            for (body, d) in [("x", CSV), ("x", LITERAL), ("\"x\"", CSV)] {
                check(body, prefix, suffix, 0, "", d);
            }
        }
    }
}

fn whole(body: &[u8], field: &Field, text: &str, d: Dialect) -> Result<String, Unrepresentable> {
    let end = body.len() as u64;
    replace(
        body,
        Record {
            start: 0,
            end,
            next: end,
        },
        field,
        text,
        d,
    )
}

#[test]
fn invalid_record_boundaries_are_rejected() {
    let file = b"ax\r\ny";
    for (start, end, next) in [
        (1, 2, 4),
        (0, 2, 2),
        (0, 2, 3),
        (0, 2, 5),
        (3, 3, 4),
        (5, 5, 5),
        (4, 3, 4),
        (4, 5, 4),
        (4, 5, u64::MAX),
        (u64::MAX, 5, 5),
    ] {
        let field = Field {
            range: start..end,
            form: Bare,
        };
        assert_eq!(
            replace(file, Record { start, end, next }, &field, "", CSV),
            Err(Unrepresentable)
        );
    }
}

#[test]
fn invalid_targets_fail_even_for_apparent_no_ops() {
    let first = Field {
        range: 0..1,
        form: Bare,
    };
    for range in [
        1..3,
        0..0,
        0..2,
        0..3,
        1..2,
        std::ops::Range { start: 1, end: 0 },
        4..4,
        0..u64::MAX,
    ] {
        assert_eq!(
            whole(b"x,y", &Field { range, form: Bare }, "x", CSV),
            Err(Unrepresentable)
        );
    }
    for body in [b"x,\"".as_slice(), b"x\r", b"x\ny", b"\xff", b"\"x\""] {
        assert_eq!(whole(body, &first, "x", CSV), Err(Unrepresentable));
    }
    let body = b"\"x\"z,y";
    let malformed = &row(body, 0, CSV)[0];
    assert_eq!(whole(body, malformed, "\"x\"z", CSV), Err(Unrepresentable));
    assert_eq!(
        whole(
            body,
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
        whole(bom, &row(bom, 0, CSV)[0], "x", CSV),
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
        assert_eq!(whole(b"x", &first, "x", d), Err(Unrepresentable));
        assert_eq!(encode("x", Bare, d), Err(Unrepresentable));
    }
    let mut too_many = vec![b','; MAX_FIELDS + 1];
    too_many[0] = b'x';
    assert_eq!(whole(&too_many, &first, "x", CSV), Err(Unrepresentable));
    too_many.pop();
    assert_eq!(whole(&too_many, &first, "xx", CSV), Ok("xx".into()));
}

// Apply only the returned field and independently rediscover the row from file bytes.
fn check(body: &str, prefix: &str, suffix: &str, index: usize, text: &str, d: Dialect) {
    let at = prefix.len() as u64;
    let original = row(body.as_bytes(), at, d);
    let field = &original[index];
    let before = format!("{prefix}{body}{suffix}");
    let records = scan(&before, d);
    let position = records
        .iter()
        .position(|r| r.start == at)
        .expect("target row");
    let result = replace(before.as_bytes(), records[position], field, text, d);
    let needs_quotes = text
        .bytes()
        .any(|b| b == d.delimiter || matches!(b, b'\r' | b'\n'))
        || (original.len() == 1
            && text.is_empty()
            && scan(&format!("{prefix}{suffix}"), d).len() != records.len())
        || (field.range.start == 0 && text.starts_with('\u{feff}'));
    if field.form == Malformed || (d.quote.is_none() && needs_quotes) {
        assert_eq!(result, Err(Unrepresentable));
        return;
    }
    let encoded = result.expect("representable");
    let start = field.range.start as usize;
    let end = field.range.end as usize;
    let mut after = before.clone();
    after.replace_range(start..end, &encoded);
    let updated = scan(&after, d);
    assert_eq!(updated.len(), records.len());
    for (old, new) in records.iter().zip(&updated) {
        assert_eq!(
            &before[old.end as usize..old.next as usize],
            &after[new.end as usize..new.next as usize]
        );
        if old.start != at {
            assert_eq!(
                &before[old.start as usize..old.end as usize],
                &after[new.start as usize..new.end as usize]
            );
        }
    }
    let record = updated[position];
    assert_eq!(record.start, at);
    assert_eq!(&after[record.end as usize..], suffix);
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
                let prefix = ["", "\u{feff}", "a\r", "a\n"][next() % 4];
                let suffix = ["", "\r", "\nb", "\r\nb"][next() % 4];
                check("x", prefix, suffix, 0, text, d);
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
