use pell_format_tabular::{
    Dialect, End, Form, Limit, MAX_FIELDS, MAX_STEP_BYTES, Record, Scanner, Step, fields, value,
};

const COMMA: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};
const BOM: &[u8] = b"\xef\xbb\xbf";

fn dialects() -> impl Iterator<Item = Dialect> {
    b",;\t"
        .iter()
        .copied()
        .flat_map(|delimiter| [Some(b'"'), None].map(move |quote| Dialect { delimiter, quote }))
}

// Whole-input oracle. Skip each quoted span by looking ahead for quote pairs,
// then search for the next separator, including through any malformed suffix.
fn read(bytes: &[u8], d: Dialect) -> (Vec<Record>, End) {
    let mut records = Vec::new();
    let mut i = if bytes.starts_with(BOM) { BOM.len() } else { 0 };
    while i < bytes.len() {
        let start = i as u64;
        let mut count = 0;
        loop {
            count += 1;
            if count > 4096 {
                return (records, End::Limit(Limit::Fields { start }));
            }
            if let Some(q) = d.quote.filter(|q| bytes.get(i) == Some(q)) {
                i += 1;
                loop {
                    let Some(skip) = bytes[i..].iter().position(|&b| b == q) else {
                        return (records, End::Unclosed { start });
                    };
                    i += skip + 1;
                    if bytes.get(i) != Some(&q) {
                        break;
                    }
                    i += 1;
                }
            }
            i += bytes[i..]
                .iter()
                .take_while(|&&b| ![d.delimiter, b'\r', b'\n'].contains(&b))
                .count();
            if bytes.get(i) != Some(&d.delimiter) {
                break;
            }
            i += 1;
        }
        let end = i as u64;
        i += match &bytes[i..] {
            [b'\r', b'\n', ..] => 2,
            [] => 0,
            _ => 1,
        };
        records.push(Record {
            start,
            end,
            next: i as u64,
        });
    }
    (records, End::Complete)
}

fn compare<'a>(
    chunks: impl IntoIterator<Item = &'a [u8]>,
    d: Dialect,
    expected: &(Vec<Record>, End),
) {
    let mut scanner = Scanner::new(d, 0);
    let mut records = Vec::new();
    'input: for mut bytes in chunks {
        loop {
            let step = scanner.push(bytes, &mut records);
            assert!(step.consumed <= MAX_STEP_BYTES);
            if let Some(limit) = step.limit {
                assert_eq!(expected.1, End::Limit(limit));
                break 'input;
            }
            assert_eq!(step.consumed, bytes.len().min(MAX_STEP_BYTES));
            bytes = &bytes[step.consumed..];
            if bytes.is_empty() {
                break;
            }
        }
    }
    let end = scanner.finish(&mut records);
    assert_eq!(&(records, end), expected, "{d:?}");
}

fn check_coverage(bytes: &[u8], d: Dialect, (records, end): &(Vec<Record>, End)) {
    let mut rebuilt = bytes[..if bytes.starts_with(BOM) { 3 } else { 0 }].to_vec();
    for &Record { start, end, next } in records {
        assert_eq!(start as usize, rebuilt.len());
        let body = &bytes[start as usize..end as usize];
        let mut row = Vec::new();
        fields(body, start, d, &mut row).expect("complete record");
        assert!(!row.is_empty());
        for (i, field) in row.iter().enumerate() {
            if i != 0 {
                rebuilt.push(d.delimiter);
            }
            assert_eq!(field.range.start, rebuilt.len() as u64);
            let decoded = value(body, start, field, d).expect("field in record");
            if field.form == Form::Quoted {
                let quote = d.quote.expect("quoted dialect");
                rebuilt.push(quote);
                for &byte in decoded.iter() {
                    if byte == quote {
                        rebuilt.push(quote);
                    }
                    rebuilt.push(byte);
                }
                rebuilt.push(quote);
            } else {
                rebuilt.extend_from_slice(&decoded);
            }
            assert_eq!(field.range.end, rebuilt.len() as u64);
        }
        assert_eq!(end, rebuilt.len() as u64);
        rebuilt.extend_from_slice(&bytes[end as usize..next as usize]);
    }
    let stop = match *end {
        End::Complete => bytes.len(),
        End::Unclosed { start } | End::Limit(Limit::Fields { start }) => start as usize,
        End::Limit(Limit::Offset { .. }) => panic!("fixture fits in memory"),
    };
    assert_eq!(rebuilt.len(), stop);
    rebuilt.extend_from_slice(&bytes[stop..]);
    assert_eq!(rebuilt, bytes);
}

#[test]
fn every_partition_of_short_inputs() {
    let fixtures: &[&[u8]] = &[
        b"",
        b"\n",
        b"\r\r\n\n",
        b"a,,",
        b"a,b\r\nc\n",
        b"\"\"",
        b"\"\"\"\"",
        b"\"a\"\"b\r\nc\"",
        b"a\"b\nc",
        b"\"a\"b\"\nc",
        b"a\nb,\"c\n",
        b"\"a\"\"",
        b";\"a\nb\";",
        b"\t\"a\rb\"\t",
        BOM,
        b"\xef\xbb",
        b"\xef\"\n",
        b"\xef\xbb\xbf\"a\nb\"",
        b"\n\xef\xbb\xbf\"\n",
        "ø,🦀\r\n".as_bytes(),
        b"\0,\xff\r",
    ];
    for &bytes in fixtures {
        for d in dialects() {
            let expected = read(bytes, d);
            check_coverage(bytes, d, &expected);
            for mask in 0..1usize << bytes.len().saturating_sub(1) {
                let mut index = 0;
                let chunks = bytes.split_inclusive(|_| {
                    index += 1;
                    mask & (1 << (index - 1)) != 0
                });
                compare(chunks, d, &expected);
            }
            for i in 0..=bytes.len() {
                compare([&bytes[..i], &[], &bytes[i..]], d, &expected);
            }
        }
    }
}

#[test]
fn long_input_matches_at_every_chunk_size_through_4096() {
    let mut bytes = b"\"".to_vec();
    for edge in [b"\"\"".as_slice(), b"\xc3\xb8", b"\"x", b"\r\n"] {
        bytes.resize(bytes.len().next_multiple_of(8192) - 1, b'a');
        bytes.extend_from_slice(edge);
    }
    bytes.extend_from_slice(b"ok,\r\n\"unfinished");
    let expected = read(&bytes, COMMA);
    check_coverage(&bytes, COMMA, &expected);
    for size in (1..=4096).chain([8192, bytes.len()]) {
        compare(bytes.chunks(size), COMMA, &expected);
    }
}

#[test]
fn seeded_bytes_and_splits() {
    let mut seed = 0x752d_991a_u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as usize
    };
    let alphabet = b"a\",;\t\r\n";
    for _ in 0..128 {
        let bytes: Vec<_> = (0..random() % 2048)
            .map(|_| alphabet[random() % alphabet.len()])
            .collect();
        for d in dialects() {
            let expected = read(&bytes, d);
            check_coverage(&bytes, d, &expected);
            compare(
                bytes.split_inclusive(|_| random().is_multiple_of(13)),
                d,
                &expected,
            );
        }
    }
}

#[test]
fn publish_only_certain_endings_and_resume_at_record_boundaries() {
    let mut scanner = Scanner::new(COMMA, 100);
    let mut out = Vec::new();
    for chunk in [b"\"x\"".as_slice(), b"", b"\"\r\n\"", b"\r", b""] {
        assert_eq!(scanner.push(chunk, &mut out).consumed, chunk.len());
        assert!(out.is_empty());
    }
    assert_eq!(scanner.push(b"\nnext\r", &mut out).consumed, 6);
    assert_eq!(
        out,
        [Record {
            start: 100,
            end: 107,
            next: 109
        }]
    );
    let mut resumed = Scanner::new(COMMA, out[0].next);
    let mut tail = Vec::new();
    assert_eq!(resumed.push(b"next\r", &mut tail).consumed, 5);
    assert_eq!(resumed.finish(&mut tail), End::Complete);
    assert_eq!(scanner.finish(&mut out), End::Complete);
    assert_eq!(tail, out[1..]);
    assert_eq!(
        tail,
        [Record {
            start: 109,
            end: 113,
            next: 114
        }]
    );
}

#[test]
fn field_limit_is_terminal_and_keeps_prior_records() {
    assert_eq!(MAX_FIELDS, 4096);
    let mut bytes = vec![b','; MAX_FIELDS - 1];
    bytes.extend_from_slice(b"\",,,\"\r");
    let start = bytes.len() as u64;
    bytes.extend(vec![b','; MAX_FIELDS]);
    bytes.extend_from_slice(b"\"\n");
    let expected = read(&bytes, COMMA);
    check_coverage(&bytes, COMMA, &expected);
    for size in 1..=4096 {
        compare(bytes.chunks(size), COMMA, &expected);
    }
    let mut scanner = Scanner::new(COMMA, 0);
    let mut out = Vec::new();
    let limit = Limit::Fields { start };
    let split = start as usize;
    assert_eq!(scanner.push(&bytes[..split], &mut out).consumed, split);
    assert_eq!(
        scanner.push(&bytes[split..], &mut out),
        Step {
            consumed: MAX_FIELDS - 1,
            limit: Some(limit)
        }
    );
    assert_eq!(
        scanner.push(b"\n", &mut out),
        Step {
            consumed: 0,
            limit: Some(limit)
        }
    );
    assert_eq!(scanner.finish(&mut out), End::Limit(limit));
    assert_eq!(out, expected.0);
    assert_eq!(out.len(), 1);
}

#[test]
fn endless_field_yields_even_without_a_record() {
    assert_eq!(MAX_STEP_BYTES, 8192);
    for &first in b"a\"" {
        let mut scanner = Scanner::new(COMMA, 0);
        let mut out = Vec::new();
        assert_eq!(scanner.push(&[first], &mut out).consumed, 1);
        for _ in 0..32 {
            assert_eq!(
                scanner.push(&[b'a'; 16384], &mut out),
                Step {
                    consumed: 8192,
                    limit: None
                }
            );
            assert!(out.is_empty());
        }
    }
}

#[test]
fn offsets_never_wrap() {
    let start = u64::MAX - 1;
    let mut scanner = Scanner::new(COMMA, start);
    let mut out = Vec::new();
    let limit = Limit::Offset { start };
    assert_eq!(
        scanner.push(b"ab", &mut out),
        Step {
            consumed: 1,
            limit: Some(limit)
        }
    );
    assert_eq!(scanner.finish(&mut out), End::Limit(limit));
    assert!(out.is_empty());
}

#[test]
fn callbacks_count_only_complete_records() {
    for (tail, expected, counts) in [
        ("x,", End::Complete, vec![1, 3, 2]),
        ("x,\r\n", End::Complete, vec![1, 3, 2]),
        ("\"x", End::Unclosed { start: 10 }, vec![1, 3]),
        (
            &",".repeat(MAX_FIELDS),
            End::Limit(Limit::Fields { start: 10 }),
            vec![1, 3],
        ),
    ] {
        let mut scanner = Scanner::new(COMMA, 0);
        let mut actual = Vec::new();
        let mut emit = |_: Record, count| actual.push(count);
        for bytes in [&b"\n\"a,b\",,\r\n"[..], tail.as_bytes()] {
            let step = scanner.push_with(bytes, &mut emit);
            assert!(step.limit.is_some() || step.consumed == bytes.len());
        }
        assert_eq!(scanner.finish_with(&mut emit), expected);
        assert_eq!(actual, counts);
    }
}
