use super::*;

const BOM: &str = "\u{feff}";

fn capture() -> (Capture, Worker) {
    start(Some(16), "", Revision(0)).expect("a bounded session is protected")
}

fn reply(capture: &Capture, revision: u64, result: Written) -> Reply {
    Reply {
        generation: capture.generation,
        revision: Revision(revision),
        result,
        draft: None,
        written_at: None,
        secure: None,
    }
}

fn insert(capture: &Capture, revision: u64, offset: usize, added: &str) -> Message {
    Message {
        generation: capture.generation,
        revision: Revision(revision),
        secure: None,
        epoch: 0,
        change: Change::Edit {
            range: offset..offset,
            added: added.into(),
        },
    }
}

#[test]
fn disconnect_during_send_drains_replies_before_reporting_failure() {
    let (mut capture, worker) = capture();
    capture.poll();

    worker
        .replies
        .send(reply(&capture, 1, Written::Durable(1)))
        .expect("reply queued after poll");
    drop(worker);
    assert!(!capture.send(insert(&capture, 2, 1, "!")));
    assert_eq!(capture.durable, Some(1));
    assert_eq!(capture.covered, Revision(1));
    assert_eq!(capture.failure, Some(ErrorKind::BrokenPipe));
    assert_eq!(capture.alignment, Alignment::Disconnected);
}

#[test]
fn only_bounded_sessions_that_fit_a_draft_are_protected() {
    assert_eq!(
        start(None, "", Revision(0)).err(),
        Some(Unprotected::Unbounded)
    );
    for limit in [EDITABLE_LIMIT - BOM.len() + 1, usize::MAX] {
        assert_eq!(
            start(Some(limit), BOM, Revision(0)).err(),
            Some(Unprotected::TooLarge)
        );
    }
    assert!(start(Some(EDITABLE_LIMIT - BOM.len()), BOM, Revision(0)).is_ok());
}

#[test]
fn replies_of_another_capture_change_nothing() {
    let (mut ours, _worker) = capture();
    let (theirs, _other) = capture();
    ours.alignment = Alignment::Aligned;
    ours.accept(reply(&theirs, 1, Written::Durable(5)));
    ours.accept(reply(&theirs, 2, Written::Failed(ErrorKind::StorageFull)));
    ours.accept(reply(&theirs, 2, Written::Refused));
    assert_eq!(ours.durable, None);
    assert_eq!(ours.covered, Revision(0));
    assert_eq!(ours.failure, None);
    assert_eq!(ours.alignment, Alignment::Aligned);
}

#[test]
fn late_durable_replies_never_lower_protection() {
    let (mut capture, _worker) = capture();
    capture.accept(reply(&capture, 3, Written::Durable(4)));
    // An older sequence, then an older revision, are both refused.
    capture.accept(reply(&capture, 2, Written::Durable(3)));
    capture.accept(reply(&capture, 2, Written::Durable(9)));
    assert_eq!(capture.durable, Some(4));
    assert_eq!(capture.covered, Revision(3));
}

#[test]
fn failure_is_reported_beside_the_last_durable_sequence() {
    let (mut capture, _worker) = capture();
    capture.alignment = Alignment::Aligned;
    capture.accept(reply(&capture, 1, Written::Durable(1)));
    capture.accept(reply(&capture, 2, Written::Failed(ErrorKind::StorageFull)));
    assert_eq!(capture.durable, Some(1));
    assert_eq!(capture.covered, Revision(1));
    assert_eq!(capture.failure, Some(ErrorKind::StorageFull));
    assert_eq!(capture.alignment, Alignment::Gapped);

    capture.accept(reply(&capture, 3, Written::Durable(3)));
    assert_eq!(capture.failure, None, "protection resumed");
}

#[test]
fn refusals_before_the_queued_checkpoint_need_no_other() {
    let (mut capture, _worker) = capture();
    capture.alignment = Alignment::Aligned;
    capture.checkpoint = Some(Revision(5));
    capture.accept(reply(&capture, 4, Written::Refused));
    capture.accept(reply(&capture, 4, Written::Failed(ErrorKind::Other)));
    assert_eq!(capture.alignment, Alignment::Aligned);
    assert_eq!(capture.failure, Some(ErrorKind::Other));

    for revision in [5, 6] {
        capture.alignment = Alignment::Aligned;
        capture.accept(reply(&capture, revision, Written::Refused));
        assert_eq!(capture.alignment, Alignment::Gapped, "at {revision}");
    }
}

/// The store refuses to open outside Linux and macOS.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn after_a_failed_edit_the_journal_takes_nothing_until_a_checkpoint() {
    use pell_storage::draft::recover;

    let dir = tempfile::Builder::new()
        .prefix("pell-capture-unit-")
        .tempdir()
        .expect("temporary directory");
    let store = DraftStore::open(&dir.path().join("drafts"), 1).expect("store");
    let (mut capture, mut worker) = start(Some(16), BOM, Revision(0)).expect("bounded");
    let journal = worker
        .journal
        .insert(store.0.create("\u{feff}a").expect("draft"));
    let draft = journal.id();

    let mut edit = |revision, range, added: &str| {
        let message = Message {
            generation: capture.generation,
            revision: Revision(revision),
            secure: None,
            epoch: 0,
            change: Change::Edit {
                range,
                added: added.into(),
            },
        };
        capture.queue.try_send(message).expect("queue has room");
        assert!(worker.serve_next(&store));
        let reply = capture
            .replies
            .get_mut()
            .expect("receiver")
            .try_recv()
            .expect("one reply");
        assert_eq!(reply.revision, Revision(revision));
        reply.result
    };
    assert!(matches!(edit(1, 4..4, "b"), Written::Durable(2)));
    // A range past the text fails, and a valid edit after it is not written.
    assert!(matches!(
        edit(2, 9..9, "x"),
        Written::Failed(ErrorKind::InvalidInput)
    ));
    assert!(matches!(edit(3, 5..5, "c"), Written::Refused));

    drop(worker);
    let folder = dir
        .path()
        .join("drafts")
        .join(format!("{:032x}", u128::from_be_bytes(draft.0)));
    let bytes = std::fs::read(folder.join(format!("{:016x}.draft", 1))).expect("journal");
    let prefix = recover(&bytes, draft, 1, 16).expect("verified");
    assert_eq!(prefix.text, "\u{feff}ab");
    assert_eq!(prefix.sequence, 2);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_same_text_checkpoint_refusal_blocks_queued_edits_until_success() {
    use std::fs;

    let dir = tempfile::tempdir().expect("temporary directory");
    let root = dir.path().join("drafts");
    let store = DraftStore::open(&root, 1).expect("store");
    let (mut capture, mut worker) = capture();
    assert_eq!(worker.write_checkpoint(&store.0, "a").expect("first"), 1);
    let draft = worker.journal.as_ref().expect("journal").id();
    let folder = root.join(format!("{:032x}", u128::from_be_bytes(draft.0)));
    let stale = folder.join("0000000000000001.draft");
    fs::rename(&stale, dir.path().join("original")).expect("move original aside");
    fs::write(&stale, b"unrelated").expect("replace at stale name");
    assert_eq!(worker.write_checkpoint(&store.0, "ab").expect("second"), 2);

    // The edit arrives while the same-text checkpoint is in flight.
    assert!(capture.send(insert(&capture, 4, 2, "!")));
    let failure = worker
        .write_checkpoint(&store.0, "ab")
        .expect_err("stale name");
    assert_eq!(failure.kind(), ErrorKind::AlreadyExists);
    assert!(worker.serve_next(&store));
    let reply = capture
        .replies
        .get_mut()
        .expect("receiver")
        .try_recv()
        .expect("edit reply");
    assert!(matches!(reply.result, Written::Refused));
    assert_eq!(worker.journal.as_ref().expect("journal").durable(), 2);
    assert_eq!(fs::read(&stale).expect("replacement kept"), b"unrelated");

    // Verify the exact same edit would have been accepted by Storage.
    let journal = worker.journal.as_mut().expect("journal");
    assert_eq!(
        journal.append(2..2, "!").expect("storage accepts edit"),
        Some(3)
    );
    assert_eq!(journal.sync().expect("storage syncs edit"), 3);

    fs::rename(&stale, dir.path().join("replacement")).expect("clear the stale name");
    assert_eq!(
        worker.write_checkpoint(&store.0, "ab!").expect("realigned"),
        4
    );
    assert!(capture.send(insert(&capture, 5, 3, "?")));
    assert!(worker.serve_next(&store));
    capture.poll();
    assert_eq!(capture.durable, Some(5));
    assert_eq!(capture.failure, None);
    drop(worker);
    let recovered = store
        .0
        .recover(draft)
        .expect("recovery")
        .prefix
        .expect("checkpoint");
    assert_eq!(recovered.text, "ab!?");
    assert_eq!(recovered.sequence, 5);
}
