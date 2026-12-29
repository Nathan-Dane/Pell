use super::*;

const DRAFT: DraftId = DraftId([0xa1; 16]);
const OTHER: DraftId = DraftId([0xb2; 16]);
/// Bytes before the payload.
const HEADER: usize = 37;

#[test]
fn torn_tail_keeps_only_the_last_verified_text() {
    let mut journal = checkpoint("\u{feff}a\r\n");
    append(&mut journal, 1, 2, &splice(3, 4, "é"));
    let boundary = journal.len();
    append(&mut journal, 1, 3, &splice(5, 5, "!"));
    // Independent CRC-32 values for the second and third frames.
    assert_eq!(&journal[boundary - 4..boundary], &[81, 34, 117, 138]);
    assert!(journal.ends_with(&[193, 214, 98, 218]));

    for cut in boundary..journal.len() {
        let prefix = recover(&journal[..cut], DRAFT, 1, 3).expect("two verified records");
        assert_eq!(prefix.text, "\u{feff}é\r\n");
        assert_eq!(prefix.sequence, 2);
        assert_eq!(prefix.verified_bytes, boundary);
        assert_eq!(prefix.stopped, (cut > boundary).then_some(Stop::Torn));
    }
    let complete = recover(&journal, DRAFT, 1, 3).expect("complete journal");
    assert_eq!(complete.text, "\u{feff}é!\r\n");
    assert_eq!(complete.sequence, 3);
    assert_eq!(complete.stopped, None);
}

fn checkpoint(text: &str) -> Vec<u8> {
    checkpoint_of(DRAFT, text)
}

fn checkpoint_of(draft: DraftId, text: &str) -> Vec<u8> {
    let mut journal = Vec::new();
    append_to(
        draft,
        &mut journal,
        0,
        1,
        &[&[0, 0][..], text.as_bytes()].concat(),
    );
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
    append_to(DRAFT, journal, kind, sequence, payload);
}

fn append_to(draft: DraftId, journal: &mut Vec<u8>, kind: u8, sequence: u64, payload: &[u8]) {
    let start = journal.len();
    let previous = journal.last_chunk::<4>().copied().unwrap_or_default();
    journal.extend(b"PD03");
    journal.extend(draft.0);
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
        assert!(matches!(
            recover(&journal[..cut], DRAFT, 1, 1),
            Err(Stop::Torn)
        ));
    }
    journal[HEADER] ^= 1;
    assert!(matches!(
        recover(&journal, DRAFT, 1, 1),
        Err(Stop::Checksum)
    ));
    assert_eq!(
        recover(&checkpoint(""), DRAFT, 1, 1)
            .expect("empty draft")
            .text,
        ""
    );
}

#[test]
fn never_skip_a_bad_record_or_a_different_predecessor() {
    let mut journal = checkpoint("a");
    let boundary = journal.len();
    append(&mut journal, 1, 2, &splice(1, 1, "b"));
    append(&mut journal, 1, 3, &splice(2, 2, "c"));
    let limited = recover(&journal, DRAFT, 1, 1).expect("checkpoint");
    assert_eq!(limited.stopped, Some(Stop::Budget));
    assert_eq!(limited.text, "a");

    let mut altered = checkpoint("x");
    altered.extend(&journal[boundary..]);
    let prefix = recover(&altered, DRAFT, 1, 3).expect("other checkpoint");
    assert_eq!(prefix.stopped, Some(Stop::Disconnected));
    assert_eq!(prefix.text, "x");

    journal[boundary + HEADER + 8] ^= 1;
    let prefix = recover(&journal, DRAFT, 1, 3).expect("original checkpoint");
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
        let prefix = recover(&journal, DRAFT, 1, 2).expect("valid checkpoint");
        assert_eq!(prefix.stopped, Some(reason));
        assert_eq!(prefix.text, "é");
    }
}

#[test]
fn identical_empty_checkpoints_do_not_make_records_exchangeable() {
    let mut ours = checkpoint("");
    let mut theirs = checkpoint_of(OTHER, "");
    let boundary = ours.len();
    append(&mut ours, 1, 2, &splice(0, 0, "ours"));

    // Even a record that names our checkpoint's CRC belongs to its own draft.
    let mut linked = ours[..boundary].to_vec();
    append_to(OTHER, &mut linked, 1, 2, &splice(0, 0, "theirs"));
    append_to(OTHER, &mut theirs, 1, 2, &splice(0, 0, "theirs"));
    let exchanged = [&ours[..boundary], &theirs[boundary..]].concat();
    for journal in [linked, exchanged] {
        let prefix = recover(&journal, DRAFT, 1, 2).expect("our checkpoint");
        assert_eq!(prefix.stopped, Some(Stop::OtherDraft));
        assert_eq!(prefix.text, "");
        assert_eq!(prefix.sequence, 1);
        assert_eq!(prefix.verified_bytes, boundary);
    }
    assert_eq!(recover(&ours, DRAFT, 1, 2).expect("ours").text, "ours");
    assert_eq!(
        recover(&theirs, OTHER, 1, 2).expect("theirs").text,
        "theirs"
    );
}

#[test]
fn exchanged_checkpoint_or_whole_draft_recovers_nothing() {
    let mut ours = checkpoint("");
    let theirs = checkpoint_of(OTHER, "");
    let boundary = ours.len();
    append(&mut ours, 1, 2, &splice(0, 0, "ours"));

    let exchanged = [&theirs[..], &ours[boundary..]].concat();
    for journal in [&exchanged, &theirs] {
        assert!(matches!(
            recover(journal, DRAFT, 1, 2),
            Err(Stop::OtherDraft)
        ));
    }
}

#[test]
fn damaged_identity_is_not_reported_as_another_draft() {
    let mut journal = checkpoint("note");
    journal[4] ^= 1;
    assert!(matches!(
        recover(&journal, DRAFT, 1, 1),
        Err(Stop::Checksum)
    ));
}

#[test]
fn equal_checkpoints_of_one_draft_do_not_make_edits_exchangeable() {
    let checkpoint_at = |sequence| {
        let mut journal = Vec::new();
        append(&mut journal, 0, sequence, &[0, 0]);
        journal
    };
    let mut first = checkpoint("");
    let boundary = first.len();
    append(&mut first, 1, 2, &splice(0, 0, "old"));
    let mut later = checkpoint_at(3);
    append(&mut later, 1, 4, &splice(0, 0, "new"));
    let whole = recover(&later, DRAFT, 3, 2).expect("later journal");
    assert_eq!((whole.text.as_str(), whole.sequence), ("new", 4));

    let mixed = [&later[..boundary], &first[boundary..]].concat();
    let prefix = recover(&mixed, DRAFT, 3, 2).expect("later checkpoint");
    assert_eq!(prefix.stopped, Some(Stop::Disconnected));
    assert_eq!((prefix.text.as_str(), prefix.sequence), ("", 3));
    for start in [1, 2, 4] {
        assert!(matches!(
            recover(&later, DRAFT, start, 2),
            Err(Stop::Disconnected)
        ));
    }
    let mut last = checkpoint_at(u64::MAX);
    last.push(0);
    let prefix = recover(&last, DRAFT, u64::MAX, 2).expect("last sequence");
    assert_eq!(prefix.stopped, Some(Stop::Disconnected));
}

#[test]
fn a_journal_must_start_with_its_only_checkpoint() {
    let mut journal = Vec::new();
    append(&mut journal, 1, 5, &splice(0, 0, "edit"));
    assert!(matches!(
        recover(&journal, DRAFT, 5, 1),
        Err(Stop::Unsupported)
    ));
    let mut journal = checkpoint("a");
    append(&mut journal, 0, 2, b"b");
    let prefix = recover(&journal, DRAFT, 1, 2).expect("checkpoint");
    assert_eq!(prefix.stopped, Some(Stop::Unsupported));
    assert_eq!(prefix.text, "a");
}

#[test]
fn pd03_checkpoint_matches_the_stored_wire_format() {
    // Independent little-endian fixture with IEEE CRC-32.
    let mut bytes = [
        0x50, 0x44, 0x30, 0x33, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 0, 14, 0, 0,
        0, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0xc3, 0x85, 0x2e, 0x74, 0x78, 0x74, 0xef,
        0xbb, 0xbf, 0x41, 0x0d, 0x0a, 0xb1, 0x98, 0x0a, 0xa9,
    ];
    let id = DraftId(std::array::from_fn(|i| i as u8));
    let text = "\u{feff}A\r\n";
    assert_eq!(encode(id, 7, None, "Å.txt".as_bytes(), text), bytes);
    let prefix = recover(&bytes, id, 7, 1).expect("fixed checkpoint");
    assert_eq!(prefix.label, "Å.txt");
    assert_eq!(prefix.text, text);
    assert_eq!(prefix.verified_bytes, 55);
    assert_eq!(prefix.stopped, None);
    bytes[HEADER + 4] ^= 1;
    assert_eq!(recover(&bytes, id, 7, 1).err(), Some(Stop::Checksum));
}

#[test]
fn malformed_labels_are_rejected_after_crc_verification() {
    for (payload, reason) in [
        (vec![], Stop::InvalidText),
        (vec![0], Stop::InvalidText),
        (vec![2, 0, b'a'], Stop::InvalidText),
        (vec![1, 0, 0xc3, 0x85], Stop::InvalidText),
        (vec![1, 4], Stop::TooLarge),
        (vec![255, 255], Stop::TooLarge),
        (
            [&[0, 0][..], &vec![b'a'; EDITABLE_LIMIT + 1]].concat(),
            Stop::TooLarge,
        ),
    ] {
        let mut bytes = Vec::new();
        append(&mut bytes, 0, 1, &payload);
        assert_eq!(recover(&bytes, DRAFT, 1, 1).err(), Some(reason));
    }
}
