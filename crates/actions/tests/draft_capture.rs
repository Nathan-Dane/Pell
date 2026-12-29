//! Draft capture through the real `Session::apply` route. The first group
//! needs no store and runs everywhere. The second writes real drafts into
//! temporary folders, on the systems where the store opens.

use pell_actions::draft::{Protection, Unprotected};
use pell_actions::{EDITABLE_LIMIT, Edit, Session};
use std::io::ErrorKind;

const _: fn() = || {
    fn assert_send_and_sync<T: Send + Sync>() {}
    assert_send_and_sync::<Session>();
};

fn type_at_end(session: &mut Session, value: &str) {
    let end = session.document().content().len_bytes();
    session
        .apply(
            session.snapshot(),
            Edit::Replace {
                range: end..end,
                value,
            },
        )
        .expect("typing continues");
}

#[test]
fn only_a_protected_bounded_session_records() {
    let mut session = Session::bounded("a".into(), 16).expect("bounded");
    type_at_end(&mut session, "b");
    assert_eq!(session.refresh_protection(), None, "nothing by default");

    assert_eq!(
        Session::new(String::new()).protect("").err(),
        Some(Unprotected::Unbounded)
    );
    let mut full = Session::new(String::new())
        .try_bound_fresh(EDITABLE_LIMIT)
        .expect("bound");
    assert_eq!(full.protect("\u{feff}").err(), Some(Unprotected::TooLarge));
    assert!(full.protect("").is_ok());
    assert_eq!(full.protect("").err(), Some(Unprotected::Recording));
}

#[test]
fn typing_never_waits_for_a_stalled_worker() {
    let mut session = Session::bounded(String::new(), 4096).expect("bounded");
    // The worker is never served, so its queue stays full.
    let _worker = session.protect("\u{feff}").expect("protected");
    for _ in 0..500 {
        type_at_end(&mut session, "é");
    }
    let undone = session
        .apply(session.snapshot(), Edit::Undo)
        .expect("Undo still works");
    session
        .apply(undone.snapshot(), Edit::Redo)
        .expect("Redo still works");
    // An identical replacement is not an edit.
    session
        .apply(
            session.snapshot(),
            Edit::Replace {
                range: 0..2,
                value: "é",
            },
        )
        .expect("identical edit");
    assert_eq!(
        session.refresh_protection(),
        Some(Protection {
            durable: None,
            lag: 502,
            owed: true,
            pending: true,
            failure: None,
            ..Protection::default()
        })
    );
    assert_eq!(session.document().content().len_bytes(), 1000);
}

#[test]
fn a_closed_worker_leaves_typing_alone() {
    let mut session = Session::bounded(String::new(), 16).expect("bounded");
    drop(session.protect("").expect("protected"));
    type_at_end(&mut session, "a");
    type_at_end(&mut session, "b");
    let protection = session.refresh_protection().expect("recording");
    assert_eq!(protection.durable, None);
    assert_eq!(protection.lag, 2);
    assert_eq!(protection.failure, Some(ErrorKind::BrokenPipe));
}

/// The store refuses to open outside Linux and macOS.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "draft_capture/support.rs"]
mod support;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod stored {
    use super::support::{BOM, assert_recovers, edit, folder, peek, scratch, text, type_at_end};
    use pell_actions::draft::{DraftStore, Protection, Worker};
    use pell_actions::{Edit, Session};
    use std::fs;
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    /// Serve everything queued, then read the replies.
    fn settle(session: &mut Session, worker: &mut Worker, store: &DraftStore) -> Protection {
        while worker.serve_next(store) {}
        session.refresh_protection().expect("recording")
    }

    /// The draft holds the session's text, with the BOM, at its durable sequence.
    fn assert_live(dir: &Path, session: &mut Session, worker: &mut Worker, store: &DraftStore) {
        let protection = settle(session, worker, store);
        assert_eq!(protection.lag, 0);
        assert_eq!(protection.failure, None);
        let draft = peek(dir, worker.draft().expect("draft exists"));
        assert_eq!(draft.text, format!("{BOM}{}", text(session)));
        assert_eq!(Some(draft.sequence), protection.durable);
    }

    #[test]
    fn opening_and_identical_edits_create_no_draft() {
        let (dir, store) = scratch();
        let mut session = Session::bounded("ab".into(), 16).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");
        edit(
            &mut session,
            Edit::Replace {
                range: 0..1,
                value: "a",
            },
        );
        assert!(!worker.serve_next(&store), "nothing was queued");
        assert_eq!(worker.draft(), None);
        assert_eq!(drafts(dir.path()), 0);
        assert_eq!(
            session.refresh_protection(),
            Some(Protection::default()),
            "nothing to protect"
        );
    }

    #[test]
    fn offsets_follow_the_bom_through_undo_and_redo() {
        let (dir, store) = scratch();
        let mut session = Session::bounded("ø".into(), 64).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");

        type_at_end(&mut session, "€");
        assert_live(dir.path(), &mut session, &mut worker, &store);
        let first = peek(dir.path(), worker.draft().expect("draft")).sequence;
        type_at_end(&mut session, "𝄞");
        assert_live(dir.path(), &mut session, &mut worker, &store);
        assert_eq!(
            peek(dir.path(), worker.draft().expect("draft")).sequence,
            first + 1,
            "an edit follows the checkpoint"
        );
        // Replace the euro sign in the middle, then walk history both ways.
        edit(
            &mut session,
            Edit::Replace {
                range: 2..5,
                value: "a",
            },
        );
        assert_live(dir.path(), &mut session, &mut worker, &store);
        for step in [Edit::Undo, Edit::Undo, Edit::Redo, Edit::Redo, Edit::Undo] {
            edit(&mut session, step);
            assert_live(dir.path(), &mut session, &mut worker, &store);
        }
        assert_eq!(text(&session), "ø€𝄞");

        // Dropping both sides keeps the draft for recovery.
        let draft = worker.draft().expect("draft");
        let durable = session
            .refresh_protection()
            .and_then(|protection| protection.durable)
            .expect("durable");
        drop((session, worker));
        assert_recovers(dir.path(), draft, durable, "\u{feff}ø€𝄞");
    }

    #[test]
    fn missed_edits_resume_only_after_a_checkpoint() {
        let (dir, store) = scratch();
        let mut session = Session::bounded("ø".into(), 64).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");
        // The first edit queues a checkpoint. The next two find the queue full.
        for value in ["1", "2", "3"] {
            type_at_end(&mut session, value);
        }
        assert!(worker.serve_next(&store));
        assert!(
            !worker.serve_next(&store),
            "nothing followed the checkpoint"
        );
        let draft = worker.draft().expect("draft");
        assert_eq!(peek(dir.path(), draft).text, "\u{feff}ø1");

        // Reading the reply finds the gap and queues a new checkpoint.
        let protection = session.refresh_protection().expect("recording");
        assert_eq!(protection.lag, 2);
        assert_live(dir.path(), &mut session, &mut worker, &store);
        assert_eq!(peek(dir.path(), draft).text, "\u{feff}ø123");

        // Edits are deltas again.
        let before = peek(dir.path(), draft).sequence;
        type_at_end(&mut session, "4");
        assert_live(dir.path(), &mut session, &mut worker, &store);
        assert_eq!(peek(dir.path(), draft).sequence, before + 1);
    }

    #[test]
    fn large_edits_are_protected_by_a_checkpoint() {
        let (dir, store) = scratch();
        let mut session = Session::bounded(String::new(), 16 * 1024).expect("bounded");
        let mut worker = session.protect("").expect("protected");
        type_at_end(&mut session, "a");
        settle(&mut session, &mut worker, &store);
        let draft = worker.draft().expect("draft");
        type_at_end(&mut session, &"b".repeat(8192));
        let protection = settle(&mut session, &mut worker, &store);
        let after = peek(dir.path(), draft);
        assert_eq!(after.text, text(&session));
        assert_eq!(Some(after.sequence), protection.durable);
        // A journal is named by its checkpoint's sequence.
        let journal = format!("{:016x}.draft", after.sequence);
        assert!(
            folder(dir.path(), draft).join(journal).exists(),
            "a checkpoint"
        );
    }

    fn drafts(dir: &Path) -> usize {
        fs::read_dir(dir.join("drafts"))
            .expect("store root")
            .filter(|entry| entry.as_ref().is_ok_and(|entry| entry.path().is_dir()))
            .count()
    }

    #[test]
    fn a_failed_checkpoint_keeps_the_last_durable_text_and_typing() {
        let (dir, store) = scratch();
        let mut session = Session::bounded(String::new(), 16 * 1024).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");
        type_at_end(&mut session, "a");
        let durable = settle(&mut session, &mut worker, &store).durable;
        let draft = worker.draft().expect("draft");
        let folder = folder(dir.path(), draft);
        let mode = |bits| fs::set_permissions(&folder, fs::Permissions::from_mode(bits));

        // No new journal can be made. An edit too large to copy needs one.
        mode(0o500).expect("read-only draft folder");
        type_at_end(&mut session, &"b".repeat(8192));
        let protection = settle(&mut session, &mut worker, &store);
        assert_eq!(protection.durable, durable, "the last durable text stays");
        assert_eq!(protection.failure, Some(ErrorKind::PermissionDenied));
        assert_eq!(protection.lag, 1);

        // Typing and history go on. Each retry fails the same way.
        type_at_end(&mut session, "c");
        let undone = edit(&mut session, Edit::Undo);
        assert!(undone.delta().is_some());
        let protection = settle(&mut session, &mut worker, &store);
        assert_eq!(protection.durable, durable);
        assert_eq!(protection.failure, Some(ErrorKind::PermissionDenied));
        assert_eq!(protection.lag, 3);
        assert_eq!(peek(dir.path(), draft).text, "\u{feff}a");

        // Once the folder is writable again, a retry needs no further edit.
        mode(0o700).expect("writable draft folder");
        assert_eq!(
            session.refresh_protection().map(|p| p.failure),
            Some(Some(ErrorKind::PermissionDenied))
        );
        assert_live(dir.path(), &mut session, &mut worker, &store);
    }

    #[test]
    fn a_reply_after_close_is_dropped_and_the_draft_stays() {
        let (dir, store) = scratch();
        let mut session = Session::bounded("x".into(), 16).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");
        type_at_end(&mut session, "y");
        drop(session);
        assert!(
            worker.serve_next(&store),
            "the queued checkpoint is written"
        );
        let draft = worker.draft().expect("draft");
        drop(worker);
        assert_recovers(dir.path(), draft, 1, "\u{feff}xy");
    }

    #[test]
    fn worker_disconnect_keeps_an_unread_durable_reply_and_editing_continues() {
        let (dir, store) = scratch();
        let mut session = Session::bounded("x".into(), 16).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");
        type_at_end(&mut session, "y");
        assert!(worker.serve_next(&store));
        session.refresh_protection();
        type_at_end(&mut session, "z");
        assert!(worker.serve_next(&store));
        let draft = worker.draft().expect("draft");
        // The last durable reply is still unread when the worker stops.
        drop(worker);

        let last = session.refresh_protection().expect("protected");
        assert_eq!(last.durable, Some(2));
        assert_eq!(last.draft, Some(draft));
        assert_eq!(last.lag, 0);
        assert_eq!(last.failure, Some(ErrorKind::BrokenPipe));
        type_at_end(&mut session, "!");
        assert_eq!(text(&session), "xyz!");
        assert_eq!(
            session.refresh_protection(),
            Some(Protection { lag: 1, ..last })
        );
        assert_recovers(dir.path(), draft, 2, "\u{feff}xyz");
    }

    #[test]
    fn a_worker_thread_catches_up_without_another_edit() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let root = dir.path().join("drafts");
        let mut session = Session::bounded(String::new(), 4096).expect("bounded");
        let mut worker = session.protect(BOM).expect("protected");
        type_at_end(&mut session, "ø");
        assert!(!root.exists(), "input needs no open store");
        let (worker, sequence, expected) = thread::scope(|scope| {
            let mut session = session;
            let writer = scope.spawn(move || {
                let store = DraftStore::open(&root, 4).expect("store");
                worker.run(&store);
                worker
            });
            for index in 1..300 {
                if index % 7 == 6 {
                    edit(&mut session, Edit::Undo);
                } else {
                    type_at_end(&mut session, "ø");
                }
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            let sequence = loop {
                let protection = session.refresh_protection().expect("recording");
                assert_eq!(protection.failure, None);
                if protection.lag == 0 {
                    break protection.durable.expect("durable");
                }
                assert!(Instant::now() < deadline, "caught up: {protection:?}");
                thread::sleep(Duration::from_millis(2));
            };
            let expected = text(&session);
            // Closing the session ends the worker's loop.
            drop(session);
            (writer.join().expect("worker"), sequence, expected)
        });
        let draft = worker.draft().expect("draft");
        drop(worker);
        assert_recovers(dir.path(), draft, sequence, &format!("{BOM}{expected}"));
    }
}
