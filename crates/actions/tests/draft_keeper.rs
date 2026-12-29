#![cfg(any(target_os = "linux", target_os = "macos"))]

use pell_actions::draft::{Keeper, Protection, SecureRequest, Secured, Setting};
use pell_actions::{Edit, OpenId, Rejection, Session, settings};
use pell_storage::draft::store::Store;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(10);

fn receive<T>(rx: Receiver<T>) -> T {
    rx.recv_timeout(WAIT).expect("keeper replied")
}

fn eventually<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "keeper did not catch up");
        thread::sleep(Duration::from_millis(2));
    }
}

fn current(session: &mut Session) -> Protection {
    eventually(|| {
        session.refresh_protection().filter(|p| {
            p.durable.is_some()
                && p.lag == 0
                && !p.owed
                && !p.pending
                && p.failure.is_none()
                && !p.paused
        })
    })
}

fn replace(session: &mut Session, range: std::ops::Range<usize>, value: &str) {
    session
        .apply(session.snapshot(), Edit::Replace { range, value })
        .expect("edit");
}

fn note(keeper: &Keeper, text: &str) -> Session {
    let mut session = Session::bounded(text.into(), 128).expect("session");
    keeper
        .protect(&mut session, "", "note", true)
        .expect("protect");
    session
}

fn secure(session: &mut Session, open: OpenId) -> SecureRequest {
    eventually(|| match session.secure(7, open, session.snapshot()) {
        Ok(request) => Some(request),
        Err(Rejection::Busy) => None,
        Err(other) => panic!("unexpected refusal {other:?}"),
    })
}

fn answer(session: &mut Session, request: SecureRequest) -> Secured {
    eventually(|| session.secured(request).expect("live request"))
}

fn listed(keeper: &Keeper) -> Vec<pell_actions::draft::DraftIdentity> {
    receive(keeper.list().expect("list")).expect("listing").ids
}

fn reopen(root: &Path, protection: Protection, expected: &str) {
    let store = Store::open_existing(root, 128)
        .expect("read")
        .expect("present");
    let id = pell_storage::draft::DraftId(*protection.draft.expect("draft").as_bytes());
    assert!(store.list().expect("list").ids.contains(&id));
    let recovered = eventually(|| store.recover(id).ok());
    assert_eq!(recovered.prefix.expect("text").text, expected);
}

#[test]
fn discovery_and_restore_off_are_reads_and_cleanup_waits_for_writing() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let on = Arc::new(AtomicBool::new(false));
    let enabled = on.clone();
    let keeper = Keeper::start(
        root.clone(),
        move || {
            Ok(if enabled.load(Ordering::Acquire) {
                Setting::On
            } else {
                Setting::Off
            })
        },
        || {},
    )?;
    assert!(listed(&keeper).is_empty());
    assert!(!root.exists());
    let store = Store::open(&root, 128)?;
    let id = store
        .create_with_label("\u{feff}line\r\nnext", "../display only")?
        .id();
    let shell = store.create("removed")?.id();
    let empty = root.join(format!("{:032x}", u128::from_be_bytes(shell.0)));
    fs::remove_file(empty.join("0000000000000001.draft"))?;
    let ids = listed(&keeper);
    assert_eq!(ids.len(), 2);
    let known = ids
        .into_iter()
        .find(|item| item.as_bytes() == &id.0)
        .expect("listed");
    let preview = receive(keeper.preview(known).expect("queued")).expect("preview");
    assert_eq!(preview.first_line, "line");
    assert_eq!(preview.label, "../display only");
    let restored = receive(keeper.restore(known).expect("queued")).expect("restore");
    assert_eq!(restored.label, preview.label);
    let (mut session, prefix) = restored.session.into_parts();
    keeper
        .protect(&mut session, prefix, &restored.label, true)
        .expect("record");
    eventually(|| {
        session
            .refresh_protection()
            .filter(|p| p.paused && p.owed && !p.pending)
    });
    assert!(empty.exists());
    assert_eq!(listed(&keeper).len(), 2);
    on.store(true, Ordering::Release);
    keeper.check_setting();
    let p = current(&mut session);
    assert!(p.written_at.is_some());
    assert!(!empty.exists());
    assert_eq!(listed(&keeper).len(), 2);
    drop(session);
    reopen(&root, p, "\u{feff}line\r\nnext");
    assert_eq!(
        store.recover(id)?.prefix.expect("source").text,
        "\u{feff}line\r\nnext"
    );
    Ok(())
}

#[test]
fn first_edit_of_a_paused_restored_copy_notices_an_external_enable() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let store = Store::open(&root, 128)?;
    let source = store.create("\u{feff}line\r\n")?.id();
    let on = Arc::new(AtomicBool::new(false));
    let enabled = on.clone();
    let keeper = Keeper::start(
        root.clone(),
        move || {
            Ok(if enabled.load(Ordering::Acquire) {
                Setting::On
            } else {
                Setting::Off
            })
        },
        || {},
    )?;
    let id = listed(&keeper)[0];
    let copy = receive(keeper.restore(id).expect("queued")).expect("restored");
    let (mut session, prefix) = copy.session.into_parts();
    keeper
        .protect(&mut session, prefix, "", true)
        .expect("attached");
    eventually(|| {
        session
            .refresh_protection()
            .filter(|p| p.paused && p.owed && !p.pending)
    });
    // Drain the attachment trigger while still Off.
    assert_eq!(listed(&keeper), [id]);
    on.store(true, Ordering::Release);
    replace(&mut session, 0..4, "edited");
    let protected = current(&mut session);
    assert_ne!(protected.draft, Some(id));
    drop(session);
    reopen(&root, protected, "\u{feff}edited\r\n");
    assert_eq!(
        store.recover(source)?.prefix.expect("original").text,
        "\u{feff}line\r\n"
    );
    Ok(())
}

#[test]
fn only_successful_missing_or_unset_settings_inherit_the_build_default() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().canonicalize()?.join("settings.toml");
    let read = || settings::draft_recovery(settings::read(&path));
    assert_eq!(read()?, Setting::Default);
    for (text, expected) in [
        ("version=1\n", Setting::Default),
        ("version=1\ndraft_recovery=true\n", Setting::On),
        ("version=1\ndraft_recovery=false\n", Setting::Off),
        ("version=1\ndraft_recovery='future'\n", Setting::Off),
    ] {
        fs::write(&path, text)?;
        assert_eq!(read()?, expected);
        assert_eq!(fs::read_to_string(&path)?, text);
    }
    let unavailable = settings::ReadError::Unavailable(ErrorKind::NotFound.into());
    let error = settings::draft_recovery(Err(unavailable)).expect_err("failed path lookup");
    assert_ne!(error.kind(), ErrorKind::NotFound);
    Ok(())
}

#[test]
fn failed_settings_reads_pause_writes_until_an_external_repair() -> io::Result<()> {
    use settings::ReadError;

    for bytes in [b"version=".as_slice(), b"\xff"] {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().canonicalize()?;
        let root = folder.join("drafts");
        let path = folder.join("settings.toml");
        fs::write(&path, bytes)?;
        let read = settings::read(&path);
        if bytes == b"version=" {
            assert!(matches!(&read, Err(ReadError::Invalid(_))));
        } else {
            assert!(matches!(
                &read,
                Err(ReadError::Unavailable(error)) if error.kind() == ErrorKind::InvalidData
            ));
        }
        let error = settings::draft_recovery(read).expect_err("bad settings");
        assert_ne!(error.kind(), ErrorKind::NotFound);
        let file = path.clone();
        let keeper = Keeper::start(
            root.clone(),
            move || settings::draft_recovery(settings::read(&file)),
            || {},
        )?;
        let mut session = note(&keeper, "pending");
        eventually(|| {
            session
                .refresh_protection()
                .filter(|p| p.paused && p.owed && !p.pending)
        });
        assert!(!root.exists());
        assert_eq!(fs::read(&path)?, bytes);

        fs::write(&path, "version=1\ndraft_recovery=true\n")?;
        assert_eq!(
            settings::draft_recovery(settings::read(&path))?,
            Setting::On
        );
        keeper.check_setting();
        let protected = current(&mut session);
        fs::write(&path, "version=1\ndraft_recovery=false\n")?;
        replace(&mut session, 0..7, "private");
        eventually(|| {
            session
                .refresh_protection()
                .filter(|p| p.paused && !p.pending)
        });
        drop(session);
        reopen(&root, protected, "pending");
    }
    Ok(())
}

#[test]
fn missing_explicit_and_unreadable_settings_are_checked_on_the_worker() -> io::Result<()> {
    assert_eq!(Setting::Default.enabled(), !cfg!(debug_assertions));
    assert!(Setting::On.enabled());
    assert!(!Setting::Off.enabled());
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    for (kind, paused) in [
        (ErrorKind::NotFound, cfg!(debug_assertions)),
        (ErrorKind::InvalidData, true),
    ] {
        let keeper = Keeper::start(root.clone(), move || Err(kind.into()), || {})?;
        keeper.check_setting();
        // Wait for the worker to process the trigger.
        eventually(|| {
            let _ = listed(&keeper);
            (keeper.paused() == paused).then_some(())
        });
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let reads = calls.clone();
    let host = thread::current().id();
    let keeper = Keeper::start(
        root.clone(),
        move || {
            assert_ne!(thread::current().id(), host);
            reads.fetch_add(1, Ordering::Relaxed);
            Err(ErrorKind::PermissionDenied.into())
        },
        || {},
    )?;
    let mut session = Session::bounded(String::new(), 16).expect("bounded");
    keeper.protect(&mut session, "", "", false).expect("worker");
    replace(&mut session, 0..0, "x");
    eventually(|| {
        session
            .refresh_protection()
            .filter(|p| p.paused && !p.pending)
    });
    assert!(listed(&keeper).is_empty());
    let count = calls.load(Ordering::Relaxed);
    for _ in 0..20 {
        session.refresh_protection();
    }
    assert!(listed(&keeper).is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), count);
    assert!(!root.exists());
    Ok(())
}

// Block exactly the next setting read. While it is blocked the queue has
// room for another change and the host can still edit, cancel or retire.
struct Gate {
    armed: Arc<AtomicBool>,
    entered: Receiver<()>,
    resume: mpsc::Sender<Setting>,
}

fn controlled(root: &Path) -> io::Result<(Keeper, Gate)> {
    let armed = Arc::new(AtomicBool::new(false));
    let block = armed.clone();
    let (tx, entered) = mpsc::channel();
    let (resume, rx) = mpsc::channel();
    let keeper = Keeper::start(
        root.to_owned(),
        move || {
            if block.swap(false, Ordering::AcqRel) {
                tx.send(()).expect("signal");
                Ok(rx.recv_timeout(WAIT).expect("resume"))
            } else {
                Ok(Setting::On)
            }
        },
        || {},
    )?;
    Ok((
        keeper,
        Gate {
            armed,
            entered,
            resume,
        },
    ))
}

fn seed_before_gate(keeper: &Keeper, text: &str) -> (Session, Protection) {
    let mut session = Session::bounded(String::new(), 128).expect("empty session");
    keeper
        .protect(&mut session, "", "note", false)
        .expect("protect");
    replace(&mut session, 0..0, text);
    let first = current(&mut session);
    assert_eq!(first.durable, Some(1));
    // Drain the first-edit setting check. The next read gates a dequeued write.
    assert_eq!(listed(keeper), [first.draft.expect("initial draft")]);
    (session, first)
}

#[test]
fn a_skipped_edit_poisoning_the_queued_edit_requires_a_full_checkpoint() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let (keeper, gate) = controlled(&root)?;
    let (mut session, _) = seed_before_gate(&keeper, "ab");
    gate.armed.store(true, Ordering::Release);
    replace(&mut session, 0..1, "x");
    gate.entered.recv_timeout(WAIT).expect("x dequeued");
    replace(&mut session, 1..2, "y");
    let queued = session.refresh_protection().expect("recording");
    assert_eq!(queued.lag, 2);
    assert!(queued.pending && !queued.owed, "y queued behind x");
    gate.resume.send(Setting::Off).expect("skip x");
    let p = current(&mut session);
    assert_eq!(p.durable, Some(2));
    drop(session);
    reopen(&root, p, "xy");
    Ok(())
}

#[test]
fn an_old_worker_can_finish_after_a_new_capture_starts() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let (keeper, gate) = controlled(&root)?;
    let (mut session, old) = seed_before_gate(&keeper, "old");
    let stale = session.snapshot();
    gate.armed.store(true, Ordering::Release);
    replace(&mut session, 0..3, "saved");
    gate.entered.recv_timeout(WAIT).expect("write in flight");
    assert_eq!(session.retire_draft(stale).err(), Some(Rejection::Stale));
    let receipt = session.retire_draft(session.snapshot()).expect("retire");
    keeper
        .protect(&mut session, "", "new", false)
        .expect("fresh");
    replace(&mut session, 0..5, "new");
    gate.resume.send(Setting::On).expect("finish old");
    receive(receipt)?;
    let new = current(&mut session);
    assert_ne!(old.draft, new.draft);
    assert_eq!(new.durable, Some(1));
    assert_eq!(listed(&keeper), [new.draft.expect("new")]);
    drop(session);
    reopen(&root, new, "new");
    Ok(())
}

#[test]
fn secure_heals_idle_damage_and_the_second_read_detects_later_damage() -> io::Result<()> {
    for damage_after in [false, true] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("drafts");
        let keeper = Keeper::start(root.clone(), || Ok(Setting::On), || {})?;
        let mut session = note(&keeper, "unchanged");
        let first = current(&mut session);
        let folder = root.join(format!(
            "{:032x}",
            u128::from_be_bytes(*first.draft.expect("draft").as_bytes())
        ));
        fs::remove_file(folder.join("0000000000000001.draft"))?;
        let open = OpenId::new();
        let request = secure(&mut session, open);
        let proof = answer(&mut session, request);
        assert!(!session.still_secured(8, open, proof));
        assert!(!session.still_secured(7, OpenId::new(), proof));
        let next = current(&mut session);
        assert_eq!(next.durable, Some(2));
        if damage_after {
            fs::write(folder.join("0000000000000002.draft"), "PD03")?;
        }
        let result = receive(keeper.verify_again(&[proof]).expect("pass"));
        assert_eq!(result.is_ok(), !damage_after);
        assert_eq!(session.still_secured(7, open, proof), !damage_after);
        drop(session);
        if !damage_after {
            reopen(&root, next, "unchanged");
        }
    }
    Ok(())
}

#[test]
fn cancelled_secure_cannot_authorize_an_edit_or_a_second_request() -> io::Result<()> {
    for edit in [true, false] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("drafts");
        let (keeper, gate) = controlled(&root)?;
        let mut session = note(&keeper, "before");
        let initial = current(&mut session);
        let open = OpenId::new();
        assert_eq!(listed(&keeper).len(), 1);
        gate.armed.store(true, Ordering::Release);
        let old = secure(&mut session, open);
        gate.entered.recv_timeout(WAIT).expect("secure pending");
        session.cancel_secure(old);
        let next = if edit {
            replace(&mut session, 0..6, "after");
            None
        } else {
            // A foreign name causes the first checkpoint to fail late.
            let folder = root.join(format!(
                "{:032x}",
                u128::from_be_bytes(*initial.draft.expect("draft").as_bytes())
            ));
            fs::write(folder.join("0000000000000002.draft"), "foreign")?;
            gate.armed.store(true, Ordering::Release);
            Some((secure(&mut session, open), folder))
        };
        gate.resume.send(Setting::On).expect("resume");
        assert_eq!(session.secured(old), Err(Rejection::Stale));
        if let Some((new, folder)) = next {
            assert_ne!(new, old);
            gate.entered.recv_timeout(WAIT).expect("second pending");
            eventually(|| {
                session
                    .refresh_protection()
                    .filter(|p| p.failure == Some(ErrorKind::AlreadyExists))
            });
            assert_eq!(session.secured(new), Ok(None));
            fs::remove_file(folder.join("0000000000000002.draft"))?;
            gate.resume.send(Setting::On).expect("second checkpoint");
            let proof = answer(&mut session, new);
            receive(keeper.verify_again(&[proof]).expect("verify"))?;
            assert!(session.still_secured(7, open, proof));
        }
        let p = current(&mut session);
        assert_eq!(p.durable, Some(3));
        drop(session);
        reopen(&root, p, if edit { "after" } else { "before" });
    }
    Ok(())
}

#[test]
fn killed_writer_releases_both_leases_without_touching_the_file() -> io::Result<()> {
    use std::process::Command;
    const CHILD: &str = "PELL_DRAFT_TEST_CHILD";
    if let Some(dir) = std::env::var_os(CHILD) {
        let dir = Path::new(&dir);
        let keeper = Keeper::start(dir.join("drafts"), || Ok(Setting::On), || {})?;
        let mut untitled = Session::bounded(String::new(), 128).expect("note");
        let mut file =
            Session::bounded(fs::read_to_string(dir.join("file.txt"))?, 128).expect("file");
        keeper
            .protect(&mut untitled, "", "", false)
            .expect("protect");
        keeper
            .protect(&mut file, "\u{feff}", "file.txt", false)
            .expect("protect");
        replace(&mut untitled, 0..0, "private note");
        replace(&mut file, 0..4, "edited");
        current(&mut untitled);
        current(&mut file);
        fs::File::create_new(dir.join("durable"))?;
        thread::sleep(WAIT * 2);
        panic!("parent did not stop the child");
    }
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("file.txt");
    fs::write(&file, "base\r\n")?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "killed_writer_releases_both_leases_without_touching_the_file",
        ])
        .env(CHILD, dir.path())
        .spawn()?;
    eventually(|| dir.path().join("durable").exists().then_some(()));
    let keeper = Keeper::start(dir.path().join("drafts"), || Ok(Setting::Off), || {})?;
    let ids = listed(&keeper);
    assert_eq!(ids.len(), 2);
    for id in ids {
        assert!(matches!(receive(keeper.restore(id).expect("queued")),
            Err(pell_actions::draft::RestoreError::Read(error)) if error.kind() == ErrorKind::WouldBlock));
    }
    fs::write(&file, "outside change")?;
    child.kill()?;
    assert!(!child.wait()?.success());
    let mut copies = Vec::new();
    for id in listed(&keeper) {
        let draft = receive(keeper.restore(id).expect("queued")).expect("copy");
        let (session, prefix) = draft.session.into_parts();
        let body = session.document().content();
        let text: String = body.chunks(0..body.len_bytes()).expect("content").collect();
        copies.push((draft.label, format!("{prefix}{text}")));
    }
    copies.sort();
    assert_eq!(
        copies,
        [
            (String::new(), String::from("private note")),
            (String::from("file.txt"), String::from("\u{feff}edited\r\n"))
        ]
    );
    assert_eq!(fs::read(&file)?, b"outside change");
    assert_eq!(listed(&keeper).len(), 2);
    Ok(())
}

#[test]
fn retry_reopens_after_failure_without_an_edit() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let parent = dir.path().join("absent");
    let root = parent.join("drafts");
    let keeper = Keeper::start(root.clone(), || Ok(Setting::On), || {})?;
    let mut session = note(&keeper, "modified");
    let failed = eventually(|| {
        session
            .refresh_protection()
            .filter(|p| p.failure == Some(ErrorKind::NotFound))
    });
    assert!(failed.owed && !failed.pending);
    assert!(failed.retry_at.is_some());
    fs::create_dir(parent)?;
    keeper.retry().expect("retry");
    let current = current(&mut session);
    assert!(current.retry_at.is_none());
    drop(session);
    reopen(&root, current, "modified");
    Ok(())
}

#[test]
fn secure_queued_behind_a_stalled_checkpoint_or_edit_survives_drop() -> io::Result<()> {
    for checkpoint in [true, false] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("drafts");
        let (keeper, gate) = controlled(&root)?;
        let (mut session, _) = seed_before_gate(&keeper, "old");
        gate.armed.store(true, Ordering::Release);
        if checkpoint {
            let first = secure(&mut session, OpenId::new());
            session.cancel_secure(first);
        } else {
            replace(&mut session, 0..3, "new");
        }
        gate.entered.recv_timeout(WAIT).expect("in flight");
        let request = secure(&mut session, OpenId::new());
        assert_eq!(session.secured(request), Ok(None));
        gate.resume.send(Setting::On).expect("resume");
        let proof = answer(&mut session, request);
        receive(keeper.verify_again(&[proof]).expect("pass"))?;
        let p = current(&mut session);
        assert_eq!(p.durable, Some(3));
        drop(session);
        reopen(&root, p, if checkpoint { "old" } else { "new" });
    }
    Ok(())
}

#[test]
fn quota_refuses_writes_but_preserves_the_original_and_allows_reading() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let store = Store::open(&root, 128)?;
    let source = store.create_with_label("sole copy", "kept")?.id();
    for n in 0..127 {
        fs::create_dir(root.join(format!("unrecognized-{n}")))?;
    }
    let keeper = Keeper::start(root.clone(), || Ok(Setting::On), || {})?;
    let mut session = note(&keeper, "new");
    let failed = eventually(|| {
        session
            .refresh_protection()
            .filter(|p| p.failure == Some(ErrorKind::QuotaExceeded))
    });
    assert!(failed.owed && failed.retry_at.is_some());
    let ids = listed(&keeper);
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0].as_bytes(), &source.0);
    let restored = receive(keeper.restore(ids[0]).expect("queue")).expect("read");
    assert_eq!(restored.label, "kept");
    assert_eq!(
        store.recover(source)?.prefix.expect("source").text,
        "sole copy"
    );
    assert_eq!(fs::read_dir(root)?.count(), 129);
    Ok(())
}

#[test]
fn edit_cancel_and_an_external_pause_invalidate_the_answer_in_memory() -> io::Result<()> {
    for action in ["edit", "cancel", "pause"] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("drafts");
        let on = Arc::new(AtomicBool::new(true));
        let enabled = on.clone();
        let keeper = Keeper::start(
            root.clone(),
            move || {
                Ok(if enabled.load(Ordering::Acquire) {
                    Setting::On
                } else {
                    Setting::Off
                })
            },
            || {},
        )?;
        let mut session = Session::bounded("current".into(), 64).expect("bounded");
        keeper
            .protect(&mut session, "", "note", false)
            .expect("capture");
        let open = OpenId::new();
        let request = secure(&mut session, open);
        let proof = answer(&mut session, request);
        let before = current(&mut session);
        match action {
            "edit" => replace(&mut session, 0..7, "later"),
            "cancel" => session.cancel_secure(request),
            _ => {
                on.store(false, Ordering::Release);
                keeper.check_setting();
                eventually(|| keeper.paused().then_some(()));
                on.store(true, Ordering::Release);
                keeper.check_setting();
                eventually(|| (!keeper.paused()).then_some(()));
            }
        }
        assert!(!session.still_secured(7, open, proof));
        assert!(receive(keeper.verify_again(&[proof]).expect("verify")).is_err());
        let next = current(&mut session);
        assert_eq!(next.draft, before.draft);
        drop(session);
        reopen(
            &root,
            next,
            if action == "edit" { "later" } else { "current" },
        );
    }
    Ok(())
}

#[test]
fn a_replaced_lease_refuses_secure_even_when_the_status_was_current() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let keeper = Keeper::start(root.clone(), || Ok(Setting::On), || {})?;
    let mut session = note(&keeper, "current");
    let initial = current(&mut session);
    let folder = root.join(format!(
        "{:032x}",
        u128::from_be_bytes(*initial.draft.expect("draft").as_bytes())
    ));
    let lease = folder.join("lease");
    fs::rename(&lease, dir.path().join("old-lease"))?;
    fs::copy(dir.path().join("old-lease"), &lease)?;
    let request = secure(&mut session, OpenId::new());
    let failure = eventually(|| session.refresh_protection().filter(|p| p.failure.is_some()));
    assert_eq!(failure.durable, initial.durable);
    assert_eq!(failure.lag, 0);
    assert!(failure.owed);
    assert_eq!(session.secured(request), Err(Rejection::Stale));
    assert_eq!(fs::read_dir(folder)?.count(), 2);
    Ok(())
}
