use crate::pieces::{Error, ResidentDocument, TypingRoot, transaction::Snapshot};
use crate::{Delta, Document, EditOutcome, Rejection, Revision, TextSnapshot};

fn check_reads(
    text: &TextSnapshot,
    snapshot: &Snapshot<TypingRoot>,
    expected: &str,
    revision: Revision,
    at: usize,
    case: &str,
) {
    let root = snapshot.root();
    let len = expected.len();
    assert_eq!(text.revision(), revision, "{case}");
    assert_eq!(snapshot.revision(), revision, "{case}");
    assert_eq!(text.len_bytes(), len, "{case}");
    assert_eq!(root.len(), len as u64, "{case}");
    let chunks = text.chunks(0..len).expect(case);
    assert!(chunks.flat_map(str::bytes).eq(expected.bytes()), "{case}");
    let chunks = root.chunks(0..len as u64).expect(case);
    assert!(chunks.flat_map(str::bytes).eq(expected.bytes()), "{case}");

    let start = expected.floor_char_boundary(at.saturating_sub(12));
    let end = expected.ceil_char_boundary(at + 12);
    let window = &expected[start..end];
    let chunks = text.reverse_chunks(start..end).expect(case);
    assert!(
        chunks
            .flat_map(|s| s.bytes().rev())
            .eq(window.bytes().rev()),
        "{case}"
    );
    let chunks = root.reverse_chunks(start as u64..end as u64).expect(case);
    assert!(
        chunks
            .flat_map(|s| s.bytes().rev())
            .eq(window.bytes().rev()),
        "{case}"
    );

    for byte in [at, len] {
        let units = expected[..byte].encode_utf16().count();
        assert_eq!(text.byte_to_utf16(byte), Ok(units), "{case}");
        assert_eq!(text.utf16_to_byte(units), Ok(byte), "{case}");
        assert_eq!(root.byte_to_utf16(byte as u64), Ok(units as u64), "{case}");
        assert_eq!(root.utf16_to_byte(units as u64), Ok(byte as u64), "{case}");
    }
}

#[test]
fn seeded_resident_history_matches_document_and_flat_bytes() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Action {
        Type,
        Undo,
        Stale,
        Identical,
        Redo,
        Branch,
        Splice,
    }
    use Action::*;

    // Even the shortest burst crosses the 64-byte packing limit.
    let mut actions = vec![Type; 33];
    actions.extend([Undo, Stale, Identical, Redo, Undo, Branch]);
    actions.extend([Splice; 9]);
    actions.extend([Undo; 24]);
    actions.extend([Redo; 24]);

    for seed in [0x5123_aa77_u32, 0xdec0_de01, 0x8765_4321] {
        let mut state = seed;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as usize
        };
        // The first resident block ends between CR and LF.
        let initial = format!("{}\r\n🦀末{}", "a".repeat(4095), "b".repeat(128));
        let mut doc = Document::new(&initial);
        let mut resident = ResidentDocument::new(&initial);
        let mut versions = vec![initial];
        let mut edges = Vec::<Delta>::new();
        let mut cursor = 0_usize;
        let mut revision = Revision(0);
        let mut retained = Vec::new();
        let mut at = 4096;

        for (step, &action) in actions.iter().enumerate() {
            let case = format!("seed {seed:#x}, step {step} {action:?}");
            let current = &versions[cursor];
            let (actual, candidate, delta) = match action {
                Undo => {
                    cursor -= 1;
                    let edge = &edges[cursor];
                    let undo = Delta {
                        old: edge.new.clone(),
                        new: edge.old.clone(),
                    };
                    (doc.undo(revision), resident.undo(revision), Some(undo))
                }
                Redo => {
                    let redo = edges[cursor].clone();
                    cursor += 1;
                    (doc.redo(revision), resident.redo(revision), Some(redo))
                }
                Stale => {
                    let stale = Revision(revision.0 - 1);
                    let actual = doc.replace(stale, at..at, "!");
                    let candidate = resident.replace(stale, at..at, "!").map(|r| r.0);
                    (actual, candidate, None)
                }
                _ => {
                    let values = ["é", "界", "🦀", "e\u{301}"];
                    let value = values[next() % values.len()];
                    let (old, value) = match action {
                        Type => (at..at, value),
                        Identical => (4095..at, &current[4095..at]),
                        // Branch across the seam with redo still available.
                        Branch => (4095..at + 1, "\r\n"),
                        _ => {
                            let start = current.floor_char_boundary(4064 + next() % 96);
                            let end = current.ceil_char_boundary(start + next() % 6);
                            (start..end, if step.is_multiple_of(3) { "" } else { value })
                        }
                    };
                    let actual = doc.replace(revision, old.clone(), value);
                    let candidate = resident.replace(revision, old.clone(), value).map(|r| r.0);
                    let delta = if &current[old.clone()] == value {
                        None
                    } else {
                        let new = old.start..old.start + value.len();
                        let mut after = current.clone();
                        after.replace_range(old.clone(), value);
                        versions.truncate(cursor + 1);
                        edges.truncate(cursor);
                        versions.push(after);
                        let edge = Delta { old, new };
                        edges.push(edge.clone());
                        cursor += 1;
                        Some(edge)
                    };
                    (actual, candidate, delta)
                }
            };
            if let Some(change) = &delta {
                revision.0 += 1;
                at = change.new.end;
            }
            if action == Stale {
                assert_eq!(actual, Err(Rejection::Stale), "{case}");
                assert_eq!(candidate, Err(Error::Stale), "{case}");
            } else {
                let expected = EditOutcome { revision, delta };
                assert_eq!(actual.expect(&case), expected, "{case}");
                assert_eq!(candidate.expect(&case), expected, "{case}");
            }
            assert_eq!(doc.revision(), revision, "{case}");
            assert_eq!(resident.revision(), revision, "{case}");
            let availability = (cursor > 0, cursor < edges.len());
            assert_eq!((doc.can_undo(), doc.can_redo()), availability, "{case}");
            assert_eq!(
                (resident.can_undo(), resident.can_redo()),
                availability,
                "{case}"
            );
            let snapshot = resident.content();
            check_reads(
                doc.content(),
                &snapshot,
                &versions[cursor],
                revision,
                at,
                &case,
            );
            if matches!(step, 12 | 32) || action == Branch {
                retained.push((
                    doc.content().clone(),
                    snapshot,
                    versions[cursor].clone(),
                    revision,
                    at,
                    case,
                ));
            }
        }
        drop(doc);
        drop(resident);
        for (text, snapshot, flat, revision, at, case) in retained {
            check_reads(&text, &snapshot, &flat, revision, at, &case);
        }
    }
}
