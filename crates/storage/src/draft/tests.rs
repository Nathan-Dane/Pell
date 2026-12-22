use super::*;

#[test]
fn torn_tail_keeps_only_the_last_verified_text() {
    let mut journal = checkpoint("\u{feff}a\r\n");
    append(&mut journal, 1, 2, &splice(3, 4, "é"));
    let boundary = journal.len();
    append(&mut journal, 1, 3, &splice(5, 5, "!"));
    // Independent CRC-32 values for the second and third frames.
    assert_eq!(&journal[boundary - 4..boundary], &[214, 238, 75, 170]);
    assert!(journal.ends_with(&[100, 216, 40, 208]));

    for cut in boundary..journal.len() {
        let prefix = recover(&journal[..cut], 3).expect("two verified records");
        assert_eq!(prefix.text, "\u{feff}é\r\n");
        assert_eq!(prefix.sequence, 2);
        assert_eq!(prefix.verified_bytes, boundary);
        assert_eq!(prefix.stopped, (cut > boundary).then_some(Stop::Torn));
    }
    let complete = recover(&journal, 3).expect("complete journal");
    assert_eq!(complete.text, "\u{feff}é!\r\n");
    assert_eq!(complete.sequence, 3);
    assert_eq!(complete.stopped, None);
}

fn checkpoint(text: &str) -> Vec<u8> {
    let mut journal = Vec::new();
    append(&mut journal, 0, 1, text.as_bytes());
    journal
}

fn splice(start: u32, end: u32, text: &str) -> Vec<u8> {
    [
        &start.to_le_bytes()[..],
        &end.to_le_bytes(),
        text.as_bytes(),
    ]
    .concat()
}

fn append(journal: &mut Vec<u8>, kind: u8, sequence: u64, payload: &[u8]) {
    let start = journal.len();
    let previous = journal.last_chunk::<4>().copied().unwrap_or_default();
    journal.extend(b"PD01");
    journal.push(kind);
    journal.extend((payload.len() as u32).to_le_bytes());
    journal.extend(sequence.to_le_bytes());
    journal.extend(previous);
    journal.extend(payload);
    journal.extend(crc32(&journal[start..]).to_le_bytes());
}

#[test]
fn broken_checkpoint_never_recovers_as_empty() {
    let mut journal = checkpoint("note");
    for cut in 0..journal.len() {
        assert!(matches!(recover(&journal[..cut], 1), Err(Stop::Torn)));
    }
    journal[21] ^= 1;
    assert!(matches!(recover(&journal, 1), Err(Stop::Checksum)));
    assert_eq!(recover(&checkpoint(""), 1).expect("empty draft").text, "");
}

#[test]
fn never_skip_a_bad_record_or_accept_a_foreign_suffix() {
    let mut journal = checkpoint("a");
    let boundary = journal.len();
    append(&mut journal, 1, 2, &splice(1, 1, "b"));
    append(&mut journal, 1, 3, &splice(2, 2, "c"));
    let limited = recover(&journal, 1).expect("checkpoint");
    assert_eq!(limited.stopped, Some(Stop::Budget));
    assert_eq!(limited.text, "a");

    let mut foreign = checkpoint("x");
    foreign.extend(&journal[boundary..]);
    let prefix = recover(&foreign, 3).expect("other checkpoint");
    assert_eq!(prefix.stopped, Some(Stop::Disconnected));
    assert_eq!(prefix.text, "x");

    journal[boundary + 21 + 8] ^= 1;
    let prefix = recover(&journal, 3).expect("original checkpoint");
    assert_eq!(prefix.stopped, Some(Stop::Checksum));
    assert_eq!(prefix.text, "a");
}

#[test]
fn even_intact_records_need_valid_predecessor_coordinates_and_text() {
    for (kind, sequence, payload, reason) in [
        (1, 1, splice(0, 2, ""), Stop::Disconnected),
        (1, 3, splice(0, 2, ""), Stop::Disconnected),
        (2, 2, vec![], Stop::Unsupported),
        (1, 2, splice(1, 2, ""), Stop::InvalidRange),
        (1, 2, splice(2, 0, ""), Stop::InvalidRange),
        (1, 2, splice(0, 3, ""), Stop::InvalidRange),
        (1, 2, splice(0, 0, "\0"), Stop::InvalidText),
        (1, 2, vec![255; 9], Stop::InvalidText),
        (
            1,
            2,
            splice(0, 0, &"a".repeat(EDITABLE_LIMIT)),
            Stop::TooLarge,
        ),
    ] {
        let mut journal = checkpoint("é");
        append(&mut journal, kind, sequence, &payload);
        let prefix = recover(&journal, 2).expect("valid checkpoint");
        assert_eq!(prefix.stopped, Some(reason));
        assert_eq!(prefix.text, "é");
    }
}
