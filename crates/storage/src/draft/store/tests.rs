use super::*;
use std::cell::Cell;

thread_local! {
    /// Steps left before a failure, and whether every later step fails too.
    static FAULT: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
    static FIRED: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn reach() -> io::Result<()> {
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
        ErrorKind::WouldBlock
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
    let start = journal.base.expect("durable journal");
    let prefix = read_journal(&folder, id, start)
        .expect("readable")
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
    let lock = File::open(root.join(LOCK))?;
    lock.lock()?;
    assert_eq!(
        store.create("a").err().expect("busy").kind(),
        ErrorKind::WouldBlock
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
