use super::*;
use crate::pieces::Source;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

fn added(bytes: &[u8]) -> Tree {
    Tree::added(bytes.into()).expect("small payload")
}

fn splice(remove: Range<u64>, bytes: &[u8]) -> Splice {
    Splice {
        remove,
        insert: vec![bytes.into()],
    }
}

fn bytes(snapshot: &Snapshot<Tree>) -> Result<Vec<u8>, Error> {
    let root = &snapshot.entry.root;
    let mut result = Vec::new();
    root.read(0..root.len(), &mut |chunk| match chunk {
        Chunk::Bytes(slice) => result.extend_from_slice(slice),
        Chunk::Hole(_) => panic!("expected dense fixture"),
    })?;
    Ok(result)
}

fn edit(history: &mut History<Tree>, changes: &[Splice]) -> Result<Outcome<Arc<[Delta]>>, Error> {
    let prepared = history.snapshot().prepare(changes)?;
    let (outcome, retired) = history.commit(prepared)?;
    drop(retired);
    Ok(outcome)
}

#[test]
fn interior_edit_shares_the_opposite_branch_and_seam_edits_still_apply() -> Result<(), Error> {
    let left = added(b"a").join(&added(b"b"))?;
    let right = added(b"cde").join(&added(b"f"))?;
    let mut history = History::new(left.join(&right)?);
    let outcome = edit(&mut history, &[splice(3..4, b"XY")])?;
    assert_eq!(
        outcome.changes[0],
        Delta {
            old: 3..4,
            new: 3..5
        }
    );
    let edited = history.snapshot();
    let (shared, _) = edited.entry.root.children();
    assert!(Arc::ptr_eq(
        shared.0.as_ref().expect("left branch"),
        left.0.as_ref().expect("original branch")
    ));
    edit(&mut history, &[splice(3..3, b"!")])?;
    assert_eq!(bytes(&history.snapshot())?, b"abc!XYef");
    assert_eq!(bytes(&edited)?, b"abcXYef");
    Ok(())
}

#[test]
fn one_step_maps_ordered_changes_in_both_directions() -> Result<(), Error> {
    let mut history = History::new(added(b"abcdef"));
    let original = history.snapshot();
    assert!(original.entry.edge.forward.is_empty());
    assert!(original.entry.edge.inverse.is_empty());
    let outcome = edit(
        &mut history,
        &[
            splice(1..3, b"X"),
            splice(1..1, b"1"),
            Splice {
                remove: 1..1,
                insert: vec![b"2"[..].into(), b"3"[..].into()],
            },
            splice(3..4, b""),
            splice(5..6, &[0xff, 0]),
        ],
    )?;
    let edited = history.snapshot();
    assert!(Arc::ptr_eq(&outcome.changes, &edited.entry.edge.forward));
    assert_eq!(bytes(&edited)?, b"a123Xe\xff\0");
    assert_eq!(
        (outcome.previous, outcome.revision),
        (Revision(0), Revision(1))
    );
    assert_eq!(
        &*outcome.changes,
        &[
            Delta {
                old: 1..1,
                new: 1..2
            },
            Delta {
                old: 1..1,
                new: 2..4
            },
            Delta {
                old: 1..3,
                new: 4..5
            },
            Delta {
                old: 3..4,
                new: 5..5
            },
            Delta {
                old: 5..6,
                new: 6..8
            },
        ]
    );
    let undo = history.undo(&edited)?;
    assert!(Arc::ptr_eq(&undo.changes, &edited.entry.edge.inverse));
    assert_eq!((undo.previous, undo.revision), (Revision(1), Revision(2)));
    assert_eq!(undo.changes.len(), outcome.changes.len());
    for (a, b) in undo.changes.iter().zip(outcome.changes.iter()) {
        assert_eq!(a.old, b.new);
        assert_eq!(a.new, b.old);
    }
    assert!(Arc::ptr_eq(&original.entry, &history.snapshot().entry));
    assert_eq!(history.undo(&history.snapshot()), Err(Error::EmptyHistory));
    let redo = history.redo(&history.snapshot())?;
    assert_eq!((redo.previous, redo.revision), (Revision(2), Revision(3)));
    assert!(Arc::ptr_eq(&redo.changes, &outcome.changes));
    assert!(Arc::ptr_eq(&edited.entry, &history.snapshot().entry));
    Ok(())
}

#[test]
fn captured_entry_and_revision_are_both_required_even_for_no_ops() -> Result<(), Error> {
    for root in [Tree::default(), added(b"shared")] {
        let mut history = History::new(root.clone());
        let mut foreign = History::new(root);
        let before = history.snapshot();
        let change = [splice(0..0, b"x")];
        for changes in [&change[..], &[]] {
            assert!(matches!(
                foreign.commit(before.clone().prepare(changes)?),
                Err(Error::Stale)
            ));
        }
        let pending = before.clone().prepare(&change)?;
        let identical = before.clone().prepare(&[])?;
        edit(&mut history, &change)?;
        assert_eq!(history.undo(&before), Err(Error::Stale));
        assert!(matches!(history.commit(identical), Err(Error::Stale)));
        history.undo(&history.snapshot())?;
        assert!(matches!(history.commit(pending), Err(Error::Stale)));
        assert_eq!(history.redo(&before), Err(Error::Stale));
        assert_eq!(history.redo(&history.snapshot())?.revision, Revision(3));
    }
    Ok(())
}

#[test]
fn rejected_and_identical_batches_preserve_redo_until_a_real_branch() -> Result<(), Error> {
    let mut history = History::new(added(b"abcde"));
    edit(&mut history, &[splice(0..5, b"")])?;
    history.undo(&history.snapshot())?;
    let base = history.snapshot();
    for invalid in [0..0, 1..2, 2..2, 2..4, 5..6, Range { start: 5, end: 4 }] {
        assert_eq!(
            edit(&mut history, &[splice(1..3, b"x"), splice(invalid, b"y")]),
            Err(Error::InvalidRange)
        );
    }
    for changes in [
        vec![],
        vec![splice(1..3, b"bc")],
        vec![splice(1..1, b"b"), splice(1..2, b"")],
        vec![splice(0..2, b"a"), splice(2..4, b"bcd")],
    ] {
        let outcome = edit(&mut history, &changes)?;
        assert!(outcome.changes.is_empty());
        assert_eq!(outcome.revision, base.revision);
        assert!(Arc::ptr_eq(&base.entry, &history.snapshot().entry));
    }
    history.redo(&base)?;
    history.undo(&history.snapshot())?;
    edit(&mut history, &[splice(0..0, b"a"), splice(3..4, b"")])?;
    assert_eq!(bytes(&history.snapshot())?, b"aabce");
    assert_eq!(history.redo(&history.snapshot()), Err(Error::EmptyHistory));
    Ok(())
}

#[test]
fn exhausted_revision_cannot_move_or_discard_history() -> Result<(), Error> {
    let mut history = History::new(added(b"a"));
    history.revision = Revision(u64::MAX - 3);
    edit(&mut history, &[splice(1..1, b"b")])?;
    edit(&mut history, &[splice(2..2, b"c")])?;
    history.undo(&history.snapshot())?;
    let base = history.snapshot();
    let redo = history.redo[0].clone();
    assert_eq!(
        edit(&mut history, &[splice(0..2, b"ab")])?.revision,
        Revision(u64::MAX)
    );
    assert_eq!(
        edit(&mut history, &[splice(0..2, b"x")]),
        Err(Error::RevisionExhausted)
    );
    assert_eq!(history.undo(&base), Err(Error::RevisionExhausted));
    assert_eq!(history.redo(&base), Err(Error::RevisionExhausted));
    assert!(Arc::ptr_eq(&base.entry, &history.snapshot().entry));
    assert!(Arc::ptr_eq(&redo, &history.redo[0]));
    Ok(())
}

#[test]
fn cancellation_stops_between_inverse_and_shifted_reads_and_preserves_redo() -> Result<(), Error> {
    struct Tiny(AtomicUsize);
    impl Source for Tiny {
        fn prefix(&self, _: Range<u64>) -> Result<(u64, Chunk<'_>), Error> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok((1, Chunk::Bytes(b"a")))
        }
    }

    let source = Arc::new(Tiny(AtomicUsize::new(0)));
    let mut history = History::new(Tree::original(source.clone(), 1, 8));
    edit(&mut history, &[splice(8..8, b"!")])?;
    let tip = history.snapshot();
    history.undo(&tip)?;
    let base = history.snapshot();
    let delete = [splice(0..8, b"")];
    let shift = [splice(0..0, b"a"), splice(7..8, b"")];
    // The shift reads the inverse at 7, then original 0 against the
    // insertion, then original 1 against shifted 0. Stop on either side.
    for (changes, limit) in [(&delete[..], 2), (&shift[..], 3), (&shift[..], 4)] {
        source.0.store(0, Ordering::Relaxed);
        let result = base
            .clone()
            .prepare_cancellable(changes, || source.0.load(Ordering::Relaxed) >= limit);
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(source.0.load(Ordering::Relaxed), limit);
        assert_eq!(history.revision, base.revision);
        assert!(Arc::ptr_eq(history.current(), &base.entry));
        assert!(Arc::ptr_eq(&history.redo[0], &tip.entry));
    }
    history.redo(&base)?;
    assert!(Arc::ptr_eq(history.current(), &tip.entry));
    assert_eq!(bytes(&history.snapshot())?, b"aaaaaaaa!");
    Ok(())
}

#[test]
fn comparison_polls_before_the_first_byte_of_the_next_block() {
    let mut data = vec![0; COMPARE_BYTES * 3];
    data[COMPARE_BYTES] = 1;
    let zeros = vec![0; data.len()];
    let len = data.len() as u64;
    let bytes = Chunk::Bytes(&data);
    for other in [Chunk::Bytes(&zeros), Chunk::Hole(len)] {
        let mut polls = 0;
        let result = equal_prefix(bytes, other, len, &mut || {
            polls += 1;
            if polls == 2 {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(equal_prefix(bytes, other, len, &mut || Ok(())), Ok(false));
    }
    let hole = Chunk::Hole(u64::MAX);
    assert_eq!(
        equal_prefix(hole, hole, u64::MAX, &mut || panic!()),
        Ok(true)
    );
}

#[test]
fn preparation_polls_before_validation_during_batches_and_before_return() {
    let base = History::new(Tree::default()).snapshot();
    let invalid = splice(0..1, b"");
    assert!(matches!(
        base.clone().prepare_cancellable(&[invalid], || true),
        Err(Error::Cancelled)
    ));
    let mut batch: Vec<_> = (0..256).map(|_| splice(0..0, b"a")).collect();
    batch.push(splice(1..2, b""));
    let mut polls = 0;
    assert!(matches!(
        base.clone().prepare_cancellable(&batch, || {
            polls += 1;
            polls == 64
        }),
        Err(Error::Cancelled)
    ));
    let mut started = false;
    assert!(matches!(
        base.prepare_cancellable(&[], || std::mem::replace(&mut started, true)),
        Err(Error::Cancelled)
    ));
}

struct Sparse;
impl Source for Sparse {
    fn prefix(&self, range: Range<u64>) -> Result<(u64, Chunk<'_>), Error> {
        Ok((1, Chunk::Hole(range.end - range.start)))
    }
}

#[test]
fn maximum_length_compares_shifted_holes_without_expanding_them() -> Result<(), Error> {
    let end = u64::MAX;
    let mut history = History::new(Tree::original(Arc::new(Sparse), 1, end));
    for at in [0, end - 1, end] {
        assert_eq!(
            edit(&mut history, &[splice(at..at, &[1])]),
            Err(Error::Overflow)
        );
    }
    for (value, revision) in [(0, 0), (1, 1)] {
        let outcome = edit(
            &mut history,
            &[splice(0..0, &[value]), splice(end - 1..end, b"")],
        )?;
        assert_eq!(outcome.revision, Revision(revision));
        assert_eq!(history.snapshot().entry.root.len(), end);
    }
    Ok(())
}

struct Partial(Result<u64, Error>);
impl Source for Partial {
    fn prefix(&self, range: Range<u64>) -> Result<(u64, Chunk<'_>), Error> {
        let generation = if range.start == 2 { self.0? } else { 1 };
        Ok((generation, Chunk::Bytes(b"a")))
    }
}

#[test]
fn shifted_comparison_checks_every_required_generation() {
    for (generation, expected) in [(1, Ok(Revision(0))), (2, Err(Error::Changed))] {
        let root = Tree::original(Arc::new(Partial(Ok(generation))), 1, 5);
        let mut history = History::new(root);
        let changes = [splice(0..0, b"aa"), splice(3..5, b"")];
        assert_eq!(edit(&mut history, &changes).map(|o| o.revision), expected);
        assert_eq!(history.snapshot().revision, Revision(0));
    }
}

#[test]
fn removed_suffix_must_be_verified_even_after_a_mismatch() -> Result<(), Error> {
    for (response, error) in [
        (Err(Error::Pending), Error::Pending),
        (Err(Error::Unavailable), Error::Unavailable),
        (Ok(2), Error::Changed),
    ] {
        let root = Tree::original(Arc::new(Partial(response)), 1, 3);
        let mut history = History::new(root);
        edit(&mut history, &[splice(3..3, b"!")])?;
        history.undo(&history.snapshot())?;
        let base = history.snapshot();
        for changes in [
            vec![splice(0..3, b"xyz")],
            vec![splice(0..1, b"x"), splice(1..3, b"")],
            vec![splice(0..3, b"")],
        ] {
            assert_eq!(edit(&mut history, &changes), Err(error));
        }
        assert!(Arc::ptr_eq(&base.entry, &history.snapshot().entry));
        history.redo(&base)?;
    }
    Ok(())
}

struct Removable(AtomicBool);
impl Source for Removable {
    fn prefix(&self, _: Range<u64>) -> Result<(u64, Chunk<'_>), Error> {
        if self.0.load(Ordering::Acquire) {
            return Err(Error::Unavailable);
        }
        Ok((1, Chunk::Bytes(b"b")))
    }
}

#[test]
fn history_selects_roots_after_source_loss_and_edits_around_gaps() -> Result<(), Error> {
    let source = Arc::new(Removable(AtomicBool::new(false)));
    let middle = Tree::original(source.clone(), 1, 1);
    let mut history = History::new(added(b"a").join(&middle)?.join(&added(b"c"))?);
    let prepared = history.snapshot().prepare(&[splice(1..2, b"")])?;
    source.0.store(true, Ordering::Release);
    let (_, retired) = history.commit(prepared)?;
    assert!(retired.is_empty());
    history.undo(&history.snapshot())?;
    assert_eq!(bytes(&history.snapshot()), Err(Error::Unavailable));
    assert_eq!(
        edit(&mut history, &[splice(1..2, b"x")]),
        Err(Error::Unavailable)
    );
    assert_eq!(
        edit(&mut history, &[splice(0..0, b"a"), splice(2..3, b"")]),
        Err(Error::Unavailable)
    );
    assert!(
        edit(&mut history, &[splice(0..1, b"a"), splice(2..3, b"c")])?
            .changes
            .is_empty()
    );
    history.redo(&history.snapshot())?;
    assert_eq!(bytes(&history.snapshot())?, b"ac");
    history.undo(&history.snapshot())?;
    edit(&mut history, &[splice(0..1, b"x"), splice(2..3, b"y")])?;
    source.0.store(false, Ordering::Release);
    assert_eq!(bytes(&history.snapshot())?, b"xby");
    Ok(())
}

#[test]
fn branch_transfers_the_redo_allocation_for_release_on_another_thread() -> Result<(), Error> {
    let mut history = History::new(added(b"old"));
    edit(&mut history, &[splice(1..2, b"123")])?;
    let retained = history.snapshot();
    edit(&mut history, &[splice(0..5, b"tip")])?;
    let tip = Arc::downgrade(history.current());
    history.undo(&history.snapshot())?;
    history.undo(&history.snapshot())?;
    let allocation = history.redo.as_ptr();
    let identical = history.snapshot().prepare(&[splice(0..3, b"old")])?;
    let (_, empty) = history.commit(identical)?;
    assert!(empty.is_empty());
    let branch = history.snapshot().prepare(&[splice(0..3, b"new")])?;
    let (_, retired) = history.commit(branch)?;
    assert!(history.redo.is_empty());
    assert_eq!(retired.as_ptr(), allocation);
    assert_eq!(retired.len(), 2);
    assert!(Arc::ptr_eq(&retired[1], &retained.entry));
    assert_eq!(tip.strong_count(), 1);
    thread::spawn(move || drop(retired))
        .join()
        .expect("release branch");
    assert!(tip.upgrade().is_none());
    assert_eq!(bytes(&retained)?, b"o123d");
    assert_eq!(bytes(&history.snapshot())?, b"new");
    Ok(())
}

#[test]
fn retained_reader_survives_branch_truncation() -> Result<(), Error> {
    let mut history = History::new(added(b"old"));
    edit(&mut history, &[splice(1..2, b"123")])?;
    let retained = history.snapshot();
    let barrier = std::sync::Barrier::new(2);
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            barrier.wait();
            for _ in 0..64 {
                assert_eq!(bytes(&retained)?, b"o123d");
            }
            Ok::<_, Error>(())
        });
        barrier.wait();
        history.undo(&history.snapshot())?;
        edit(&mut history, &[splice(0..3, b"new")])?;
        reader.join().expect("reader")?;
        assert_eq!(bytes(&retained)?, b"o123d");
        assert_eq!(bytes(&history.snapshot())?, b"new");
        Ok(())
    })
}
