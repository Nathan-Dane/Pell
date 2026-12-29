use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[cfg(unix)]
mod recovery;
#[cfg(unix)]
mod secure;

thread_local! {
    /// Steps left before a failure, and whether every later step fails too.
    static FAULT: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
    static FIRED: Cell<bool> = const { Cell::new(false) };
    /// Runs before every step, as another owner could at that moment.
    static PROBE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

pub(super) fn reach() -> io::Result<()> {
    probe();
    FAULT.with(|fault| match fault.get() {
        None => Ok(()),
        Some((0, killed)) => {
            fault.set(killed.then_some((0, true)));
            FIRED.set(true);
            Err(ErrorKind::StorageFull.into())
        }
        Some((left, killed)) => {
            fault.set(Some((left - 1, killed)));
            Ok(())
        }
    })
}

/// Runs the probe alone, at a moment that changes nothing on disk itself.
pub(super) fn probe() {
    PROBE.with_borrow(|probe| probe.as_ref().map(|probe| probe()));
}

/// Whether the armed failure happened.
fn disarm() -> bool {
    FAULT.set(None);
    FIRED.take()
}

fn store(dir: &tempfile::TempDir) -> Store {
    Store::open(&dir.path().join("drafts"), 8).expect("private store")
}

fn drafts(store: &Store) -> Vec<DraftId> {
    fs::read_dir(&store.root)
        .expect("store")
        .filter_map(|entry| {
            let name = entry.expect("entry").file_name();
            let id = u128::from_str_radix(name.to_str()?, 16).ok()?;
            Some(DraftId(id.to_be_bytes()))
        })
        .collect()
}

fn journals(store: &Store, id: DraftId) -> usize {
    let entries = fs::read_dir(store.folder(id)).expect("draft");
    entries.count() - 1
}

/// Every later owner must see the same thing, so look twice.
fn text(store: &Store, id: DraftId) -> (String, u64) {
    let mut seen = [(); 2].map(|()| {
        let prefix = store.recover(id).expect("lease").prefix.expect("draft");
        (prefix.text, prefix.sequence)
    });
    assert_eq!(seen[0], seen[1]);
    std::mem::take(&mut seen[0])
}

/// What the draft holds at each sequence from 1.
const TEXTS: [&str; 7] = ["a", "ab", "abc", "bc", "bc", "bcé", "bcé!"];

/// Record the last sequence each call reported durable.
fn session(store: &Store, reported: &mut u64) -> io::Result<()> {
    let mut journal = store.create(TEXTS[0])?;
    *reported = journal.durable();
    assert_eq!(journal.append(1..1, "b")?, Some(2));
    *reported = journal.sync()?;
    assert_eq!(journal.append(2..2, "c")?, Some(3));
    assert_eq!(journal.append(0..1, "")?, Some(4));
    *reported = journal.sync()?;
    *reported = journal.checkpoint(TEXTS[4])?;
    assert_eq!(journal.append(2..2, "é")?, Some(6));
    *reported = journal.sync()?;
    assert_eq!(journal.append(4..4, "!")?, Some(7));
    *reported = journal.sync()?;
    Ok(())
}

#[test]
fn a_process_killed_at_any_step_keeps_every_reported_edit() -> io::Result<()> {
    for step in 0.. {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        FAULT.set(Some((step, true)));
        let mut reported = 0;
        let result = session(&store, &mut reported);
        let killed = disarm();
        for id in drafts(&store) {
            if reported == 0 {
                // Interrupted before the first report. Never read as empty.
                if let Ok(found) = store.recover(id)
                    && let Ok(prefix) = found.prefix
                {
                    assert_eq!(prefix.text, TEXTS[0], "step {step}");
                }
                continue;
            }
            let (text, sequence) = text(&store, id);
            assert!(sequence >= reported, "step {step}");
            assert_eq!(text, TEXTS[sequence as usize - 1], "step {step}");
            assert!(journals(&store, id) <= 2);
        }
        assert!(reported == 0 || drafts(&store).len() == 1);
        assert_eq!(
            sorted(store.list()?.ids),
            sorted(drafts(&store)),
            "step {step}"
        );
        if !killed {
            result?;
            assert_eq!(reported, 7);
            assert!(step > 10, "the session has real steps to interrupt");
            return Ok(());
        }
    }
    unreachable!("the session ends")
}

#[test]
fn one_failure_stops_the_journal_until_a_new_checkpoint() -> io::Result<()> {
    for step in 0.. {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let mut journal = store.create("a")?;
        FAULT.set(Some((step, false)));
        let mut edit = || {
            journal.append(1..1, "b")?;
            journal.sync()?;
            journal.checkpoint("ab")
        };
        let result = edit();
        let failed = disarm();
        if result.is_err() {
            let durable = journal.durable();
            assert_eq!(journal.append(0..0, "x")?, None);
            // A failed checkpoint keeps the old journal, which syncs nothing new.
            if let Ok(synced) = journal.sync() {
                assert_eq!(synced, durable);
            }
            assert_eq!(journal.durable(), durable);
            assert!(journal.checkpoint("live")? > durable);
        } else {
            // Only removing the old journal may fail without a report.
            assert_eq!(journal.checkpoint("live")?, result? + 1);
        }
        journal.append(4..4, "!")?;
        let durable = journal.sync()?;
        let id = journal.id();
        drop(journal);
        assert_eq!(text(&store, id), ("live!".into(), durable));
        assert_eq!(journals(&store, id), 1);
        if !failed {
            assert!(step > 5, "the edit has real steps to interrupt");
            return Ok(());
        }
    }
    unreachable!("the edit ends")
}

#[test]
fn a_failed_start_leaves_nothing_behind() -> io::Result<()> {
    for step in 0.. {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        FAULT.set(Some((step, false)));
        let result = store.create("a");
        if !disarm() {
            assert!(result.is_ok());
            return Ok(());
        }
        assert!(result.is_err());
        assert!(drafts(&store).is_empty());
    }
    unreachable!("the start ends")
}

#[test]
fn every_open_syncs_the_name_of_the_root() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    // The first failure leaves a root that a retry must not take as synced.
    for _ in 0..2 {
        FAULT.set(Some((1, false)));
        let error = Store::open(&root, 8).err().expect("failed parent sync");
        assert!(disarm());
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        assert!(root.is_dir());
    }
    let id = Store::open(&root, 8)?.create("a")?.id();

    // So must a store that already holds a draft.
    FAULT.set(Some((1, false)));
    assert!(Store::open(&root, 8).is_err());
    assert!(disarm());
    assert_eq!(text(&Store::open(&root, 8)?, id), ("a".into(), 1));
    Ok(())
}

#[test]
fn one_owner_at_a_time() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let journal = store.create("a")?;
    let id = journal.id();
    let busy = |store: &Store| store.recover(id).err().map(|error| error.kind());
    assert_eq!(busy(&store), Some(ErrorKind::WouldBlock));
    drop(journal);
    let held = store.recover(id)?;
    assert_eq!(busy(&store), Some(ErrorKind::WouldBlock));
    drop(held);
    assert_eq!(text(&store, id), ("a".into(), 1));
    Ok(())
}

/// A child process that is starting shares our open files. Keeping a second
/// descriptor of the same open file stands in for it.
#[test]
fn dropping_an_owner_releases_the_draft_while_its_file_is_still_shared() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let busy = |id| store.recover(id).err().map(|error| error.kind());

    let journal = store.create("a")?;
    let id = journal.id();
    let shared = journal._lease.0.try_clone()?;
    drop(journal);
    let held = store.recover(id)?;
    assert_eq!(busy(id), Some(ErrorKind::WouldBlock));

    let shared_too = held._lease.0.try_clone()?;
    drop(held);
    assert_eq!(text(&store, id), ("a".into(), 1));

    // Admission to a new draft uses the same lock.
    let admission = Lock::try_hold(private().open(store.root.join(LOCK))?)?;
    let shared_lock = admission.0.try_clone()?;
    assert_eq!(
        store.create("b").err().expect("busy").kind(),
        ErrorKind::ResourceBusy
    );
    drop(admission);
    store.create("b")?;
    drop((shared, shared_too, shared_lock));
    Ok(())
}

#[test]
fn a_full_store_refuses_without_touching_other_drafts() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let store = Store::open(&root, 2)?;
    let ids = [store.create("one")?.id(), store.create("two")?.id()];
    let error = store.create("three").err().expect("full");
    assert_eq!(error.kind(), ErrorKind::QuotaExceeded);
    assert_eq!(text(&store, ids[0]).0, "one");
    assert_eq!(text(&store, ids[1]).0, "two");
    assert_eq!(drafts(&store).len(), 2);
    Ok(())
}

#[test]
fn a_full_journal_asks_for_a_checkpoint_and_still_syncs() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    for _ in 0..SUFFIX_RECORDS {
        assert!(journal.append(0..1, "b")?.is_some());
    }
    assert_eq!(journal.append(0..1, "c")?, None);
    assert_eq!(journal.sync()?, SUFFIX_RECORDS as u64 + 1);

    let whole = "a".repeat(EDITABLE_LIMIT);
    journal.checkpoint(&whole)?;
    assert!(journal.append(0..EDITABLE_LIMIT, &whole)?.is_some());
    assert_eq!(journal.append(0..EDITABLE_LIMIT, &whole)?, None);
    let durable = journal.sync()?;
    let id = journal.id();
    drop(journal);
    assert_eq!(text(&store, id), (whole, durable));
    Ok(())
}

#[test]
fn invalid_changes_are_refused_before_they_reach_the_disk() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    assert!(store.create("\0").is_err());
    assert!(drafts(&store).is_empty());

    let mut journal = store.create("é")?;
    let large = "a".repeat(EDITABLE_LIMIT + 1);
    for (range, added) in [
        (1..2, ""),
        (0..3, ""),
        (0..0, "\0"),
        (0..0, large.as_str()),
        (usize::MAX..usize::MAX, ""),
    ] {
        let error = journal.append(range, added).expect_err("invalid edit");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(journal.append(2..2, "!")?, None);
        journal.checkpoint("é")?;
    }
    // The live text cannot be recorded, so neither can edits to it.
    assert!(journal.checkpoint(&large).is_err());
    assert_eq!(journal.append(2..2, "!")?, None);
    assert!(journal.checkpoint("\0").is_err());
    assert_eq!(journal.checkpoint("é")?, 7);
    assert_eq!(journal.append(2..2, "!")?, Some(8));
    journal.sync()?;
    let id = journal.id();
    drop(journal);
    assert_eq!(text(&store, id), ("é!".into(), 8));
    Ok(())
}

#[test]
fn exchanged_and_damaged_journals_are_never_mistaken_for_the_draft() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let ours = store.create("")?.id();
    let theirs = store.create("")?.id();
    let path = |id, start| journal_path(&store.folder(id), start);

    let look = |id| {
        let found = store.recover(id).expect("lease");
        (found.prefix, found.newer_rejected)
    };

    // A later journal that never finished costs nothing and stays in place.
    fs::write(path(ours, 9), b"PD0")?;
    let (prefix, newer) = look(ours);
    assert_eq!(newer, Some(Stop::Torn));
    assert_eq!(prefix.expect("older journal").sequence, 1);
    assert_eq!(fs::read(path(ours, 9))?, b"PD0");

    // The name must agree with the checkpoint, even within one draft.
    fs::copy(path(ours, 1), path(ours, 9))?;
    let (prefix, newer) = look(ours);
    assert_eq!(newer, Some(Stop::Disconnected));
    assert!(prefix.is_ok());
    fs::remove_file(path(ours, 9))?;

    fs::copy(path(theirs, 1), path(ours, 1))?;
    assert_eq!(look(ours).0.err(), Some(Stop::OtherDraft));
    fs::write(path(theirs, 1), vec![0; JOURNAL_BYTES + 1])?;
    assert_eq!(look(theirs).0.err(), Some(Stop::Unsupported));
    Ok(())
}

#[cfg(unix)]
#[test]
fn files_are_private_and_links_are_refused() -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    let folder = store.folder(journal.id());
    let mode = |path: &Path| fs::metadata(path).map(|data| data.permissions().mode() & 0o777);
    assert_eq!(mode(&store.root)?, 0o700);
    assert_eq!(mode(&folder)?, 0o700);
    assert_eq!(mode(&folder.join(LEASE))?, 0o600);
    assert_eq!(mode(&journal_path(&folder, 1))?, 0o600);

    // Something else took the next name. Neither follow nor remove it.
    let outside = dir.path().join("outside");
    fs::write(&outside, "keep")?;
    let planted = journal_path(&folder, 2);
    symlink(&outside, &planted)?;
    assert!(journal.checkpoint("b").is_err());
    assert_eq!(journal.checkpoint("c")?, 3);
    assert!(fs::symlink_metadata(&planted)?.is_symlink());
    assert_eq!(fs::read(&outside)?, b"keep");
    let id = journal.id();
    drop(journal);
    assert_eq!(text(&store, id), ("c".into(), 3));

    let link = dir.path().join("link");
    symlink(&store.root, &link)?;
    assert!(Store::open(&link, 8).is_err());
    let shared = dir.path().join("shared");
    fs::create_dir(&shared)?;
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o755))?;
    let error = Store::open(&shared, 8).err().expect("shared folder");
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    Ok(())
}

#[test]
fn a_refused_edit_ends_the_journal_until_a_checkpoint() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    assert_eq!(journal.append(1..1, "b")?, Some(2));
    // The live text took a character that replay refuses, so the journal no
    // longer matches it. An edit in live coordinates would still apply.
    assert!(journal.append(2..2, "\0").is_err());
    assert_eq!(journal.append(0..1, "")?, None);
    // What was written before the refusal still becomes durable.
    assert_eq!(journal.sync()?, 2);
    let id = journal.id();
    assert_eq!(journal.checkpoint("b!")?, 3);
    assert_eq!(journal.append(2..2, "?")?, Some(4));
    journal.sync()?;
    drop(journal);
    assert_eq!(text(&store, id), ("b!?".into(), 4));

    // A frame too large for the suffix is refused in the same way, so a
    // smaller later edit cannot skip it.
    let mut journal = store.create("")?;
    let id = journal.id();
    let [a, b] = ["a", "b"].map(|letter| letter.repeat(EDITABLE_LIMIT));
    assert_eq!(journal.append(0..0, &a)?, Some(2));
    assert_eq!(journal.append(0..EDITABLE_LIMIT, &b)?, None);
    assert_eq!(journal.append(0..1, "c")?, None);
    assert_eq!(journal.sync()?, 2);
    drop(journal);
    assert_eq!(text(&store, id), (a, 2));
    Ok(())
}

#[test]
fn an_unreadable_newer_journal_keeps_the_older_one_without_hiding_it() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = store.create("a")?.id();
    let path = |start| journal_path(&store.folder(id), start);
    // A complete newer journal with a second name. That makes it unreadable
    // without saying anything about what it holds.
    fs::write(path(9), encode(id, 9, None, &[], "ab"))?;
    let second = dir.path().join("second");
    fs::hard_link(path(9), &second)?;
    let found = store.recover(id)?;
    let prefix = found.prefix.as_ref().expect("older journal");
    assert_eq!((prefix.text.as_str(), prefix.sequence), ("a", 1));
    assert_eq!(found.newer_rejected, None);
    assert_eq!(found.newer_unreadable, Some(ErrorKind::Unsupported));
    drop(found);

    // With nothing verified, an unreadable journal is an error, never damage.
    fs::write(path(1), b"PD0")?;
    let error = store.recover(id).err().expect("unreadable");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    // Nothing was changed, and a readable journal is found again.
    fs::remove_file(&second)?;
    let found = store.recover(id)?;
    assert_eq!(found.prefix.expect("newer journal").text, "ab");
    assert_eq!(found.newer_unreadable, None);
    Ok(())
}

#[test]
fn a_stale_journal_that_cannot_be_removed_keeps_the_live_one() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    let id = journal.id();
    // Write, sync the file, sync the folder, then fail to remove journal 1.
    FAULT.set(Some((3, false)));
    assert_eq!(journal.checkpoint("b")?, 2);
    assert!(disarm());
    assert_eq!(journals(&store, id), 2);

    // A compaction cannot remove it either. Nothing new is written, the text
    // is the same, so the healthy journal keeps taking edits.
    FAULT.set(Some((0, false)));
    assert_eq!(
        journal.checkpoint("b").expect_err("stale").kind(),
        ErrorKind::StorageFull
    );
    assert!(disarm());
    assert_eq!(journal.append(1..1, "c")?, Some(3));
    assert_eq!(journal.sync()?, 3);
    assert_eq!(journals(&store, id), 2);

    // A retry succeeds and leaves one journal.
    assert_eq!(journal.checkpoint("bc")?, 4);
    assert_eq!(journal.append(2..2, "!")?, Some(5));
    journal.sync()?;
    drop(journal);
    assert_eq!(text(&store, id), ("bc!".into(), 5));
    assert_eq!(journals(&store, id), 1);
    Ok(())
}

#[test]
fn failed_checkpoint_cannot_accept_offsets_against_unsent_text() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    let id = journal.id();
    FAULT.set(Some((3, false)));
    journal.checkpoint("ab")?;
    assert!(disarm());
    FAULT.set(Some((0, false)));
    assert!(journal.checkpoint("xy").is_err());
    assert!(disarm());
    let appended = journal.append(0..1, "Z")?;
    journal.sync()?;
    drop(journal);
    let recovered = text(&store, id);
    assert_eq!((appended, recovered), (None, ("ab".into(), 2)));
    Ok(())
}

#[test]
fn a_failed_checkpoint_of_skipped_edits_stops_the_journal_until_a_retry() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    let id = journal.id();
    assert_eq!(journal.append(1..1, "b")?, Some(2));
    // The host skipped edits and now holds "xyz". The stale journal 1 is
    // missing its removal, so the checkpoint fails before writing anything.
    FAULT.set(Some((3, false)));
    assert_eq!(journal.checkpoint("ab")?, 3);
    assert!(disarm());
    FAULT.set(Some((0, false)));
    assert!(journal.checkpoint("xyz").is_err());
    assert!(disarm());
    assert_eq!(journal.append(0..1, "Z")?, None);
    // Even a later compaction to the old text cannot undo the refusal.
    FAULT.set(Some((0, false)));
    assert!(journal.checkpoint("ab").is_err());
    assert!(disarm());
    assert_eq!(journal.append(0..1, "Z")?, None);
    assert_eq!(journal.sync()?, 3);
    assert_eq!(text_while(&store, &journal, id), ("ab".into(), 3));

    // The retry removes journal 1 and resumes protection.
    assert_eq!(journal.checkpoint("xyz")?, 4);
    assert_eq!(journal.append(0..1, "Z")?, Some(5));
    journal.sync()?;
    drop(journal);
    assert_eq!(text(&store, id), ("Zyz".into(), 5));
    assert_eq!(journals(&store, id), 1);
    Ok(())
}

/// Recover from another owner's view while `journal` keeps its lease.
fn text_while(store: &Store, journal: &Journal, id: DraftId) -> (String, u64) {
    let folder = store.folder(id);
    let start = journal.base.as_ref().expect("durable journal").start;
    let prefix = read_journal(&folder, id, start)
        .expect("readable")
        .content
        .expect("draft");
    (prefix.text, prefix.sequence)
}

#[test]
fn a_checkpoint_that_fails_after_using_its_sequence_keeps_only_sync() -> io::Result<()> {
    for step in 0..3 {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let mut journal = store.create("a")?;
        let id = journal.id();
        assert_eq!(journal.append(1..1, "b")?, Some(2));
        // Write, file sync or folder sync of journal 3 fails. Its sequence is
        // gone, so even the same text cannot continue the old chain.
        FAULT.set(Some((step, false)));
        assert!(journal.checkpoint("ab").is_err());
        assert!(disarm());
        assert_eq!(journal.append(2..2, "c")?, None);
        assert_eq!(journal.sync()?, 2);
        assert_eq!(journal.checkpoint("ab")?, 4);
        assert_eq!(journal.append(2..2, "c")?, Some(5));
        journal.sync()?;
        drop(journal);
        assert_eq!(text(&store, id), ("abc".into(), 5));
        assert_eq!(journals(&store, id), 1);
    }
    Ok(())
}

#[test]
fn a_stale_journal_removed_despite_an_error_is_not_needed_again() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    let id = journal.id();
    FAULT.set(Some((3, false)));
    assert_eq!(journal.checkpoint("b")?, 2);
    assert!(disarm());
    // The removal took effect even though it reported an error.
    fs::remove_file(journal_path(&store.folder(id), 1))?;
    assert_eq!(journal.checkpoint("b")?, 3);
    assert_eq!(journal.append(1..1, "!")?, Some(4));
    journal.sync()?;
    drop(journal);
    assert_eq!(text(&store, id), ("b!".into(), 4));
    assert_eq!(journals(&store, id), 1);
    Ok(())
}

#[test]
fn a_store_without_room_or_with_a_busy_lock_refuses_at_once() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let none = Store::open(&root, 0)?;
    assert_eq!(
        none.create("a").err().expect("no room").kind(),
        ErrorKind::QuotaExceeded
    );
    assert!(drafts(&none).is_empty());

    let store = Store::open(&root, 8)?;
    let lock = Lock::try_hold(File::open(root.join(LOCK))?)?;
    assert_eq!(
        store.create("a").err().expect("busy").kind(),
        ErrorKind::ResourceBusy
    );
    assert!(drafts(&store).is_empty());
    drop(lock);
    let id = store.create("a")?.id();
    assert_eq!(text(&store, id), ("a".into(), 1));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn folders_with_an_access_list_are_refused() -> io::Result<()> {
    let grant = |path: &Path| {
        let status = std::process::Command::new("/bin/chmod")
            .arg("+a")
            .arg("everyone allow list,add_file,delete_child")
            .arg(path)
            .status()?;
        assert!(status.success());
        io::Result::Ok(())
    };
    let dir = tempfile::tempdir()?;
    let shared = dir.path().join("shared");
    create_folder(&shared)?;
    grant(&shared)?;
    let error = Store::open(&shared, 8).err().expect("shared root");
    assert_eq!(error.kind(), ErrorKind::Unsupported);

    let store = store(&dir);
    let id = store.create("a")?.id();
    grant(&store.folder(id))?;
    let error = store.recover(id).err().expect("shared draft");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    grant(&store.root)?;
    let error = store.create("b").err().expect("shared root");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    Ok(())
}

/// Before every step, try to lease each draft except `idle` as a lister
/// would, and count the times that succeeds.
fn probe_leases(store: &Store, idle: &[DraftId]) -> Rc<Cell<usize>> {
    let taken = Rc::new(Cell::new(0));
    let count = taken.clone();
    let lister = Store {
        root: store.root.clone(),
        max_drafts: store.max_drafts,
        parent_synced: store.parent_synced,
    };
    let idle: Vec<_> = idle.iter().map(|&id| store.folder(id)).collect();
    PROBE.set(Some(Box::new(move || {
        for entry in fs::read_dir(&lister.root).into_iter().flatten().flatten() {
            if idle.contains(&entry.path()) || entry.file_name() == LOCK {
                continue;
            }
            // The same guard as `recover`, released at once.
            if lister.hold_lease(&entry.path()).is_ok() {
                count.set(count.get() + 1);
            }
        }
    })));
    taken
}

#[test]
fn a_failed_start_removes_its_files_while_holding_the_lease() -> io::Result<()> {
    for step in 0.. {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let taken = probe_leases(&store, &[]);
        FAULT.set(Some((step, false)));
        let result = store.create("a");
        let failed = disarm();
        PROBE.set(None);
        assert_eq!(taken.get(), 0, "step {step}");
        if !failed {
            result?;
            assert!(step > 3, "the start has real steps to interrupt");
            return Ok(());
        }
        assert!(result.is_err());
        assert!(drafts(&store).is_empty(), "step {step}");
    }
    unreachable!("the start ends")
}

/// A journal holding "b!" at sequence 3, with its older journal "a" left
/// behind by a removal that failed.
fn with_stale(store: &Store) -> io::Result<Journal> {
    let mut journal = store.create("a")?;
    FAULT.set(Some((3, false)));
    assert_eq!(journal.checkpoint("b")?, 2);
    assert!(disarm());
    assert_eq!(journal.append(1..1, "!")?, Some(3));
    assert_eq!(journal.sync()?, 3);
    assert_eq!(journals(store, journal.id()), 2);
    Ok(journal)
}

#[test]
fn only_retirement_returns_room_to_the_store() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(&dir.path().join("drafts"), 2)?;
    let kept = store.create("kept")?;
    let kept_id = kept.id();
    let other = with_stale(&store)?;
    let full = |store: &Store| store.create("new").err().map(|error| error.kind());
    assert_eq!(full(&store), Some(ErrorKind::QuotaExceeded));

    // Dropping keeps the draft and its room.
    drop(kept);
    assert_eq!(full(&store), Some(ErrorKind::QuotaExceeded));
    assert_eq!(text(&store, kept_id), ("kept".into(), 1));

    let other_id = other.id();
    other.retire()?;
    assert!(!store.folder(other_id).exists());
    assert_eq!(drafts(&store), [kept_id]);
    assert_eq!(text(&store, kept_id), ("kept".into(), 1));
    let mut new = store.create("new")?;
    assert_eq!(new.append(3..3, "!")?, Some(2));
    new.sync()?;
    let new_id = new.id();
    new.retire()?;
    assert_eq!(drafts(&store), [kept_id]);
    assert!(store.recover(new_id).is_err());
    Ok(())
}

#[test]
fn retirement_holds_the_lease_until_nothing_is_left() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let journal = with_stale(&store)?;
    let id = journal.id();
    // A lister opened the lease just before retirement began.
    let early = File::open(store.folder(id).join(LEASE))?;
    let taken = probe_leases(&store, &[]);
    journal.retire()?;
    PROBE.set(None);
    assert_eq!(taken.get(), 0);
    // It can lock the file it opened, but that file names no draft any more.
    let early = Lock::try_hold(early)?;
    // Only Unix compares file identities.
    #[cfg(unix)]
    assert!(check_named(&early.0, &store.folder(id).join(LEASE)).is_err());
    drop(early);
    assert_eq!(
        store.recover(id).err().map(|error| error.kind()),
        Some(ErrorKind::NotFound)
    );
    Ok(())
}

#[test]
fn an_interrupted_retirement_never_leaves_older_text_or_touches_another_draft() -> io::Result<()> {
    for stale in [false, true] {
        for step in 0.. {
            let dir = tempfile::tempdir()?;
            let store = store(&dir);
            let other = store.create("other")?.id();
            let journal = if stale {
                with_stale(&store)?
            } else {
                let mut journal = store.create("b")?;
                journal.append(1..1, "!")?;
                journal.sync()?;
                journal
            };
            let id = journal.id();
            let durable = journal.durable();
            let taken = probe_leases(&store, &[other]);
            FAULT.set(Some((step, true)));
            let result = journal.retire();
            let killed = disarm();
            PROBE.set(None);
            assert_eq!(taken.get(), 0, "step {step}");
            assert_eq!(result.is_err(), killed, "step {step}");
            assert_eq!(text(&store, other), ("other".into(), 1), "step {step}");

            let folder = store.folder(id);
            if !killed {
                assert!(!folder.exists());
                assert_eq!(drafts(&store), [other]);
                assert!(step > 3, "retirement has real steps to interrupt");
                break;
            }
            if !folder.exists() {
                // Only syncing the root's entry was left.
                assert_eq!(drafts(&store), [other]);
                continue;
            }
            // Either the newest journal, or no journal at all.
            let left: Vec<_> = fs::read_dir(&folder)?
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<_>>()?;
            let journals = left.iter().filter(|name| *name != LEASE).count();
            match store.recover(id) {
                Ok(found) if journals > 0 => {
                    let prefix = found.prefix.expect("newest journal");
                    assert_eq!((prefix.text, prefix.sequence), ("b!".into(), durable));
                }
                Ok(found) => assert!(found.prefix.is_err(), "step {step}"),
                Err(error) => {
                    assert_eq!(error.kind(), ErrorKind::NotFound, "step {step}");
                    assert!(left.is_empty(), "no journal outlives the lease");
                }
            }
            // Removing the stale journal, syncing, then removing the base.
            let expected = if stale { [2, 1, 1] } else { [1, 0, 0] };
            assert_eq!(
                journals,
                expected.get(step).copied().unwrap_or(0),
                "step {step}"
            );
            // The leftover still counts until something discards it.
            assert_eq!(drafts(&store).len(), 2);
        }
    }
    Ok(())
}

/// Refused by a check, before any step that changes the disk, leaving every
/// file as it was and the draft recoverable. Another draft is never probed.
fn assert_refused(store: &Store, journal: Journal, other: DraftId, case: &str) -> io::Result<()> {
    let folder = store.folder(journal.id());
    let before = listing(&folder)?;
    let taken = probe_leases(store, &[other]);
    FAULT.set(Some((0, true)));
    assert!(journal.retire().is_err(), "{case}");
    assert!(!disarm(), "{case}");
    PROBE.set(None);
    assert_eq!(taken.get(), 0, "{case}");
    assert_eq!(listing(&folder)?, before, "{case}");
    Ok(())
}

/// Write the same bytes back as a new file, so only its identity changes.
#[cfg(unix)]
fn replace_file(path: &Path) -> io::Result<()> {
    let bytes = fs::read(path)?;
    fs::remove_file(path)?;
    private().create_new(true).open(path)?.write_all(&bytes)
}

#[test]
fn unexpected_contents_or_a_replaced_file_refuse_before_any_removal() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    // Every refused draft is kept, so each case needs its own room.
    let store = Store::open(&dir.path().join("drafts"), 16)?;
    let other = store.create("other")?.id();
    type Plant = fn(&Path) -> io::Result<()>;
    #[allow(unused_mut)]
    let mut plants: Vec<(&str, Plant)> = vec![
        ("extra file", |folder| {
            fs::write(folder.join("notes.txt"), "keep")
        }),
        ("nested folder", |folder| {
            fs::create_dir(folder.join("nested"))
        }),
        ("unowned journal", |folder| {
            fs::write(journal_path(folder, 9), "keep")
        }),
        ("moved lease", |folder| {
            fs::rename(folder.join(LEASE), folder.join("old-lease"))?;
            private()
                .create_new(true)
                .open(folder.join(LEASE))
                .map(drop)
        }),
    ];
    // Only Unix compares file identities.
    #[cfg(unix)]
    plants.extend([
        (
            "replaced base",
            (|folder| replace_file(&journal_path(folder, 2))) as Plant,
        ),
        ("replaced stale", |folder| {
            replace_file(&journal_path(folder, 1))
        }),
        ("replaced lease", |folder| replace_file(&folder.join(LEASE))),
        // Windows blocks writes through another handle to the locked lease.
        ("lease with content", |folder| {
            fs::write(folder.join(LEASE), "keep")
        }),
    ]);
    for (case, plant) in plants {
        let journal = with_stale(&store)?;
        let id = journal.id();
        plant(&store.folder(id))?;
        assert_refused(&store, journal, other, case)?;
        assert_eq!(text(&store, id), ("b!".into(), 3), "{case}");
    }
    // More entries than a draft can hold are not all read.
    let journal = with_stale(&store)?;
    let id = journal.id();
    for index in 0..FOLDER_ENTRIES {
        fs::write(store.folder(id).join(format!("extra-{index}")), "keep")?;
    }
    assert_refused(&store, journal, other, "too many entries")?;
    assert_eq!(text(&store, other), ("other".into(), 1));
    Ok(())
}

/// After a failed write the base or stale journal no longer takes edits, but
/// its file is still held, so retirement can still tell it from a replacement.
#[test]
fn a_failed_write_keeps_each_journal_verifiable_for_retirement() -> io::Result<()> {
    type Fail = fn(&mut Journal) -> io::Result<()>;
    let failures: [(&str, Fail, &[u64]); 2] = [
        // The append's write fails, leaving part of a frame on the base.
        (
            "append",
            |journal| journal.append(1..1, "b").map(drop),
            &[1],
        ),
        // The checkpoint's write fails, leaving a stale partial journal 2.
        (
            "checkpoint",
            |journal| journal.checkpoint("ab").map(drop),
            &[1, 2],
        ),
    ];
    for (case, fail, owned) in failures {
        // `None` retires unchanged. Only Unix compares file identities.
        let replaced = owned.iter().copied().map(Some).filter(|_| cfg!(unix));
        for target in std::iter::once(None).chain(replaced) {
            let dir = tempfile::tempdir()?;
            let store = store(&dir);
            let other = store.create("other")?.id();
            let mut journal = store.create("a")?;
            let id = journal.id();
            FAULT.set(Some((0, false)));
            assert!(fail(&mut journal).is_err(), "{case}");
            assert!(disarm(), "{case}");
            assert_eq!(journal.append(1..1, "b")?, None, "{case}");
            assert_eq!(journal.durable(), 1, "{case}");
            let folder = store.folder(id);
            let Some(start) = target else {
                journal.retire()?;
                assert!(!folder.exists(), "{case}");
                assert_eq!(drafts(&store), [other], "{case}");
                continue;
            };
            #[cfg(unix)]
            replace_file(&journal_path(&folder, start))?;
            let case = format!("{case}, replaced journal {start}");
            assert_refused(&store, journal, other, &case)?;
            let found = store.recover(id)?;
            let prefix = found.prefix.expect("durable journal");
            assert_eq!((prefix.text.as_str(), prefix.sequence), ("a", 1), "{case}");
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_a_journal_refuses_and_is_kept() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let journal = with_stale(&store)?;
    let folder = store.folder(journal.id());
    let outside = dir.path().join("outside");
    fs::write(&outside, "keep")?;
    let stale = journal_path(&folder, 1);
    fs::remove_file(&stale)?;
    std::os::unix::fs::symlink(&outside, &stale)?;
    let error = journal.retire().expect_err("link");
    assert_eq!(error.kind(), ErrorKind::DirectoryNotEmpty);
    assert!(fs::symlink_metadata(&stale)?.is_symlink());
    assert_eq!(fs::read(&outside)?, b"keep");
    assert!(journal_path(&folder, 2).is_file());
    Ok(())
}

/// Names and contents of every file in `folder`, in order. An empty file is
/// known empty without reading it, because Windows refuses to read a lease
/// another handle holds locked.
fn listing(folder: &Path) -> io::Result<Vec<(std::ffi::OsString, Option<Vec<u8>>)>> {
    let mut found = fs::read_dir(folder)?
        .map(|entry| {
            let entry = entry?;
            let metadata = entry.metadata()?;
            let bytes = if !metadata.is_file() {
                None
            } else if metadata.len() == 0 {
                Some(Vec::new())
            } else {
                Some(fs::read(entry.path())?)
            };
            Ok((entry.file_name(), bytes))
        })
        .collect::<io::Result<Vec<_>>>()?;
    found.sort();
    Ok(found)
}

/// A stale journal whose removal failed was then moved away, and an unrelated
/// file took its name. Retrying the removal must refuse and keep that file.
#[cfg(unix)]
#[test]
fn a_retried_removal_keeps_another_file_at_the_stale_name() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("one")?;
    let id = journal.id();
    FAULT.set(Some((3, false)));
    assert_eq!(journal.checkpoint("two")?, 2);
    assert!(disarm());
    let path = journal_path(&store.folder(id), 1);
    fs::rename(&path, dir.path().join("moved"))?;
    fs::write(&path, b"unrelated")?;

    for _ in 0..2 {
        let error = journal.checkpoint("two").expect_err("another file");
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path)?, b"unrelated");
    }
    // Each retry held the same text, so the live journal still takes edits.
    assert_eq!(journal.append(3..3, "!")?, Some(3));
    assert_eq!(journal.sync()?, 3);
    assert_eq!(fs::read(&path)?, b"unrelated");
    assert_eq!(text_while(&store, &journal, id), ("two!".into(), 3));
    Ok(())
}

/// The base journal was replaced by another file before an ordinary
/// checkpoint. The new journal is kept and the other file is never removed.
#[cfg(unix)]
#[test]
fn a_replaced_base_survives_an_ordinary_checkpoint() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("a")?;
    let id = journal.id();
    let path = journal_path(&store.folder(id), 1);
    replace_file(&path)?;
    let replaced = fs::read(&path)?;

    assert_eq!(journal.checkpoint("b")?, 2);
    assert_eq!(fs::read(&path)?, replaced);
    assert_eq!(journals(&store, id), 2);
    // Every later checkpoint refuses rather than leave a third journal.
    let error = journal.checkpoint("c").expect_err("another file");
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path)?, replaced);
    assert_eq!(journal.append(1..1, "!")?, None);
    drop(journal);
    assert_eq!(text(&store, id), ("b".into(), 2));
    Ok(())
}

/// The start fails at the journal's sync, after another file took the name of
/// the journal or the lease. Cleanup removes nothing it cannot prove is its own.
#[cfg(unix)]
#[test]
fn a_failed_start_keeps_a_replaced_journal_or_lease() -> io::Result<()> {
    for name in ["0000000000000001.draft", LEASE] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let root = store.root.clone();
        let replaced = Rc::new(Cell::new(false));
        let done = replaced.clone();
        PROBE.set(Some(Box::new(move || {
            let Some(folder) = fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.is_dir())
            else {
                return;
            };
            if !done.get() && journal_path(&folder, 1).exists() {
                done.set(true);
                replace_file(&folder.join(name)).expect("replace");
            }
        })));
        // Create the folder, sync the root, write, then fail the file sync.
        FAULT.set(Some((3, false)));
        let result = store.create("a");
        assert!(disarm(), "{name}");
        PROBE.set(None);
        assert!(replaced.get(), "{name}");
        assert!(result.is_err(), "{name}");
        let [id] = drafts(&store)[..] else {
            panic!("{name}: the draft folder stays");
        };
        let left = listing(&store.folder(id))?;
        let names: Vec<_> = left.iter().map(|(name, _)| name.clone()).collect();
        assert_eq!(names, ["0000000000000001.draft", LEASE], "{name}");
    }
    Ok(())
}

#[test]
#[cfg(unix)]
fn retirement_rechecks_ownership_after_the_stale_unlink() -> io::Result<()> {
    for replace_lease in [true, false] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let writer = with_stale(&store)?;
        let id = writer.id();
        let folder = store.folder(id);
        let base = journal_path(&folder, 2);
        let bytes = fs::read(&base)?;
        let other = Store::open_existing(&store.root, 8)?.expect("second store");
        let replacement = Rc::new(RefCell::new(None));
        let held = replacement.clone();
        let stale = journal_path(&folder, 1);
        let lease = folder.join(LEASE);
        PROBE.set(Some(Box::new(move || {
            // The folder sync is the first step after the stale unlink.
            if !stale.exists() && held.borrow().is_none() {
                if replace_lease {
                    replace_file(&lease).expect("replace lease");
                    held.replace(Some(other.recover(id).expect("new owner")));
                } else {
                    fs::write(&stale, "foreign").expect("reuse stale name");
                }
            }
        })));
        let result = writer.retire();
        PROBE.set(None);
        let error = result.expect_err("ownership changed during retirement");
        assert_eq!(fs::read(&base)?, bytes);
        if replace_lease {
            let owner = replacement.take().expect("replacement lease held");
            assert_eq!(owner.prefix.as_ref().expect("current").text, "b!");
            assert_eq!(error.kind(), ErrorKind::AlreadyExists);
            assert!(!journal_path(&folder, 1).exists());
            assert_eq!(
                store.recover(id).err().expect("still leased").kind(),
                ErrorKind::WouldBlock
            );
            drop(owner);
        } else {
            assert_eq!(error.kind(), ErrorKind::DirectoryNotEmpty);
            assert_eq!(fs::read(journal_path(&folder, 1))?, b"foreign");
        }
        assert_eq!(text(&store, id), ("b!".into(), 3));
    }
    Ok(())
}

#[test]
fn retirement_succeeds_when_a_stale_journal_is_already_gone() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let journal = with_stale(&store)?;
    let id = journal.id();
    fs::remove_file(journal_path(&store.folder(id), 1))?;
    journal.retire()?;
    assert!(drafts(&store).is_empty());
    Ok(())
}

/// The base journal was moved away after an edit and an older copy took its
/// name. Syncing the detached file must not report an edit recovery cannot see.
#[test]
#[cfg(unix)]
fn detached_append_cannot_advance_durable() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("one")?;
    let id = journal.id();
    let path = journal_path(&store.folder(id), 1);
    let old = fs::read(&path)?;
    journal.append(3..3, "!")?;
    fs::rename(&path, dir.path().join("moved"))?;
    fs::write(&path, &old)?;
    let result = journal.sync();
    let durable = journal.durable();
    assert_eq!(journal.append(4..4, "?")?, None);
    assert_eq!(fs::read(&path)?, old);
    drop(journal);
    let recovered = text(&store, id);
    assert_eq!(
        durable, recovered.1,
        "reported {result:?}, recovered {recovered:?}"
    );
    assert_eq!(
        result.expect_err("detached").kind(),
        ErrorKind::AlreadyExists
    );
    Ok(())
}

/// Another file took the lease's name. Nothing new is claimed or written, and
/// that file is never removed.
#[test]
#[cfg(unix)]
fn a_replaced_lease_stops_sync_and_checkpoint() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("one")?;
    let folder = store.folder(journal.id());
    assert_eq!(journal.append(3..3, "!")?, Some(2));
    replace_file(&folder.join(LEASE))?;
    let before = listing(&folder)?;

    let error = journal.sync().expect_err("replaced lease");
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(journal.durable(), 1);
    assert_eq!(journal.append(4..4, "?")?, None);
    let error = journal.checkpoint("one!").expect_err("replaced lease");
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(journal.durable(), 1);
    assert_eq!(journal.append(4..4, "?")?, None);
    assert_eq!(listing(&folder)?, before);
    Ok(())
}

/// The lease was replaced and no sync noticed. A compaction of the text the
/// journal already holds is refused, and the journal takes no more edits.
#[test]
#[cfg(unix)]
fn a_replaced_lease_found_by_an_unchanged_checkpoint_stops_edits() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("one")?;
    let folder = store.folder(journal.id());
    assert_eq!(journal.append(3..3, "!")?, Some(2));
    replace_file(&folder.join(LEASE))?;
    let before = listing(&folder)?;

    let error = journal.checkpoint("one!").expect_err("replaced lease");
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(journal.append(4..4, "?")?, None);
    assert_eq!(journal.durable(), 1);
    assert_eq!(listing(&folder)?, before);
    Ok(())
}

/// Another file with the same bytes takes the name of the new journal or of
/// the lease while a checkpoint syncs its folder. The read-back matches, but
/// the checkpoint is not published and the other file stays.
#[test]
#[cfg(unix)]
fn a_checkpoint_replaced_before_publication_is_not_durable() -> io::Result<()> {
    for name in ["0000000000000002.draft", LEASE] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let mut journal = store.create("one")?;
        let folder = store.folder(journal.id());
        let steps = Rc::new(Cell::new(0));
        let (seen, target) = (steps.clone(), folder.join(name));
        // Write, sync the file, then replace before the folder sync.
        PROBE.set(Some(Box::new(move || {
            seen.set(seen.get() + 1);
            if seen.get() == 3 {
                replace_file(&target).expect("replace");
            }
        })));
        let result = journal.checkpoint("two");
        PROBE.set(None);
        assert_eq!(steps.get(), 3, "{name}");
        let error = result.expect_err(name);
        assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{name}");
        assert_eq!(journal.durable(), 1, "{name}");
        // The attempt used a sequence, so only a later checkpoint resumes.
        assert_eq!(journal.append(3..3, "!")?, None, "{name}");
        assert_eq!(journal.sync()?, 1, "{name}");

        let before = listing(&folder)?;
        let error = journal.checkpoint("two").expect_err(name);
        assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{name}");
        assert_eq!(journal.durable(), 1, "{name}");
        assert_eq!(listing(&folder)?, before, "{name}");
    }
    Ok(())
}

/// The base journal disappeared after an edit. The sync refuses, and a fresh
/// checkpoint still replaces the missing journal.
#[test]
#[cfg(unix)]
fn a_checkpoint_heals_a_base_that_went_missing_before_sync() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut journal = store.create("one")?;
    let id = journal.id();
    assert_eq!(journal.append(3..3, "!")?, Some(2));
    fs::remove_file(journal_path(&store.folder(id), 1))?;
    let error = journal.sync().expect_err("missing base");
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(journal.durable(), 1);
    assert_eq!(journal.append(4..4, "?")?, None);

    assert_eq!(journal.checkpoint("one!")?, 3);
    assert_eq!(journal.append(4..4, "?")?, Some(4));
    assert_eq!(journal.sync()?, 4);
    drop(journal);
    assert_eq!(text(&store, id), ("one!?".into(), 4));
    assert_eq!(journals(&store, id), 1);
    Ok(())
}

fn sorted(ids: Vec<DraftId>) -> Vec<[u8; 16]> {
    let mut ids: Vec<_> = ids.into_iter().map(|id| id.0).collect();
    ids.sort_unstable();
    ids
}

/// The root and every draft folder, with the contents of their files.
fn tree(store: &Store) -> io::Result<Vec<(std::ffi::OsString, Vec<u8>)>> {
    let mut found = Vec::new();
    for (name, bytes) in listing(&store.root)? {
        let path = store.root.join(&name);
        let inner = if fs::symlink_metadata(&path)?.is_dir() {
            format!("{:?}", listing(&path)?).into_bytes()
        } else {
            format!("{bytes:?}").into_bytes()
        };
        found.push((name, inner));
    }
    Ok(found)
}

/// Each kind of draft a crash, a failed step or another owner can leave is
/// listed, and only a leased recovery tells them apart. Nothing is changed.
#[cfg(unix)]
#[test]
fn every_draft_is_listed_and_recovery_tells_each_kind_apart() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir()?;
    let store = Store::open(&dir.path().join("drafts"), 16)?;
    let kept = |text: &str| store.create(text).map(|journal| journal.id());
    let good = kept("good")?;
    let busy = store.create("busy")?;
    let mut journal = store.create("torn")?;
    journal.append(4..4, "!")?;
    journal.sync()?;
    let torn = journal.id();
    drop(journal);
    let [corrupt, lease_only, leaseless, unreadable] =
        ["corrupt", "lease", "leaseless", "unreadable"].map(kept);
    let [corrupt, lease_only, leaseless, unreadable] =
        [corrupt?, lease_only?, leaseless?, unreadable?];
    let path = |id| journal_path(&store.folder(id), 1);

    // A crash during an append, damage, interrupted steps and a second name.
    fs::OpenOptions::new()
        .append(true)
        .open(path(torn))?
        .write_all(b"PD0")?;
    let mut bytes = fs::read(path(corrupt))?;
    bytes[FRAME_BYTES - 6] ^= 1;
    fs::write(path(corrupt), bytes)?;
    fs::remove_file(path(lease_only))?;
    fs::remove_file(store.folder(leaseless).join(LEASE))?;
    fs::hard_link(path(unreadable), dir.path().join("second"))?;
    // Entries Pell never makes: a link to a draft, a file and a wrong case.
    let named = |byte| store.root.join(folder_name(DraftId([byte; 16])));
    symlink(store.folder(good), named(0xcd))?;
    fs::write(named(0xef), "")?;
    create_folder(
        &store
            .root
            .join(folder_name(DraftId([0xab; 16])).to_uppercase()),
    )?;

    let before = tree(&store)?;
    let listing = store.list()?;
    assert!(!listing.truncated);
    let all = [
        good,
        busy.id(),
        torn,
        corrupt,
        lease_only,
        leaseless,
        unreadable,
    ];
    assert_eq!(sorted(listing.ids), sorted(all.to_vec()));

    // Look twice: the second owner must see what the first did.
    for _ in 0..2 {
        assert_eq!(text(&store, good), ("good".into(), 1));
        let error = |id| store.recover(id).err().map(|error| error.kind());
        assert_eq!(error(busy.id()), Some(ErrorKind::WouldBlock));
        assert_eq!(error(leaseless), Some(ErrorKind::NotFound));
        assert_eq!(error(unreadable), Some(ErrorKind::Unsupported));
        assert_eq!(error(DraftId([0xcd; 16])), Some(ErrorKind::Unsupported));

        let found = store.recover(torn)?;
        let prefix = found.prefix.expect("verified prefix");
        assert_eq!((prefix.text.as_str(), prefix.sequence), ("torn!", 2));
        assert_eq!(prefix.stopped, Some(Stop::Torn));

        let found = store.recover(corrupt)?;
        assert_eq!(found.prefix.err(), Some(Stop::Checksum));
        assert_eq!(found.newer_rejected, Some(Stop::Checksum));

        // Leftovers of a lease alone are never taken for an empty draft.
        let found = store.recover(lease_only)?;
        assert!(found.prefix.is_err());
        assert_eq!(found.newer_rejected, None);
        assert_eq!(found.newer_unreadable, None);
    }
    assert_eq!(tree(&store)?, before);
    drop(busy);
    Ok(())
}

#[test]
fn a_store_over_its_quota_lists_at_most_that_many_and_says_so() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    let store = Store::open(&root, 8)?;
    let ids = [store.create("a")?.id(), store.create("b")?.id()];

    let exact = Store::open(&root, 2)?.list()?;
    assert!(!exact.truncated);
    assert_eq!(sorted(exact.ids), sorted(ids.to_vec()));

    // The host lowered its quota. Whatever is listed is a real draft.
    let lowered = Store::open(&root, 1)?.list()?;
    assert!(lowered.truncated);
    assert_eq!(lowered.ids.len(), 1);
    assert!(ids.contains(&lowered.ids[0]));

    // Entries that are not drafts count as `create` counts them.
    for index in 0..64 {
        fs::write(root.join(format!("other {index}")), "")?;
    }
    let crowded = store.list()?;
    assert!(crowded.truncated);
    assert!(crowded.ids.iter().all(|id| ids.contains(id)));
    assert!(Store::open(&root, 0)?.list()?.ids.is_empty());
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_shared_or_linked_root_is_never_listed() -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    store.create("a")?;
    let link = Store {
        root: dir.path().join("link"),
        max_drafts: 8,
        parent_synced: false,
    };
    symlink(&store.root, &link.root)?;
    assert_eq!(
        link.list().err().map(|e| e.kind()),
        Some(ErrorKind::Unsupported)
    );
    fs::set_permissions(&store.root, fs::Permissions::from_mode(0o755))?;
    let error = store.list().expect_err("shared root");
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    Ok(())
}

/// Before every step of a whole session and its retirement, another process
/// lists the store and tries each draft. It never takes the writer's draft or
/// reads text from it, and a retired draft is no longer listed.
#[test]
fn a_lister_never_takes_a_draft_from_its_writer() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let seen = Rc::new(RefCell::new(Vec::new()));
    // A draft whose writer has gone, which the lister may take.
    let idle = Rc::new(RefCell::new(Vec::new()));
    let (lister, record, skip) = (
        Store {
            root: store.root.clone(),
            max_drafts: store.max_drafts,
            parent_synced: store.parent_synced,
        },
        seen.clone(),
        idle.clone(),
    );
    PROBE.set(Some(Box::new(move || {
        let listing = lister.list().expect("listing");
        assert!(!listing.truncated);
        for id in listing.ids {
            if !skip.borrow().contains(&id) {
                let kind = lister.recover(id).err().map(|error| error.kind());
                record.borrow_mut().push(kind);
            }
        }
    })));
    let mut reported = 0;
    let result = session(&store, &mut reported).and_then(|()| {
        idle.borrow_mut().extend(store.list()?.ids);
        store.create("again")?.retire()
    });
    PROBE.set(None);
    result?;
    let seen = seen.take();
    assert!(seen.len() > 10, "the lister ran at real steps");
    // Busy, or a folder that is starting or retiring without its lease yet.
    for kind in &seen {
        assert!(
            matches!(
                kind,
                Some(ErrorKind::WouldBlock | ErrorKind::ResourceBusy | ErrorKind::NotFound)
            ),
            "{kind:?}"
        );
    }
    let ids = store.list()?.ids;
    assert_eq!(ids.len(), 1, "only the dropped session remains");
    assert_eq!(text(&store, ids[0]), (TEXTS[6].into(), 7));
    Ok(())
}

/// Another process lists and recovers right after `create` made a lease and
/// before it holds it. That process waits for the start to finish, and the
/// start succeeds without leaving a second folder.
#[test]
fn a_lister_cannot_take_a_lease_before_its_creator_holds_it() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let lister = Store {
        root: store.root.clone(),
        max_drafts: store.max_drafts,
        parent_synced: store.parent_synced,
    };
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    PROBE.set(Some(Box::new(move || {
        for id in lister.list().expect("listing").ids {
            let folder = lister.folder(id);
            let starting = folder.join(LEASE).exists() && journal_count(&folder) == 0;
            let kind = lister.recover(id).err().map(|error| error.kind());
            record.borrow_mut().push((starting, kind));
        }
    })));
    let created = store.create("a");
    PROBE.set(None);
    let journal = created?;
    let seen = seen.take();
    assert!(seen.iter().any(|&(starting, _)| starting), "{seen:?}");
    for (_, kind) in &seen {
        assert!(
            matches!(
                kind,
                Some(ErrorKind::WouldBlock | ErrorKind::ResourceBusy | ErrorKind::NotFound)
            ),
            "{kind:?}"
        );
    }
    assert_eq!(store.list()?.ids, [journal.id()]);
    let id = journal.id();
    drop(journal);
    assert_eq!(text(&store, id), ("a".into(), 1));
    assert_eq!(journals(&store, id), 1);
    Ok(())
}

fn journal_count(folder: &Path) -> usize {
    fs::read_dir(folder).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| entry.file_name() != LEASE)
            .count()
    })
}

/// A store whose lock is gone, as after a restore that skipped it, still
/// recovers its drafts, and recovery never creates the lock.
#[test]
fn recovery_without_the_root_lock_creates_nothing() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = store.create("a")?.id();
    fs::remove_file(store.root.join(LOCK))?;
    let before = tree(&store)?;
    let store = Store::open_existing(&store.root, 8)?.expect("existing root");
    assert_eq!(store.list()?.ids, [id]);
    assert_eq!(text(&store, id), ("a".into(), 1));
    assert_eq!(tree(&store)?, before);
    assert!(!store.root.join(LOCK).exists());
    Ok(())
}

/// While `create` counts and starts a draft, it holds the lock alone and
/// recovery is refused at once. Recoveries share it with each other.
#[test]
fn recovery_waits_for_a_start_but_not_for_another_recovery() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = store.create("a")?.id();
    let lock = Lock::try_hold(File::open(store.root.join(LOCK))?)?;
    let busy = store.recover(id).err().map(|error| error.kind());
    assert_eq!(busy, Some(ErrorKind::ResourceBusy));
    drop(lock);
    let other = Store::open(&store.root, 8)?.create("b")?.id();
    let shared = Lock::try_share(File::open(store.root.join(LOCK))?)?;
    let start = store.create("c").err().map(|error| error.kind());
    assert_eq!(start, Some(ErrorKind::ResourceBusy));
    assert_eq!(text(&store, id), ("a".into(), 1));
    assert_eq!(text(&store, other), ("b".into(), 1));
    drop(shared);
    Ok(())
}

/// A draft whose writer has gone, as `with_stale` leaves it: "b!" at sequence
/// 3 in journal 2, with the older journal 1 still there.
fn dropped_with_stale(store: &Store) -> io::Result<DraftId> {
    with_stale(store).map(|journal| journal.id())
}

/// Each kind of draft recovery verifies completely is discarded with every
/// file, and only it: two journals, one, one with edits and a lease alone.
/// Room returns to the store.
#[test]
fn discarding_a_verified_draft_removes_it_and_nothing_else() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(&dir.path().join("drafts"), 5)?;
    let other = store.create("other")?.id();
    let stale = dropped_with_stale(&store)?;
    let single = store.create("single")?.id();
    let mut journal = store.create("edit")?;
    journal.append(4..4, "ed")?;
    journal.sync()?;
    let edited = journal.id();
    drop(journal);
    // An interrupted start or discard can leave a lease without a journal.
    let lease_only = store.create("lease")?.id();
    fs::remove_file(journal_path(&store.folder(lease_only), 1))?;
    assert_eq!(
        store.create("full").err().map(|error| error.kind()),
        Some(ErrorKind::QuotaExceeded)
    );

    for id in [stale, single, edited, lease_only] {
        let found = store.recover(id)?;
        if cfg!(not(unix)) {
            let error = found.discard().expect_err("identity unsupported");
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            assert!(store.folder(id).exists());
            continue;
        }
        found.discard()?;
        assert!(!store.folder(id).exists());
        assert_eq!(
            store.recover(id).err().map(|error| error.kind()),
            Some(ErrorKind::NotFound)
        );
    }
    if cfg!(not(unix)) {
        return Ok(());
    }
    assert_eq!(store.list()?.ids, [other]);
    assert_eq!(text(&store, other), ("other".into(), 1));
    store.create("room")?;
    Ok(())
}

/// A draft someone holds cannot be discarded, and a held recovery keeps
/// everyone else out until it is discarded or dropped.
#[cfg(unix)]
#[test]
fn a_busy_draft_cannot_be_discarded() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let writer = store.create("live")?;
    let busy = store.recover(writer.id()).err().map(|error| error.kind());
    assert_eq!(busy, Some(ErrorKind::WouldBlock));
    let id = writer.id();
    drop(writer);

    let found = store.recover(id)?;
    let busy = store.recover(id).err().map(|error| error.kind());
    assert_eq!(busy, Some(ErrorKind::WouldBlock));
    drop(found);
    assert_eq!(text(&store, id), ("live".into(), 1));
    store.recover(id)?.discard()?;
    assert!(drafts(&store).is_empty());
    Ok(())
}

/// Recover the draft, change something with `plant`, then require `discard`
/// to refuse with `kind` before any step that changes the disk. Every file
/// stays as `plant` left it and nobody else takes the lease meanwhile.
#[cfg(unix)]
fn assert_discard_refused(
    store: &Store,
    id: DraftId,
    other: DraftId,
    plant: impl FnOnce(&Path) -> io::Result<()>,
    kind: ErrorKind,
    case: &str,
) -> io::Result<()> {
    let folder = store.folder(id);
    let found = store.recover(id)?;
    plant(&folder)?;
    let before = listing(&folder)?;
    let taken = probe_leases(store, &[other]);
    FAULT.set(Some((0, true)));
    let result = found.discard();
    assert!(!disarm(), "{case}");
    PROBE.set(None);
    assert_eq!(result.err().map(|error| error.kind()), Some(kind), "{case}");
    assert_eq!(taken.get(), 0, "{case}");
    assert_eq!(listing(&folder)?, before, "{case}");
    Ok(())
}

/// Flip one byte of a file in place, keeping its identity and size.
#[cfg(unix)]
fn flip(path: &Path, offset: usize) -> io::Result<()> {
    let mut bytes = fs::read(path)?;
    bytes[offset] ^= 1;
    fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .write_all(&bytes)
}

/// Files that change after recovery, or journals that recovery could not
/// verify completely, refuse before anything is removed. The verified text
/// can still be recovered afterwards, so refusing never costs the good prefix.
#[cfg(unix)]
#[test]
fn discard_refuses_unverified_or_changed_contents_before_any_removal() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(&dir.path().join("drafts"), 64)?;
    let other = store.create("other")?.id();
    let newest = |folder: &Path| journal_path(folder, 2);
    let older = |folder: &Path| journal_path(folder, 1);
    type Plant = Box<dyn Fn(&Path) -> io::Result<()>>;
    let after_recovery: [(&str, Plant, ErrorKind); 16] = [
        (
            "extra file",
            Box::new(|folder| fs::write(folder.join("notes.txt"), "keep")),
            ErrorKind::DirectoryNotEmpty,
        ),
        (
            "nested folder",
            Box::new(|folder| fs::create_dir(folder.join("nested"))),
            ErrorKind::DirectoryNotEmpty,
        ),
        (
            "added newer journal",
            Box::new(|folder| fs::write(journal_path(folder, 9), "keep")),
            ErrorKind::DirectoryNotEmpty,
        ),
        (
            "newest changed in place",
            Box::new(move |folder| flip(&newest(folder), FRAME_BYTES)),
            ErrorKind::InvalidData,
        ),
        (
            "newest grew",
            Box::new(move |folder| {
                let mut file = fs::OpenOptions::new().append(true).open(newest(folder))?;
                file.write_all(b"PD0")
            }),
            ErrorKind::InvalidData,
        ),
        (
            "newest replaced by the same bytes",
            Box::new(move |folder| replace_file(&newest(folder))),
            ErrorKind::AlreadyExists,
        ),
        (
            "newest removed",
            Box::new(move |folder| fs::remove_file(newest(folder))),
            ErrorKind::NotFound,
        ),
        (
            "replaced lease",
            Box::new(|folder| replace_file(&folder.join(LEASE))),
            ErrorKind::AlreadyExists,
        ),
        (
            "lease gained content",
            Box::new(|folder| fs::write(folder.join(LEASE), "keep")),
            ErrorKind::InvalidData,
        ),
        (
            "older replaced by the same bytes",
            Box::new(move |folder| replace_file(&older(folder))),
            ErrorKind::AlreadyExists,
        ),
        (
            "older removed",
            Box::new(move |folder| fs::remove_file(older(folder))),
            ErrorKind::NotFound,
        ),
        (
            "older damaged",
            Box::new(move |folder| flip(&older(folder), FRAME_BYTES - 6)),
            ErrorKind::InvalidData,
        ),
        (
            "older taken by another draft's journal",
            Box::new(move |folder| {
                fs::write(older(folder), encode(DraftId([7; 16]), 1, None, &[], "a"))
            }),
            ErrorKind::InvalidData,
        ),
        (
            "older with a second name",
            Box::new(move |folder| fs::hard_link(older(folder), folder.with_extension("second"))),
            ErrorKind::Unsupported,
        ),
        (
            "link in place of the older journal",
            Box::new(move |folder| {
                let outside = folder.with_extension("outside");
                fs::write(&outside, "keep")?;
                fs::remove_file(older(folder))?;
                std::os::unix::fs::symlink(outside, older(folder))
            }),
            ErrorKind::AlreadyExists,
        ),
        (
            "too many entries",
            Box::new(|folder| {
                (0..FOLDER_ENTRIES)
                    .try_for_each(|index| fs::write(folder.join(format!("extra-{index}")), "keep"))
            }),
            ErrorKind::DirectoryNotEmpty,
        ),
    ];
    for (case, plant, kind) in after_recovery {
        let id = dropped_with_stale(&store)?;
        assert_discard_refused(&store, id, other, plant, kind, case)?;
        // Only the newest journal decides what recovery returns, and a crowded
        // folder is not searched.
        if case == "too many entries" {
            let error = store.recover(id).err().map(|error| error.kind());
            assert_eq!(error, Some(ErrorKind::InvalidData));
        } else if !case.starts_with("newest") {
            assert_eq!(text(&store, id), ("b!".into(), 3), "{case}");
        }
    }

    // Journals recovery could not verify completely, newest or older. Each
    // case names the text recovery still returns.
    let append = |path: PathBuf, bytes: &[u8]| -> io::Result<()> {
        fs::OpenOptions::new()
            .append(true)
            .open(path)?
            .write_all(bytes)
    };
    let id_of = |folder: &Path| {
        let name = folder.file_name().and_then(|name| name.to_str());
        name.and_then(draft_id).expect("draft folder")
    };
    let before_recovery: [(&str, Plant, Option<&str>); 14] = [
        (
            "newer rejected",
            Box::new(|folder| {
                let mut bytes = fs::read(journal_path(folder, 2))?;
                bytes[FRAME_BYTES - 6] ^= 1;
                fs::write(journal_path(folder, 9), bytes)
            }),
            Some("b!"),
        ),
        (
            "newer unreadable",
            Box::new(|folder| {
                fs::copy(journal_path(folder, 2), journal_path(folder, 9))?;
                fs::hard_link(journal_path(folder, 9), folder.with_extension("second"))
            }),
            Some("b!"),
        ),
        (
            "newest larger than a journal",
            Box::new(move |folder| append(journal_path(folder, 2), &vec![0; JOURNAL_BYTES])),
            Some("b!"),
        ),
        (
            "newest with a torn tail",
            Box::new(move |folder| append(journal_path(folder, 2), b"PD0")),
            Some("b!"),
        ),
        (
            "newest with a damaged tail",
            Box::new(|folder| {
                let path = journal_path(folder, 2);
                let last = fs::metadata(&path)?.len() as usize - 1;
                flip(&path, last)
            }),
            Some("b"),
        ),
        (
            "newest with an unknown tail",
            Box::new(move |folder| append(journal_path(folder, 2), &[b'P'; FRAME_BYTES])),
            Some("b!"),
        ),
        (
            "no verified checkpoint",
            Box::new(|folder| {
                fs::remove_file(journal_path(folder, 1))?;
                flip(&journal_path(folder, 2), FRAME_BYTES - 6)
            }),
            None,
        ),
        (
            "older with a torn tail",
            Box::new(move |folder| append(journal_path(folder, 1), b"PD0")),
            Some("b!"),
        ),
        (
            "older damaged",
            Box::new(|folder| flip(&journal_path(folder, 1), FRAME_BYTES - 6)),
            Some("b!"),
        ),
        (
            "older another draft's journal",
            Box::new(|folder| {
                fs::write(
                    journal_path(folder, 1),
                    encode(DraftId([7; 16]), 1, None, &[], "a"),
                )
            }),
            Some("b!"),
        ),
        (
            "older unreadable",
            Box::new(|folder| {
                fs::hard_link(journal_path(folder, 1), folder.with_extension("second"))
            }),
            Some("b!"),
        ),
        (
            "lease with content",
            Box::new(|folder| fs::write(folder.join(LEASE), "keep")),
            Some("b!"),
        ),
        (
            // Journal 1 also holds sequence 2, where the newest starts.
            "older overlapping the newest",
            Box::new(move |folder| {
                let id = id_of(folder);
                let mut bytes = encode(id, 1, None, &[], "a");
                let (_, checksum, _) =
                    replay(&bytes, id, 1, None, &mut String::new()).map_err(invalid)?;
                let offsets = [1u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
                bytes.extend(encode(id, 2, Some(checksum), &offsets, "x"));
                fs::write(journal_path(folder, 1), bytes)
            }),
            Some("b!"),
        ),
        (
            "three verified journals",
            Box::new(move |folder| {
                let checkpoint = encode(id_of(folder), 0, None, &[], "z");
                fs::write(journal_path(folder, 0), checkpoint)
            }),
            Some("b!"),
        ),
    ];
    for (case, plant, expected) in before_recovery {
        let id = dropped_with_stale(&store)?;
        plant(&store.folder(id))?;
        let recovered = |store: &Store| -> io::Result<Option<String>> {
            let found = store.recover(id)?;
            Ok(found.prefix.as_ref().ok().map(|prefix| prefix.text.clone()))
        };
        assert_eq!(recovered(&store)?.as_deref(), expected, "{case}");
        assert_discard_refused(&store, id, other, |_| Ok(()), ErrorKind::InvalidData, case)?;
        // Whatever recovery verified is still there.
        assert_eq!(recovered(&store)?.as_deref(), expected, "{case}");
    }
    assert_eq!(text(&store, other), ("other".into(), 1));
    Ok(())
}

/// A journal with more frames than recovery reads still recovers its verified
/// prefix, but the draft cannot be discarded and keeps every file.
#[cfg(unix)]
#[test]
fn a_journal_over_the_record_budget_is_recovered_but_never_discarded() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let other = store.create("other")?.id();
    let mut journal = store.create("")?;
    for _ in 0..SUFFIX_RECORDS {
        journal.append(0..0, "")?.expect("room for the edit");
    }
    assert_eq!(journal.append(0..0, "")?, None);
    let id = journal.id();
    let active = journal.active.as_ref().expect("active journal");
    let sequence = active.sequence + 1;
    let frame = encode(id, sequence, Some(active.checksum), &[0; 8], "x");
    fs::OpenOptions::new()
        .append(true)
        .open(journal_path(&store.folder(id), 1))?
        .write_all(&frame)?;
    drop(journal);

    let found = store.recover(id)?;
    let prefix = found.prefix.as_ref().expect("verified prefix");
    assert_eq!(prefix.stopped, Some(Stop::Budget));
    assert_eq!((prefix.text.as_str(), prefix.sequence), ("", sequence - 1));
    assert_eq!(
        found.discard_status(),
        Err(DiscardRefusal::Suffix(Stop::Budget))
    );
    assert!(found.discard_incomplete().is_err());
    assert_discard_refused(
        &store,
        id,
        other,
        |_| Ok(()),
        ErrorKind::InvalidData,
        "budget",
    )?;
    assert_eq!(text(&store, id), (String::new(), sequence - 1));
    Ok(())
}

/// A folder without a lease is never discarded, and no lease is made for it.
#[cfg(unix)]
#[test]
fn a_folder_without_a_lease_is_never_reclaimed() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = store.create("kept")?.id();
    fs::remove_file(store.folder(id).join(LEASE))?;
    let before = tree(&store)?;
    let error = store.recover(id).err().expect("no lease");
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert_eq!(tree(&store)?, before);
    assert_eq!(store.list()?.ids, [id]);
    Ok(())
}

/// Killed at each step, discard never leaves an older journal without the
/// newest one, never lets anyone else take the lease and never touches
/// another draft. A leftover that still has its lease can be discarded again.
#[cfg(unix)]
#[test]
fn an_interrupted_discard_never_leaves_older_text_alone() -> io::Result<()> {
    for step in 0.. {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let other = store.create("other")?.id();
        let id = dropped_with_stale(&store)?;
        let found = store.recover(id)?;
        let taken = probe_leases(&store, &[other]);
        FAULT.set(Some((step, true)));
        let result = found.discard();
        let killed = disarm();
        PROBE.set(None);
        assert_eq!(taken.get(), 0, "step {step}");
        assert_eq!(result.is_err(), killed, "step {step}");
        assert_eq!(text(&store, other), ("other".into(), 1), "step {step}");

        let folder = store.folder(id);
        if !killed {
            assert!(!folder.exists());
            assert!(step > 3, "discard has real steps to interrupt");
            return Ok(());
        }
        if !folder.exists() {
            // Only syncing the root's entry was left.
            assert_eq!(drafts(&store), [other]);
            continue;
        }
        // Removing the older journal, syncing, then removing the newest.
        let journals = journal_count(&folder);
        assert_eq!(
            journals,
            [2, 1, 1].get(step).copied().unwrap_or(0),
            "step {step}"
        );
        match store.recover(id) {
            Ok(found) => {
                if journals > 0 {
                    let prefix = found.prefix.as_ref().expect("newest journal");
                    assert_eq!((prefix.text.as_str(), prefix.sequence), ("b!", 3));
                } else {
                    assert!(found.prefix.is_err(), "step {step}");
                }
                // The leftover is known, so discarding it again finishes.
                found.discard()?;
                assert_eq!(drafts(&store), [other], "step {step}");
            }
            Err(error) => {
                assert_eq!(error.kind(), ErrorKind::NotFound, "step {step}");
                assert_eq!(journals, 0, "no journal outlives the lease");
                assert_eq!(drafts(&store).len(), 2);
            }
        }
    }
    unreachable!("the discard ends")
}

/// Each file is checked again during removal. A journal changed in place
/// while the older one is removed keeps its identity, so only its bytes show
/// it. Content in the lease, or an entry added once no journal is left,
/// refuses before the lease goes. Whatever changed stays with the lease, and
/// another draft is untouched.
#[cfg(unix)]
#[test]
fn discard_checks_each_file_again_during_removal() -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let other = store.create("other")?.id();
    type Change = fn(&Path) -> io::Result<()>;
    let changes: [(&str, Change, ErrorKind); 3] = [
        (
            "newest changed in place",
            |folder| flip(&journal_path(folder, 2), FRAME_BYTES),
            ErrorKind::InvalidData,
        ),
        (
            "lease gained content",
            |folder| fs::write(folder.join(LEASE), "keep"),
            ErrorKind::InvalidData,
        ),
        (
            "entry added",
            |folder| fs::write(folder.join("notes.txt"), "keep"),
            ErrorKind::DirectoryNotEmpty,
        ),
    ];
    for (case, change, kind) in changes {
        let id = dropped_with_stale(&store)?;
        let folder = store.folder(id);
        let newest = journal_path(&folder, 2);
        let inode = fs::metadata(&newest)?.ino();
        let mut expected = fs::read(&newest)?;
        expected[FRAME_BYTES] ^= 1;
        let found = store.recover(id)?;
        let changed = Rc::new(Cell::new(false));
        let done = changed.clone();
        let target = folder.clone();
        // The newest changes once the older journal is going, as soon as
        // discard first reaches the disk. The others wait for no journal.
        let early = case.starts_with("newest");
        PROBE.set(Some(Box::new(move || {
            if !done.get() && (early || journal_count(&target) == 0) {
                change(&target).expect("change");
                done.set(true);
            }
        })));
        let result = found.discard();
        PROBE.set(None);
        assert!(changed.get(), "{case}");
        assert_eq!(result.err().map(|error| error.kind()), Some(kind), "{case}");
        assert!(!journal_path(&folder, 1).exists(), "{case}");
        assert!(folder.join(LEASE).exists(), "{case}");
        let lease: &[u8] = if case == "lease gained content" {
            b"keep"
        } else {
            b""
        };
        assert_eq!(fs::read(folder.join(LEASE))?, lease, "{case}");
        if early {
            assert_eq!(fs::metadata(&newest)?.ino(), inode, "{case}");
            assert_eq!(fs::read(&newest)?, expected, "{case}");
        } else {
            assert_eq!(journal_count(&folder), usize::from(case == "entry added"));
        }
        assert!(store.list()?.ids.contains(&id), "{case}");
    }
    assert_eq!(text(&store, other), ("other".into(), 1));
    Ok(())
}

/// A lease with content is not Pell's, so a folder holding only that lease
/// is refused and kept like any other unknown content.
#[cfg(unix)]
#[test]
fn a_lease_with_content_is_never_discarded() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let other = store.create("other")?.id();
    let id = store.create("lease")?.id();
    let folder = store.folder(id);
    fs::remove_file(journal_path(&folder, 1))?;
    fs::write(folder.join(LEASE), "keep")?;
    let found = store.recover(id)?;
    assert!(found.prefix.is_err());
    assert_eq!(found.discard_status(), Err(DiscardRefusal::Lease));
    assert!(found.discard_incomplete().is_err());
    assert_discard_refused(
        &store,
        id,
        other,
        |_| Ok(()),
        ErrorKind::InvalidData,
        "at recovery",
    )?;
    fs::write(folder.join(LEASE), "")?;
    assert_discard_refused(
        &store,
        id,
        other,
        |folder| fs::write(folder.join(LEASE), "keep"),
        ErrorKind::InvalidData,
        "after recovery",
    )?;
    assert_eq!(fs::read(folder.join(LEASE))?, b"keep");
    assert_eq!(text(&store, other), ("other".into(), 1));
    Ok(())
}
