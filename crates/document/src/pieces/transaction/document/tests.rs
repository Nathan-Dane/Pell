use super::{Entry, HistoryRoot};
use crate::pieces::{Error, ResidentDocument, TypingRoot};
use crate::{Delta, EditOutcome, Revision};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

#[test]
fn retained_snapshots_survive_unicode_seams_and_history() -> Result<(), Error> {
    let prefix = "a".repeat(4095);
    let text = format!("{prefix}🦀\r\n末");
    let mut doc = ResidentDocument::from_reader(text.as_bytes(), 8192).expect("valid stream");
    let original = doc.content();
    let value = format!("{}🌍", "é".repeat(2047));
    let old = 4094..4101;
    let new = 4094..4094 + value.len();
    let (edit, retired) = doc.replace(original.revision(), old.clone(), &value)?;
    assert_eq!(retired.len(), 0);
    assert_eq!(edit.revision, Revision(1));
    assert_eq!(
        edit.delta,
        Some(Delta {
            old: old.clone(),
            new: new.clone()
        })
    );
    let edited = doc.content();
    let expected = format!("{}{}末", &prefix[..4094], value);
    assert_eq!(
        edited
            .root()
            .chunks(0..edited.root().len())?
            .collect::<String>(),
        expected
    );
    assert_eq!(
        doc.undo(edit.revision)?,
        EditOutcome {
            revision: Revision(2),
            delta: Some(Delta { old: new, new: old }),
        }
    );
    assert!(Arc::ptr_eq(&original.entry, &doc.content().entry));
    assert_eq!(doc.0.check(&original), Err(Error::Stale));
    assert_eq!(doc.0.check(&edited), Err(Error::Stale));
    assert_eq!(
        doc.redo(Revision(2))?,
        EditOutcome {
            revision: Revision(3),
            delta: edit.delta
        }
    );
    assert!(Arc::ptr_eq(&edited.entry, &doc.content().entry));
    assert_eq!(original.revision(), Revision(0));
    assert_eq!(
        original
            .root()
            .chunks(0..original.root().len())?
            .collect::<String>(),
        text
    );
    Ok(())
}

#[test]
fn seam_insert_and_split_span_replacement_keep_exact_history() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("a😀末");
    doc.replace(Revision(0), 1..1, "é")?;
    let seam = doc.content();
    let (insert, _) = doc.replace(seam.revision(), 3..3, "水")?;
    let inserted = doc.content();
    let forward = Delta {
        old: 3..3,
        new: 3..6,
    };
    assert_eq!(insert.delta, Some(forward.clone()));
    assert!(
        inserted
            .root()
            .reverse_chunks(0..13)?
            .eq(["😀末", "é水", "a"])
    );
    let undo = doc.undo(insert.revision)?;
    assert_eq!(
        undo.delta,
        Some(Delta {
            old: 3..6,
            new: 3..3
        })
    );
    assert!(Arc::ptr_eq(&seam.entry, &doc.content().entry));
    assert_eq!(
        doc.replace(seam.revision(), 3..7, "x").err(),
        Some(Error::Stale)
    );
    assert_eq!(doc.replace(undo.revision, 3..7, "😀")?.0.delta, None);
    let redo = doc.redo(undo.revision)?;
    assert_eq!(redo.delta, Some(forward));
    assert!(Arc::ptr_eq(&inserted.entry, &doc.content().entry));
    let revision = doc.undo(redo.revision)?.revision;
    let (edit, retired) = doc.replace(revision, 3..7, "ø")?;
    assert_eq!(
        edit.delta,
        Some(Delta {
            old: 3..7,
            new: 3..5
        })
    );
    assert_eq!(retired.len(), 1);
    assert!(!doc.can_redo());
    drop(retired);
    assert!(doc.content().root().chunks(0..8)?.eq(["a", "é", "ø", "末"]));
    assert!(inserted.root().chunks(0..13)?.eq(["a", "é水", "😀末"]));
    Ok(())
}

#[test]
fn typing_rolls_over_at_64_bytes_and_branches_from_the_restored_run() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("末");
    let original = doc.content();
    for at in (3..67).step_by(4) {
        doc.replace(doc.revision(), at..at, "🌱")?;
    }
    let full = doc.content();
    let run = "🌱".repeat(16);
    assert!(full.root().chunks(0..67)?.eq(["末", run.as_str()]));
    assert!(std::ptr::eq(
        original.root().chunks(0..3)?.next().expect("original"),
        full.root().chunks(0..3)?.next().expect("shared original")
    ));
    doc.replace(doc.revision(), 67..67, "é")?;
    doc.replace(doc.revision(), 69..69, "水")?;
    let tip = doc.content();
    assert!(tip.root().chunks(0..72)?.eq(["末", run.as_str(), "é水"]));
    doc.undo(doc.revision())?;
    doc.undo(doc.revision())?;
    assert!(Arc::ptr_eq(&full.entry, &doc.content().entry));
    doc.redo(doc.revision())?;
    let (edit, retired) = doc.replace(doc.revision(), 69..69, "!")?;
    assert_eq!(retired.len(), 1);
    assert_eq!(
        edit.delta,
        Some(Delta {
            old: 69..69,
            new: 69..70
        })
    );
    drop(retired);
    assert!(doc.content().root().chunks(67..70)?.eq(["é!"]));
    assert!(tip.root().chunks(67..72)?.eq(["é水"]));
    Ok(())
}

#[test]
fn concurrent_readers_keep_packed_snapshots_after_branch_and_history_drop() -> Result<(), Error> {
    use std::sync::mpsc::channel;

    // The original block ends after x, just before the four-byte scalar.
    let prefix = "a".repeat(4094);
    let mut doc = ResidentDocument::new(&format!("{prefix}x🦀末"));
    let at = prefix.len();
    doc.replace(Revision(0), at..at, "é")?;
    let at = at + "é".len();
    doc.replace(Revision(1), at..at, "🌱")?;
    let earlier = doc.content();
    let at = at + "🌱".len();
    doc.replace(Revision(2), at..at, "水")?;

    std::thread::scope(|scope| {
        let mut readers = Vec::new();
        for (snapshot, revision, run) in [
            (earlier, Revision(2), "é🌱"),
            (doc.content(), Revision(3), "é🌱水"),
        ] {
            let before_crab = format!("{prefix}{run}x");
            let expected = format!("{before_crab}🦀末");
            let (ready, started) = channel();
            let (resume, wait) = channel();
            scope.spawn(move || {
                let root = snapshot.root();
                let mut forward = root
                    .chunks(0..root.len())
                    .expect("full snapshot")
                    .flat_map(str::chars);
                let mut reverse = root
                    .reverse_chunks(0..root.len())
                    .expect("full snapshot")
                    .flat_map(|chunk| chunk.chars().rev());
                assert_eq!(forward.next(), Some('a'));
                assert_eq!(reverse.next(), Some('末'));
                ready.send(()).expect("writer waiting");
                wait.recv().expect("writer dropped history");

                assert_eq!(snapshot.revision(), revision);
                assert!(forward.eq(expected.chars().skip(1)));
                assert!(reverse.eq(expected.chars().rev().skip(1)));
                let byte = before_crab.len() as u64;
                let units = before_crab.encode_utf16().count() as u64;
                assert_eq!(root.byte_to_utf16(byte), Ok(units));
                assert_eq!(root.utf16_to_byte(units), Ok(byte));
                assert_eq!(root.utf16_to_byte(units + 1), Err(Error::InvalidRange));
            });
            started.recv().expect("reader started both iterators");
            readers.push(resume);
        }

        assert_eq!(doc.undo(Revision(3))?.revision, Revision(4));
        let (branch, retired) = doc.replace(Revision(4), at..at, "ø")?;
        assert_eq!(branch.revision, Revision(5));
        assert_eq!(retired.len(), 1);
        drop(retired);
        let current = doc.content();
        let root = current.root();
        assert_eq!(
            root.chunks(0..root.len())?.collect::<String>(),
            format!("{prefix}é🌱øx🦀末")
        );
        drop(current);
        drop(doc);
        for resume in readers {
            resume.send(()).expect("reader waiting");
        }
        Ok(())
    })
}

#[test]
fn replacement_and_nonadjacent_insertions_start_new_runs() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("ab");
    doc.replace(doc.revision(), 0..1, "x")?;
    doc.replace(doc.revision(), 1..1, "y")?;
    doc.replace(doc.revision(), 0..0, "z")?;
    doc.replace(doc.revision(), 3..3, "!")?;
    assert!(
        doc.content()
            .root()
            .chunks(0..5)?
            .eq(["z", "x", "y", "!", "b"])
    );
    Ok(())
}

#[test]
fn only_a_changed_branch_detaches_redo() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("aøz");
    let initial = doc.content();
    assert_eq!(TypingRoot::forward(&initial.entry.edge)?, None);
    assert_eq!(TypingRoot::inverse(&initial.entry.edge)?, None);
    let (delete, _) = doc.replace(Revision(0), 1..3, "")?;
    assert_eq!(
        delete.delta,
        Some(Delta {
            old: 1..3,
            new: 1..1
        })
    );
    let deleted = Arc::downgrade(&doc.content().entry);
    doc.replace(Revision(1), 1..1, "!")?;
    doc.undo(Revision(2))?;
    let restore = doc.undo(Revision(3))?;
    assert_eq!(
        restore.delta,
        Some(Delta {
            old: 1..1,
            new: 1..3
        })
    );
    let revision = restore.revision;
    assert_eq!(doc.replace(Revision(0), 2..3, "").err(), Some(Error::Stale));
    assert_eq!(doc.undo(Revision(0)), Err(Error::Stale));
    assert_eq!(doc.redo(Revision(0)), Err(Error::Stale));
    let reversed = std::ops::Range { start: 3, end: 1 };
    for range in [2..3, 0..2, 2..2, 0..usize::MAX, reversed] {
        assert_eq!(
            doc.replace(revision, range, "test").err(),
            Some(Error::InvalidRange)
        );
    }
    let (same, retired) = doc.replace(revision, 1..3, "ø")?;
    assert_eq!(
        same,
        EditOutcome {
            revision,
            delta: None
        }
    );
    assert_eq!(retired.len(), 0);
    assert!(!doc.can_undo() && doc.can_redo());
    assert_eq!(doc.redo(revision)?.delta, delete.delta);
    doc.undo(Revision(5))?;
    let (branch, retired) = doc.replace(Revision(6), 1..3, "å")?;
    assert_eq!(branch.revision, Revision(7));
    assert_eq!(
        branch.delta,
        Some(Delta {
            old: 1..3,
            new: 1..3
        })
    );
    assert!(doc.can_undo() && !doc.can_redo());
    assert_eq!(doc.redo(branch.revision), Err(Error::EmptyHistory));
    assert_eq!(retired.len(), 2);
    assert!(deleted.upgrade().is_some());
    drop(retired);
    assert!(deleted.upgrade().is_none());
    assert_eq!(
        doc.content().root().chunks(0..4)?.collect::<String>(),
        "aåz"
    );
    assert_eq!(doc.undo(branch.revision)?.delta, branch.delta);
    assert!(Arc::ptr_eq(&initial.entry, &doc.content().entry));
    assert_eq!(doc.redo(doc.revision())?.delta, branch.delta);
    Ok(())
}

#[test]
fn saturated_retirement_preserves_history_until_worker_releases_the_branch() -> Result<(), Error> {
    struct Permit<'a> {
        busy: &'a AtomicBool,
        detached: Weak<Entry<TypingRoot>>,
    }

    impl Drop for Permit<'_> {
        fn drop(&mut self) {
            assert!(self.detached.upgrade().is_none());
            assert!(self.busy.swap(false, Ordering::SeqCst));
        }
    }

    let busy = AtomicBool::new(false);
    let reserve = |detached| {
        busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Permit {
                busy: &busy,
                detached,
            })
    };

    let mut doc = ResidentDocument::new("a");
    doc.replace(Revision(0), 1..1, "b")?;
    let middle = Arc::downgrade(&doc.content().entry);
    doc.replace(Revision(1), 2..2, "界")?;
    let retained = doc.content();
    doc.undo(Revision(2))?;
    doc.undo(Revision(3))?;
    let (_, first) =
        doc.replace_with_reservation(Revision(4), 1..1, "x", || reserve(middle.clone()))?;
    assert_eq!(first.len(), 2);
    assert!(busy.load(Ordering::SeqCst));
    assert!(middle.upgrade().is_some());

    doc.replace_with_reservation(Revision(5), 2..2, "y", unexpected_reservation)?;
    let tip = Arc::downgrade(&doc.content().entry);
    doc.undo(Revision(6))?;
    let base = doc.content();
    let undo = doc.0.entries.clone();
    assert_eq!(
        doc.replace_with_reservation(base.revision(), 2..2, "z", || reserve(tip.clone()))
            .err(),
        Some(Error::RetirementBusy)
    );
    doc.0.check(&base)?;
    assert_eq!(doc.0.entries.len(), undo.len());
    assert!(
        doc.0
            .entries
            .iter()
            .zip(&undo)
            .all(|(a, b)| Arc::ptr_eq(a, b))
    );
    assert_eq!(doc.0.redo.len(), 1);
    assert!(tip.ptr_eq(&Arc::downgrade(&doc.0.redo[0])));
    assert!(base.root().chunks(0..2)?.eq(["a", "x"]));
    assert_eq!(retained.root().chunks(0..5)?.collect::<String>(), "ab界");

    std::thread::scope(|scope| {
        scope.spawn(move || drop(first));
    });
    assert!(!busy.load(Ordering::SeqCst));
    assert!(middle.upgrade().is_none());
    let (edit, second) =
        doc.replace_with_reservation(base.revision(), 2..2, "z", || reserve(tip))?;
    assert_eq!(edit.revision, Revision(8));
    assert_eq!(second.len(), 1);
    assert!(busy.load(Ordering::SeqCst));
    assert!(!doc.can_redo());
    drop(second);
    assert!(!busy.load(Ordering::SeqCst));
    assert_eq!(
        doc.content().root().chunks(0..3)?.collect::<String>(),
        "axz"
    );
    doc.undo(edit.revision)?;
    assert!(Arc::ptr_eq(&base.entry, &doc.content().entry));
    assert_eq!(retained.root().chunks(0..5)?.collect::<String>(), "ab界");
    Ok(())
}

fn unexpected_reservation() -> Option<()> {
    panic!("only an effective edit with redo needs retirement capacity")
}

#[test]
fn exhaustion_follows_validation_and_equality_but_precedes_empty_history() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("ø");
    let max = Revision(u64::MAX);
    doc.0.revision = max;
    assert_eq!(doc.undo(max), Err(Error::RevisionExhausted));
    assert_eq!(doc.redo(max), Err(Error::RevisionExhausted));
    assert_eq!(doc.undo(Revision(0)), Err(Error::Stale));
    assert_eq!(doc.redo(Revision(0)), Err(Error::Stale));

    let mut doc = ResidentDocument::new("ø");
    doc.0.revision = Revision(u64::MAX - 3);
    doc.replace(doc.revision(), 2..2, "界")?;
    doc.replace(doc.revision(), 0..5, "")?;
    doc.undo(doc.revision())?;
    let base = doc.content();
    assert_eq!(
        doc.replace_with_reservation(Revision(0), 1..2, "", unexpected_reservation)
            .err(),
        Some(Error::Stale)
    );
    assert_eq!(
        doc.replace_with_reservation(max, 1..2, "", unexpected_reservation)
            .err(),
        Some(Error::InvalidRange)
    );
    assert_eq!(
        doc.replace_with_reservation(max, 0..5, "ø界", unexpected_reservation)?
            .0,
        EditOutcome {
            revision: max,
            delta: None
        }
    );
    assert_eq!(
        doc.replace_with_reservation(max, 0..5, "ø海", unexpected_reservation)
            .err(),
        Some(Error::RevisionExhausted)
    );
    assert_eq!(doc.undo(max), Err(Error::RevisionExhausted));
    assert_eq!(doc.redo(max), Err(Error::RevisionExhausted));
    assert!(doc.can_undo() && doc.can_redo());
    doc.0.check(&base)
}

#[test]
fn branch_across_retained_fragments_preserves_directed_reads() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("");
    for _ in 0..32 {
        let end = doc.content().root().len() as usize;
        doc.replace(doc.revision(), end..end, "x🌱")?;
    }
    let tip = doc.content();
    let rev = doc.undo(doc.revision())?.revision;
    // Twelve five-byte insertions fit in the first run. Straddle its end.
    let (same, empty) = doc.replace(rev, 55..65, "x🌱x🌱")?;
    assert_eq!(same.revision, rev);
    assert_eq!(empty.len(), 0);
    assert!(doc.can_redo());
    let (edit, retired) = doc.replace(rev, 55..65, "水")?;
    assert_eq!(retired.len(), 1);
    drop(retired);
    let branch = doc.content();
    assert_eq!(branch.root().utf16_to_byte(34)?, 58);
    assert_eq!(branch.root().byte_to_utf16(58)?, 34);
    assert_eq!(branch.root().utf16_to_byte(36), Err(Error::InvalidRange));
    assert_eq!(tip.root().chunks(0..160)?.count(), 3);
    assert!(tip.root().reverse_chunks(56..61)?.eq(["x", "🌱"]));
    assert!(tip.root().reverse_chunks(76..81)?.eq(["🌱x"]));
    assert!(
        branch
            .root()
            .reverse_chunks(50..63)?
            .eq(["x🌱", "水", "x🌱"])
    );
    doc.undo(edit.revision)?;
    assert_eq!(doc.content().root().utf16_to_byte(39)?, 65);
    doc.redo(doc.revision())?;
    assert_eq!(doc.content().root().utf16_to_byte(34)?, 58);
    Ok(())
}
