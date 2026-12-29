//! Draft checkpoints and saves share the process-wide disposal lane. A
//! checkpoint may take one transient slot at full admission and leaves the
//! other seven to saves and edits that retire redo. Its own binary because
//! DocumentResources is process-wide, and the refusals here are real.
//!
//! Every test fills admission first. A fresh lane then has exactly the eight
//! transient slots free, because nothing has been released yet. Released slots
//! return through the disposal thread, so waits poll a condition with a deadline.

// The store refuses to open outside Linux and macOS.
#![cfg(any(target_os = "linux", target_os = "macos"))]

#[path = "draft_capture/support.rs"]
mod support;

use pell_actions::draft::{DraftStore, RestoreError, Worker};
use pell_actions::{DocumentResources, Edit, Rejection, SavedText, Session};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use support::{BOM, assert_recovers, edit, folder, peek, scratch, text, type_at_end};

/// Free slots at full admission, matching the private TRANSIENT_SLOTS.
const TRANSIENT_SLOTS: usize = 8;

/// DocumentResources is process-wide, so these tests take turns.
fn serial() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Wait on a condition, never on elapsed time alone.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

/// Park empty tabs until admission refuses. `kept` are already open.
fn fill_admission(kept: usize) -> Vec<Session> {
    let mut open = Vec::new();
    while let Ok(other) = Session::bounded(String::new(), 16) {
        open.push(other);
    }
    assert!(kept + open.len() > TRANSIENT_SLOTS, "admission filled");
    open
}

/// Admission leaves all eight transient slots, so while it refuses, every
/// tab is still open and no slot was freed by closing one.
fn assert_admission_full() {
    assert_eq!(
        Session::bounded(String::new(), 16).err(),
        Some(Rejection::Busy)
    );
}

/// Take `count` saves, waiting for slots that are still being released.
fn saves(holder: &Session, count: usize) -> Vec<SavedText> {
    let mut held = Vec::with_capacity(count);
    eventually(&format!("{count} saves capture"), || {
        match holder.capture() {
            Ok(save) => held.push(save),
            Err(Rejection::Busy) => {}
            Err(other) => panic!("save refused: {other:?}"),
        }
        held.len() == count
    });
    held
}

/// Retry and write until everything typed is durable.
fn catch_up(session: &mut Session, worker: &mut Worker, store: &DraftStore) {
    eventually("protection catches up", || {
        session.refresh_protection();
        while worker.serve_next(store) {}
        let protection = session.refresh_protection().expect("recording");
        assert_eq!(protection.failure, None);
        protection.lag == 0
    });
}

/// After the session and worker are gone, a fresh lease recovers `expected`.
fn assert_kept(mut session: Session, worker: Worker, dir: &Path, expected: &str) {
    let durable = session
        .refresh_protection()
        .and_then(|protection| protection.durable)
        .expect("durable");
    let draft = worker.draft().expect("draft exists");
    drop((session, worker));
    assert_recovers(dir, draft, durable, &format!("{BOM}{expected}"));
}

#[test]
fn restore_refuses_full_admission_without_starting_a_copy() {
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let (dir, store) = scratch();
    let mut session = Session::bounded(String::new(), 64).expect("session");
    let mut worker = session.protect(BOM).expect("protected");
    type_at_end(&mut session, "original");
    assert!(worker.serve_next(&store));
    let original = worker.draft().expect("checkpoint");
    drop(worker);
    let path = folder(dir.path(), original).join("0000000000000001.draft");
    let bytes = fs::read(&path).expect("original journal");
    let open = fill_admission(1);
    assert_admission_full();

    assert!(matches!(
        store.restore(original),
        Err(RestoreError::Admission(Rejection::Busy))
    ));
    let drafts = dir.path().join("drafts");
    let folders: Vec<_> = fs::read_dir(drafts)
        .expect("temporary store")
        .map(|entry| entry.expect("store entry"))
        .filter(|entry| entry.file_type().expect("entry type").is_dir())
        .map(|entry| entry.path())
        .collect();
    assert_eq!(folders, [folder(dir.path(), original)]);
    assert_eq!(fs::read(path).expect("original journal"), bytes);
    assert_recovers(dir.path(), original, 1, "\u{feff}original");
    drop((open, session));
    resources.shutdown().expect("shutdown");
}

#[test]
fn save_takes_the_last_slot_beside_one_checkpoint() {
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let (dir, store) = scratch();
    let mut first = Session::bounded("a".into(), 64).expect("first");
    let mut second = Session::bounded("b".into(), 64).expect("second");
    let mut first_worker = first.protect(BOM).expect("protected");
    let mut second_worker = second.protect(BOM).expect("protected");
    let open = fill_admission(2);
    assert_admission_full();

    // One checkpoint fits at full admission. A second, from any session, does not.
    type_at_end(&mut first, "1");
    type_at_end(&mut second, "2");
    assert!(
        !second_worker.serve_next(&store),
        "second checkpoint refused"
    );

    // Six saves leave one slot. A checkpoint still yields it, and Save takes it.
    let mut held = saves(&open[0], TRANSIENT_SLOTS - 2);
    second.refresh_protection();
    assert!(
        !second_worker.serve_next(&store),
        "checkpoint yields the slot"
    );
    held.extend(saves(&open[0], 1));
    assert_eq!(open[0].capture().err(), Some(Rejection::Busy), "lane full");
    assert_eq!(
        second.refresh_protection().map(|p| (p.lag, p.failure)),
        Some((1, None)),
        "lag, not failure"
    );

    // The first checkpoint was queued all along.
    assert!(first_worker.serve_next(&store));
    drop(held);
    catch_up(&mut second, &mut second_worker, &store);
    first.refresh_protection();
    assert_kept(first, first_worker, dir.path(), "a1");
    assert_kept(second, second_worker, dir.path(), "b2");
    drop(open);
    resources.shutdown().expect("shutdown");
}

#[test]
fn busy_checkpoint_retries_after_saves_drain_without_another_edit() {
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let (dir, store) = scratch();
    let mut session = Session::bounded("ø".into(), 4096).expect("session");
    let mut worker = session.protect(BOM).expect("protected");
    let open = fill_admission(1);
    type_at_end(&mut session, "1");
    catch_up(&mut session, &mut worker, &store);

    // Saves hold every slot. "2" is queued as an edit, the queue is full for
    // the rest and their checkpoint is refused. Typing continues.
    let held = saves(&open[0], TRANSIENT_SLOTS);
    for value in ["2", "€", "𝄞"] {
        type_at_end(&mut session, value);
    }
    while worker.serve_next(&store) {}
    let protection = session.refresh_protection().expect("recording");
    assert!(!worker.serve_next(&store), "checkpoint refused");
    assert_eq!(protection.lag, 2);
    assert_eq!(protection.failure, None, "lag, not failure");
    let draft = worker.draft().expect("draft exists");
    assert_eq!(peek(dir.path(), draft).text, "\u{feff}ø12");

    // Saves finish, no tab closes and nothing is typed. The checkpoint
    // resumes in a returned slot.
    drop(held);
    eventually("checkpoint retries after saves drain", || {
        assert_admission_full();
        session.refresh_protection();
        worker.serve_next(&store)
    });
    catch_up(&mut session, &mut worker, &store);
    assert_eq!(text(&session), "ø12€𝄞");
    assert_kept(session, worker, dir.path(), "ø12€𝄞");
    drop(open);
    resources.shutdown().expect("shutdown");
}

#[test]
fn two_sessions_take_turns_for_one_checkpoint_at_full_admission() {
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let (dir, store) = scratch();
    let mut left = Session::bounded("a".into(), 64).expect("left");
    let mut right = Session::bounded("b".into(), 64).expect("right");
    let mut left_worker = left.protect(BOM).expect("protected");
    let mut right_worker = right.protect(BOM).expect("protected");
    let open = fill_admission(2);

    // Both start a draft and keep typing. Only the left checkpoint fits.
    for (left_value, right_value) in [("1", "2"), ("3", "4")] {
        type_at_end(&mut left, left_value);
        type_at_end(&mut right, right_value);
    }
    right.refresh_protection();
    assert!(!right_worker.serve_next(&store), "right is refused");

    // A save still captures while the left checkpoint is pending.
    drop(saves(&open[0], TRANSIENT_SLOTS - 1));

    // Writing the left checkpoint returns its slot. The left session is now
    // behind and must queue again, so the sessions take turns.
    assert!(left_worker.serve_next(&store));
    let mut turns = Vec::new();
    eventually("both sessions catch up", || {
        let mut caught_up = true;
        for (name, session, worker) in [
            ("left", &mut left, &mut left_worker),
            ("right", &mut right, &mut right_worker),
        ] {
            session.refresh_protection();
            if worker.serve_next(&store) {
                turns.push(name);
            }
            let protection = session.refresh_protection().expect("recording");
            caught_up &= protection.lag == 0;
        }
        caught_up
    });
    assert!(turns.contains(&"right"), "right was not starved: {turns:?}");
    assert_kept(left, left_worker, dir.path(), "a13");
    assert_kept(right, right_worker, dir.path(), "b24");
    drop(open);
    resources.shutdown().expect("shutdown");
}

#[test]
fn save_and_edit_retiring_redo_work_beside_one_live_checkpoint() {
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let (dir, store) = scratch();
    let mut writer = Session::bounded("x".into(), 64).expect("writer");
    let mut other = Session::bounded("y".into(), 64).expect("other");
    let mut writer_worker = writer.protect(BOM).expect("protected");
    let mut other_worker = other.protect(BOM).expect("protected");
    let open = fill_admission(2);

    // The other session's checkpoint stays queued with its worker idle, so
    // the writer's checkpoints are refused while it types and undoes.
    type_at_end(&mut other, "1");
    type_at_end(&mut writer, "a");
    type_at_end(&mut writer, "b");
    edit(&mut writer, Edit::Undo);
    assert!(writer.document().can_redo());
    assert!(!writer_worker.serve_next(&store), "writer refused");

    // Six saves leave one slot. The edit after Undo needs it to retire redo.
    let held = saves(&open[0], TRANSIENT_SLOTS - 2);
    type_at_end(&mut writer, "c");
    assert!(!writer.document().can_redo(), "redo retired");
    assert_eq!(text(&writer), "xac");
    let protection = writer.refresh_protection().expect("recording");
    assert_eq!((protection.lag, protection.failure), (4, None));

    // Once the retired branch is destroyed, Save captures beside the checkpoint.
    let mut save = None;
    eventually("retired branch returns its slot", || {
        save = writer.capture().ok();
        save.is_some()
    });
    drop((save, held));

    assert!(other_worker.serve_next(&store));
    catch_up(&mut writer, &mut writer_worker, &store);
    other.refresh_protection();
    assert_kept(writer, writer_worker, dir.path(), "xac");
    assert_kept(other, other_worker, dir.path(), "y1");
    drop(open);
    resources.shutdown().expect("shutdown");
}

#[test]
fn a_closed_worker_returns_its_checkpoint_slot() {
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let (dir, store) = scratch();
    let mut closed = Session::bounded("ø".into(), 64).expect("session");
    let mut waiting = Session::bounded("w".into(), 64).expect("session");
    let closed_worker = closed.protect(BOM).expect("protected");
    let mut waiting_worker = waiting.protect(BOM).expect("protected");
    let open = fill_admission(2);

    // The worker never runs. Its queue holds the only checkpoint slot.
    type_at_end(&mut closed, "1");
    type_at_end(&mut waiting, "2");
    assert!(!waiting_worker.serve_next(&store), "refused");

    // Closing the worker discards the queued checkpoint and its reservation.
    drop(closed_worker);
    catch_up(&mut waiting, &mut waiting_worker, &store);
    type_at_end(&mut closed, "3");
    let protection = closed.refresh_protection().expect("recording stopped");
    assert_eq!(protection.durable, None);
    assert_eq!(protection.lag, 2);
    assert_eq!(protection.failure, Some(std::io::ErrorKind::BrokenPipe));
    assert_kept(waiting, waiting_worker, dir.path(), "w2");
    drop((open, closed));
    resources.shutdown().expect("shutdown");
}

#[test]
fn parked_modified_sessions_share_one_slot_and_verify_with_none_free() {
    use pell_actions::OpenId;
    use pell_actions::draft::{Keeper, Setting};
    let _turn = serial();
    let resources = DocumentResources::start().expect("resources");
    let dir = tempfile::tempdir().expect("temporary root");
    let root = dir.path().join("drafts");
    let keeper = Keeper::start(root, || Ok(Setting::On), || {}).expect("keeper");
    let mut sessions =
        ["first", "second"].map(|s| Session::bounded(s.into(), 16).expect("session"));
    let parked = fill_admission(2);
    let held = saves(&sessions[0], TRANSIENT_SLOTS);
    for session in &mut sessions {
        keeper.protect(session, "", "parked", true).expect("record");
        let p = session.refresh_protection().expect("owed");
        assert_eq!(p.lag, 0);
        assert!(p.owed && !p.pending);
        assert!(p.durable.is_none());
        assert_eq!(
            session.secure(1, OpenId::new(), session.snapshot()),
            Err(Rejection::Busy)
        );
    }
    drop(held);
    eventually("parked sessions catch up without typing", || {
        let facts = sessions
            .each_mut()
            .map(|session| session.refresh_protection().expect("record"));
        facts
            .iter()
            .all(|p| p.durable == Some(1) && !p.owed && !p.pending)
    });
    let mut proofs = Vec::new();
    for session in &mut sessions {
        let open = OpenId::new();
        let mut request = None;
        eventually("one slot for Secure", || {
            request = session.secure(1, open, session.snapshot()).ok();
            request.is_some()
        });
        let request = request.expect("queued");
        eventually("read back", || {
            if let Some(proof) = session.secured(request).expect("live") {
                proofs.push(proof);
                true
            } else {
                false
            }
        });
    }
    let held = saves(&sessions[0], TRANSIENT_SLOTS);
    keeper
        .verify_again(&proofs)
        .expect("queued")
        .recv_timeout(Duration::from_secs(5))
        .expect("answer")
        .expect("no checkpoint needed");
    let ids = sessions.each_mut().map(|session| {
        session
            .refresh_protection()
            .expect("record")
            .draft
            .expect("draft")
    });
    drop((held, sessions, parked));
    for (id, expected) in ids.into_iter().zip(["first", "second"]) {
        eventually("lease released", || {
            keeper
                .restore(id)
                .expect("queued")
                .recv_timeout(Duration::from_secs(2))
                .expect("reply")
                .is_ok_and(|copy| text(&copy.session.into_parts().0) == expected)
        });
    }
    resources.shutdown().expect("shutdown");
}
