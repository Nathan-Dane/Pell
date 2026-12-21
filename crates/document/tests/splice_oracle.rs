use pell_document::{Delta, Document, EditOutcome, Rejection, Revision, TextSnapshot};
use std::ops::Range;

#[derive(Debug)]
enum Operation {
    Replace(Range<usize>, String),
    Undo,
    Redo,
}

use Operation::{Redo, Replace, Undo};

// Keep complete versions so history never depends on replaying inverse edits.
#[derive(Default)]
struct Oracle {
    bytes: Vec<u8>,
    revision: u64,
    undo: Vec<(Vec<u8>, Delta)>,
    redo: Vec<(Vec<u8>, Delta)>,
}

impl Oracle {
    fn apply(&mut self, expected: Revision, op: &Operation) -> Result<EditOutcome, Rejection> {
        if expected.0 != self.revision {
            return Err(Rejection::Stale);
        }
        let delta = match op {
            Replace(range, value) => {
                if &self.bytes[range.clone()] == value.as_bytes() {
                    return Ok(EditOutcome {
                        revision: expected,
                        delta: None,
                    });
                }
                let delta = Delta {
                    old: range.clone(),
                    new: range.start..range.start + value.len(),
                };
                self.undo.push((self.bytes.clone(), delta.clone()));
                self.redo.clear();
                self.bytes.splice(range.clone(), value.bytes());
                delta
            }
            Undo => {
                let (before, delta) = self.undo.pop().ok_or(Rejection::EmptyHistory)?;
                let inverse = Delta {
                    old: delta.new.clone(),
                    new: delta.old.clone(),
                };
                self.redo
                    .push((std::mem::replace(&mut self.bytes, before), delta));
                inverse
            }
            Redo => {
                let (after, delta) = self.redo.pop().ok_or(Rejection::EmptyHistory)?;
                self.undo
                    .push((std::mem::replace(&mut self.bytes, after), delta.clone()));
                delta
            }
        };
        self.revision += 1;
        Ok(EditOutcome {
            revision: Revision(self.revision),
            delta: Some(delta),
        })
    }
}

fn check_snapshot(snapshot: &TextSnapshot, revision: u64, bytes: &[u8], context: &str) {
    assert_eq!(snapshot.revision(), Revision(revision), "{context}");
    assert_eq!(
        snapshot.len_bytes(),
        bytes.len(),
        "{context}, revision {revision}"
    );
    let chunks = snapshot
        .chunks(0..bytes.len())
        .unwrap_or_else(|err| panic!("{context}, revision {revision}: {err:?}"));
    assert!(
        chunks.flat_map(str::bytes).eq(bytes.iter().copied()),
        "{context}, bytes differ at revision {revision}"
    );
}

#[test]
fn branching_between_cr_and_lf_discards_only_the_abandoned_redo() {
    let mut doc = Document::new("ø\r\n日");
    doc.replace(Revision(0), 3..3, "🌱").expect("split CRLF");
    let abandoned = doc.content().clone();
    doc.undo(Revision(1)).expect("restore CRLF");
    doc.replace(Revision(2), 2..4, "\r\n").expect("identical");
    assert_eq!(doc.redo(Revision(1)), Err(Rejection::Stale));
    doc.redo(Revision(2)).expect("redo still available");
    check_snapshot(doc.content(), 3, "ø\r🌱\n日".as_bytes(), "redo");
    doc.undo(Revision(3)).expect("restore CRLF again");
    doc.replace(Revision(4), 3..4, "海").expect("replace LF");
    assert_eq!(doc.redo(Revision(5)), Err(Rejection::EmptyHistory));
    check_snapshot(doc.content(), 5, "ø\r海日".as_bytes(), "branch");
    doc.undo(Revision(5)).expect("undo branch");
    check_snapshot(doc.content(), 6, "ø\r\n日".as_bytes(), "original");
    check_snapshot(&abandoned, 1, "ø\r🌱\n日".as_bytes(), "abandoned");
}

struct Generator(u32);

impl Generator {
    fn pick(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % count
    }

    fn operation(&mut self, text: &str) -> Operation {
        const VALUES: &[&str] = &[
            "", "x", "ø", "日", "🌱", "e\u{301}", "\r", "\n", "\r\n", "a\r\nb",
        ];
        match self.pick(10) {
            0 | 1 => Undo,
            2 | 3 => Redo,
            choice => {
                let mut offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
                offsets.push(text.len());
                let a = offsets[self.pick(offsets.len())];
                let b = offsets[self.pick(offsets.len())];
                let range = if choice == 5 {
                    a..a
                } else {
                    a.min(b)..a.max(b)
                };
                let value = if choice == 4 {
                    &text[range.clone()]
                } else {
                    VALUES[self.pick(VALUES.len())]
                };
                Replace(range, value.to_owned())
            }
        }
    }
}

#[test]
fn seeded_history_matches_byte_splices() {
    let source = "\u{feff}ø\r\n日🌱e\u{301}\n".repeat(128);
    for seed in [1, 0x1234_5678, 0xcafe_babe, 0xdead_beef] {
        let mut generator = Generator(seed);
        let mut doc = Document::new(&source);
        let mut oracle = Oracle {
            bytes: source.as_bytes().to_vec(),
            ..Oracle::default()
        };
        let mut past = vec![(doc.content().clone(), 0, oracle.bytes.clone())];
        for step in 0..96 {
            let context = format!("seed {seed:#010x}, step {step}");
            let text = std::str::from_utf8(&oracle.bytes).expect(&context);
            let op = generator.operation(text);
            let revision = oracle.revision;
            let expected = if revision > 0 && generator.pick(8) == 0 {
                Revision(revision - 1)
            } else {
                Revision(revision)
            };
            let context = format!("{context}, {expected:?} {op:?}");
            let outcome = oracle.apply(expected, &op);
            let actual = match op {
                Replace(range, value) => doc.replace(expected, range, &value),
                Undo => doc.undo(expected),
                Redo => doc.redo(expected),
            };
            assert_eq!(actual, outcome, "{context}");
            assert_eq!(doc.revision(), Revision(oracle.revision), "{context}");
            assert_eq!(doc.can_undo(), !oracle.undo.is_empty(), "{context}");
            assert_eq!(doc.can_redo(), !oracle.redo.is_empty(), "{context}");
            check_snapshot(doc.content(), oracle.revision, &oracle.bytes, &context);
            for (snapshot, revision, bytes) in &past {
                check_snapshot(snapshot, *revision, bytes, &context);
            }
            if revision != oracle.revision {
                past.push((doc.content().clone(), oracle.revision, oracle.bytes.clone()));
            }
        }
    }
}
