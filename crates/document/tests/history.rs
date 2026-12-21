use pell_document::{Delta, Document, Rejection, Revision, TextSnapshot};

fn assert_offsets(snapshot: &TextSnapshot, source: &str) {
    let invalid = Err(Rejection::InvalidRange);
    let mut units = 0;
    for (byte, ch) in source.char_indices() {
        assert_eq!(snapshot.byte_to_utf16(byte), Ok(units));
        assert_eq!(snapshot.utf16_to_byte(units), Ok(byte));
        for interior in byte + 1..byte + ch.len_utf8() {
            assert_eq!(snapshot.byte_to_utf16(interior), invalid);
        }
        if ch.len_utf16() == 2 {
            assert_eq!(snapshot.utf16_to_byte(units + 1), invalid);
        }
        units += ch.len_utf16();
    }
    assert_eq!(snapshot.byte_to_utf16(source.len()), Ok(units));
    assert_eq!(snapshot.utf16_to_byte(units), Ok(source.len()));
    assert_eq!(snapshot.byte_to_utf16(source.len() + 1), invalid);
    assert_eq!(snapshot.utf16_to_byte(units + 1), invalid);
    assert_eq!(snapshot.byte_to_utf16(usize::MAX), invalid);
    assert_eq!(snapshot.utf16_to_byte(usize::MAX), invalid);
}

#[test]
fn snapshot_offsets_match_rust_across_edits() {
    assert_offsets(Document::new("").content(), "");

    let body = "ø\r\n🌱e\u{301}\r日\n".repeat(256);
    let source = format!("\u{feff}{body}");
    let mut doc = Document::new(&source);
    let retained = doc.content().clone();
    let chunks = retained.chunks(0..source.len()).expect("full text");
    assert!(chunks.count() > 1);
    doc.replace(doc.revision(), 0..'\u{feff}'.len_utf8(), "🌊")
        .expect("replace BOM");
    assert_offsets(doc.content(), &format!("🌊{body}"));
    assert_offsets(&retained, &source);
}

fn assert_text(doc: &Document, expected: &str) {
    let text = doc.content();
    assert_eq!(text.len_bytes(), expected.len());
    assert!(
        text.chunks(0..expected.len())
            .expect("valid range")
            .flat_map(str::bytes)
            .eq(expected.bytes())
    );
}

#[test]
fn debug_omits_current_and_deleted_text() {
    let deleted = "deleted-secret";
    let current = "current-secret";
    let mut doc = Document::new(deleted);
    let retained = doc.content().clone();
    doc.replace(doc.revision(), 0..deleted.len(), current)
        .expect("replace");

    let values: [&dyn std::fmt::Debug; 3] = [&doc, doc.content(), &retained];
    for value in values {
        for output in [format!("{value:?}"), format!("{value:#?}")] {
            assert!(!output.contains(current));
            assert!(!output.contains(deleted));
        }
    }
}

fn assert_removed(doc: &Document, delta: &Delta, expected: &str) {
    assert!(
        doc.last_removed_chunks(delta)
            .expect("latest edit")
            .flat_map(str::bytes)
            .eq(expected.bytes())
    );
}

#[test]
fn removed_chunks_follow_direction_even_with_identical_ranges() -> Result<(), Rejection> {
    let mut doc = Document::new("one");
    let shape = Delta {
        old: 0..3,
        new: 0..3,
    };
    assert!(doc.last_removed_chunks(&shape).is_none());
    doc.replace(doc.revision(), 0..3, "two")?;
    assert_removed(&doc, &shape, "one");
    doc.replace(doc.revision(), 0..3, "三")?;
    assert_removed(&doc, &shape, "two");
    doc.undo(doc.revision())?;
    assert_removed(&doc, &shape, "三");

    assert!(doc.replace(doc.revision(), 0..3, "two")?.delta.is_none());
    assert_eq!(doc.redo(Revision(0)), Err(Rejection::Stale));
    assert_removed(&doc, &shape, "三");
    doc.redo(doc.revision())?;
    assert_removed(&doc, &shape, "two");

    doc.undo(doc.revision())?;
    doc.replace(doc.revision(), 0..3, "new")?;
    assert!(!doc.can_redo());
    assert_removed(&doc, &shape, "two");
    doc.undo(doc.revision())?;
    assert_removed(&doc, &shape, "new");
    Ok(())
}

#[test]
fn removed_chunks_require_both_ranges_of_the_latest_edit() -> Result<(), Rejection> {
    let mut doc = Document::new("a🌱b");
    let edit = doc.replace(doc.revision(), 1..5, "ø")?.delta.expect("edit");
    assert_removed(&doc, &edit, "🌱");
    for (old, new) in [
        (0..4, 0..2),
        (0..5, 1..3),
        (1..5, 0..3),
        (1..4, 1..3),
        (1..5, 1..4),
        (1..usize::MAX, 1..3),
        (1..5, 1..usize::MAX),
    ] {
        assert!(doc.last_removed_chunks(&Delta { old, new }).is_none());
    }
    let undo = doc.undo(doc.revision())?.delta.expect("undo");
    assert!(doc.last_removed_chunks(&edit).is_none());
    assert_removed(&doc, &undo, "ø");
    doc.redo(doc.revision())?;
    assert!(doc.last_removed_chunks(&undo).is_none());
    assert_removed(&doc, &edit, "🌱");
    Ok(())
}

#[test]
fn round_trip_preserves_unrelated_bytes() {
    let source = "\u{feff}Orø\r\n- [ ] 0042\nend  ";
    let mut doc = Document::new(source);
    let start = source.find("0042").expect("fixture");
    let edit = doc
        .replace(Revision(0), start..start + 4, "日")
        .expect("edit");
    assert_text(&doc, "\u{feff}Orø\r\n- [ ] 日\nend  ");
    assert_eq!(edit.revision, Revision(1));
    assert_eq!(
        edit.delta,
        Some(Delta {
            old: start..start + 4,
            new: start..start + 3
        })
    );
    let undo = doc.undo(edit.revision).expect("undo");
    assert_eq!(undo.revision, Revision(2));
    assert_eq!(
        undo.delta,
        Some(Delta {
            old: start..start + 3,
            new: start..start + 4
        })
    );
    assert_text(&doc, source);
    assert_eq!(doc.redo(edit.revision), Err(Rejection::Stale));
    let redo = doc.redo(undo.revision).expect("redo");
    assert_eq!(redo.revision, Revision(3));
    assert_eq!(redo.delta, edit.delta);
    assert_text(&doc, &source.replace("0042", "日"));
}

#[test]
fn refused_and_identical_edits_preserve_redo() {
    let mut doc = Document::new("🌱");
    let insert = doc.replace(Revision(0), 4..4, "!").expect("insert");
    assert_eq!(
        insert.delta,
        Some(Delta {
            old: 4..4,
            new: 4..5
        })
    );
    let r = doc.undo(insert.revision).expect("undo").revision;
    assert_eq!(doc.replace(r, 1..2, "x"), Err(Rejection::InvalidRange));
    assert_eq!(doc.replace(r, 0..9, "x"), Err(Rejection::InvalidRange));
    assert_eq!(doc.replace(Revision(0), 0..0, "x"), Err(Rejection::Stale));
    let unchanged = doc.replace(r, 0..4, "🌱").expect("identical");
    assert_eq!(unchanged.revision, r);
    assert_eq!(unchanged.delta, None);
    assert_text(&doc, "🌱");
    assert!(doc.can_redo());
    let next = doc.replace(r, 0..4, "").expect("delete");
    assert_eq!(
        next.delta,
        Some(Delta {
            old: 0..4,
            new: 0..0
        })
    );
    assert_eq!(doc.redo(next.revision), Err(Rejection::EmptyHistory));
    assert_text(&doc, "");
    doc.undo(next.revision).expect("undo deletion");
    assert_text(&doc, "🌱");
}

#[test]
fn reservation_only_guards_effective_branches() -> Result<(), Rejection> {
    let mut doc = Document::new("ø");
    let unexpected = || -> bool { panic!("no branch to retire") };
    let (edit, empty) = doc.replace_with_reservation(Revision(0), 0..2, "界", unexpected)?;
    assert!(empty.is_empty());
    let retained = doc.content().clone();
    let undo = doc.undo(edit.revision)?;
    let revision = undo.revision;
    let removed = undo.delta.expect("undo delta");

    assert_eq!(
        doc.replace_with_reservation(edit.revision, 1..2, "", unexpected)
            .expect_err("stale revision"),
        Rejection::Stale
    );
    assert_eq!(
        doc.replace_with_reservation(revision, 1..2, "", unexpected)
            .expect_err("split scalar"),
        Rejection::InvalidRange
    );
    let (same, empty) = doc.replace_with_reservation(revision, 0..2, "ø", unexpected)?;
    assert!(same.delta.is_none() && empty.is_empty());
    assert_eq!(
        doc.replace_with_reservation(revision, 0..2, "new", || false)
            .expect_err("reservation refused"),
        Rejection::Busy
    );
    assert!(doc.can_redo() && !doc.can_undo());
    assert_eq!(doc.revision(), revision);
    assert_text(&doc, "ø");
    assert_removed(&doc, &removed, "界");

    let (branch, retired) = doc.replace_with_reservation(revision, 0..2, "new", || true)?;
    assert!(!retired.is_empty());
    drop(retired);
    assert!(retained.chunks(0..3)?.eq(["界"]));
    assert!(!doc.can_redo());
    assert_removed(&doc, &branch.delta.expect("branch delta"), "ø");
    assert_text(&doc, "new");
    Ok(())
}

#[test]
fn cross_chunk_splice_keeps_old_content_and_exact_history() {
    let middle = "🌱日ø\r\n".repeat(1024);
    let source = format!("\u{feff}a\r{middle}\nb");
    let mut doc = Document::new(&source);
    let original = doc.content().clone();
    let start = "\u{feff}a\r".len();
    let range = start..start + middle.len();
    let mut chunks = original.chunks(range.clone()).expect("valid range");
    assert!(chunks.next().is_some() && chunks.next().is_some());
    assert!(original.chunks(start + 1..start + 1).is_err());
    assert!(original.chunks(range.end..start).is_err());
    assert!(original.chunks(0..source.len() + 1).is_err());
    assert_eq!(
        doc.replace(original.revision(), range.clone(), &middle)
            .expect("same")
            .delta,
        None
    );
    let edit = doc
        .replace(original.revision(), range.clone(), "海")
        .expect("splice");
    assert_eq!(
        edit.delta,
        Some(Delta {
            old: range.clone(),
            new: start..start + 3
        })
    );
    assert_text(&doc, "\u{feff}a\r海\nb");
    assert_removed(&doc, edit.delta.as_ref().expect("edit"), &middle);
    assert_eq!(original.revision(), Revision(0));
    assert!(
        original
            .chunks(range)
            .expect("old range")
            .flat_map(str::bytes)
            .eq(middle.bytes())
    );
    let undo = doc.undo(edit.revision).expect("restore chunks");
    assert_removed(&doc, undo.delta.as_ref().expect("undo"), "海");
    assert_text(&doc, &source);
    assert_eq!(doc.redo(undo.revision).expect("redo").delta, edit.delta);
    assert_removed(&doc, edit.delta.as_ref().expect("redo"), &middle);
    assert_text(&doc, "\u{feff}a\r海\nb");
}

#[test]
fn stream_preserves_split_scalars_and_rejects_partial_input() {
    use std::io::{self, ErrorKind, Read};

    let source = "\u{feff}Orø\r\n🌱\r日\n";
    let bytes = source.as_bytes();
    let limit = bytes.len() as u64;
    for split in 0..=bytes.len() {
        let input = bytes[..split].chain(&bytes[split..]);
        assert_text(
            &Document::from_reader(input, limit).expect("exact fit"),
            source,
        );
    }
    for invalid in [&b"ok\xff!"[..], &b"ok\xf0\x9f"[..]] {
        assert_eq!(
            Document::from_reader(invalid, limit)
                .expect_err("invalid UTF-8")
                .kind(),
            ErrorKind::InvalidData
        );
    }
    let mut long = &b"abcde"[..];
    assert_eq!(
        Document::from_reader(&mut long, 3)
            .expect_err("excess")
            .kind(),
        ErrorKind::FileTooLarge
    );
    assert_eq!(long, b"e");

    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(ErrorKind::Interrupted.into())
        }
    }
    for max in [limit, limit + 1] {
        assert_eq!(
            Document::from_reader(bytes.chain(Interrupted), max)
                .expect_err("interrupted")
                .kind(),
            ErrorKind::Interrupted
        );
    }
}
