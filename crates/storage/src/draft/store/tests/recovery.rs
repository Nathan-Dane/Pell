use super::*;
use crate::draft::crc32;

#[test]
fn discovery_never_creates_a_root_or_cleans_an_existing_one() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("drafts");
    assert!(Store::open_existing(&root, 8)?.is_none());
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    let original = store(&dir);
    let id = original.create("note")?.id();
    fs::write(original.folder(id).join("other"), b"keep")?;
    let before = tree(&original)?;
    FAULT.set(Some((0, false)));
    // At quota, skipping the parent sync would return QuotaExceeded.
    let opened = Store::open_existing(&root, 1)?.expect("present");
    assert!(!disarm(), "discovery touched the disk for writing");
    FAULT.set(Some((0, false)));
    let result = opened.create("must sync first");
    assert!(disarm());
    assert_eq!(
        result.err().expect("failed sync").kind(),
        ErrorKind::StorageFull
    );
    assert_eq!(tree(&original)?, before);
    assert_eq!(opened.list()?.ids, [id]);
    let found = opened.recover(id)?;
    assert_eq!(found.folder(), original.folder(id));
    assert_eq!(found.discard_status(), Err(DiscardRefusal::UnexpectedEntry));
    assert!(found.discard_incomplete().is_err());
    assert_eq!(tree(&original)?, before);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(root, &link)?;
    assert!(Store::open_existing(&link, 8).is_err());
    Ok(())
}

#[test]
fn maximum_label_and_text_leave_the_full_edit_budget() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let label = "é".repeat(512);
    let body = format!("\u{feff}{}", "a".repeat(131072 - 3));
    let mut journal = store.create_with_label(&body, &label)?;
    let id = journal.id();
    let path = journal_path(&store.folder(id), 1);
    assert_eq!(fs::metadata(&path)?.len(), 131072 + 1026 + 41);
    assert!(
        journal
            .checkpoint_with_label(&body, &format!("{label}x"))
            .is_err()
    );
    assert!(journal.append(0..body.len(), &body)?.is_some());
    let last = "z".repeat(262144 - body.len() - 2 * (41 + 8));
    assert!(journal.append(0..body.len(), &last)?.is_some());
    assert_eq!(journal.append(0..0, "x")?, None);
    assert_eq!(journal.sync()?, 3);
    assert_eq!(fs::metadata(&path)?.len(), 394283);
    let replayed = recover(&fs::read(&path)?, id, 1, 3).map_err(invalid)?;
    assert_eq!(replayed.stopped, None);
    assert_eq!(replayed.label, label);
    assert_eq!(replayed.text, last);
    let next = journal.checkpoint_with_label(&last, "next")?;
    assert!(!path.exists());
    drop(journal);
    let found = store.recover(id)?;
    let prefix = found.prefix.expect("rotated journal");
    assert_eq!(prefix.sequence, next);
    assert_eq!(prefix.text, last);
    assert_eq!(prefix.label, "next");
    assert_eq!(
        found.modified,
        Some(fs::metadata(journal_path(&store.folder(id), next))?.modified()?)
    );
    Ok(())
}

fn edit(bytes: &mut Vec<u8>, id: DraftId, sequence: u64, offsets: &[u8], text: &str) {
    let crc = u32::from_le_bytes(*bytes.last_chunk().expect("previous CRC"));
    bytes.extend(encode(id, sequence, Some(crc), offsets, text));
}

fn assert_kept(
    store: &Store,
    id: DraftId,
    reason: DiscardRefusal,
    expected: Option<&str>,
) -> io::Result<()> {
    let before = tree(store)?;
    let found = store.recover(id)?;
    assert_eq!(found.discard_status(), Err(reason));
    assert!(found.discard().is_err());
    assert!(store.recover(id)?.discard_incomplete().is_err());
    assert_eq!(store.list()?.ids, [id]);
    let again = store.recover(id)?;
    assert_eq!(
        again.prefix.as_ref().ok().map(|p| p.text.as_str()),
        expected
    );
    assert_eq!(tree(store)?, before);
    Ok(())
}

#[test]
fn pd02_is_refused_and_kept_byte_for_byte() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = store.create("old")?.id();
    let path = journal_path(&store.folder(id), 1);
    let mut bytes = fs::read(&path)?;
    bytes[..4].copy_from_slice(b"PD02");
    bytes[21..25].copy_from_slice(&3u32.to_le_bytes());
    bytes.drain(37..39);
    bytes.truncate(bytes.len() - 4);
    bytes.extend(crc32(&bytes).to_le_bytes());
    fs::write(path, bytes)?;
    assert_kept(
        &store,
        id,
        DiscardRefusal::Checkpoint(Stop::Unsupported),
        None,
    )
}

#[test]
fn a_good_neighbor_never_vouches_for_a_rejected_checkpoint() -> io::Result<()> {
    for bad in [1, 2] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let id = dropped_with_stale(&store)?;
        let path = journal_path(&store.folder(id), bad);
        let other = DraftId(id.0.map(|byte| !byte));
        let mut damaged = encode(other, bad, None, &[], "other");
        *damaged.last_mut().expect("CRC") ^= 1;
        let mut torn = encode(id, bad, None, &[], "ours");
        torn.pop();
        let mut checksum = encode(id, bad, None, &[], "ours");
        *checksum.last_mut().expect("CRC") ^= 1;
        for (bytes, stop) in [
            (damaged, Stop::Checksum),
            (torn, Stop::Torn),
            (checksum, Stop::Checksum),
            (vec![42], Stop::Torn),
            (vec![], Stop::Torn),
            (b"PD04".to_vec(), Stop::Unsupported),
            (encode(other, bad, None, &[], "foreign"), Stop::OtherDraft),
            (encode(id, 9, None, &[], "wrong start"), Stop::Disconnected),
        ] {
            fs::write(&path, bytes)?;
            let shown = if bad == 1 { "b!" } else { "a" };
            assert_kept(&store, id, DiscardRefusal::Checkpoint(stop), Some(shown))?;
        }
    }
    Ok(())
}

#[test]
fn all_other_suffix_stops_and_overlap_block_both_discard_routes() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = dropped_with_stale(&store)?;
    let path = journal_path(&store.folder(id), 1);
    let other = DraftId(id.0.map(|byte| !byte));
    for stop in [
        Stop::Unsupported,
        Stop::OtherDraft,
        Stop::Disconnected,
        Stop::InvalidRange,
        Stop::InvalidText,
        Stop::TooLarge,
    ] {
        let mut bytes = encode(id, 1, None, &[], "a");
        match stop {
            Stop::Unsupported => bytes.extend(b"PD02"),
            Stop::OtherDraft => edit(&mut bytes, other, 2, &[0; 8], ""),
            Stop::Disconnected => edit(&mut bytes, id, 3, &[0; 8], ""),
            Stop::InvalidRange => edit(&mut bytes, id, 2, &[1; 8], ""),
            Stop::InvalidText => edit(&mut bytes, id, 2, &[0; 8], "\0"),
            Stop::TooLarge => bytes.resize(bytes.len() + 262145, 0),
            _ => unreachable!(),
        }
        fs::write(&path, bytes)?;
        assert_kept(&store, id, DiscardRefusal::Suffix(stop), Some("b!"))?;
    }
    let mut bytes = encode(id, 1, None, &[], "a");
    edit(&mut bytes, id, 2, &[0; 8], "overlap");
    bytes.extend(b"PD0");
    fs::write(path, bytes)?;
    assert_kept(&store, id, DiscardRefusal::Overlap, Some("b!"))
}

fn interrupt(store: &Store, id: DraftId, start: u64, stop: Stop) -> io::Result<()> {
    let path = journal_path(&store.folder(id), start);
    let mut bytes = fs::read(&path)?;
    edit(
        &mut bytes,
        id,
        if start == 1 { 2 } else { 4 },
        &[0; 8],
        "lost",
    );
    match stop {
        Stop::Torn => {
            bytes.pop();
        }
        Stop::Checksum => *bytes.last_mut().expect("checksum") ^= 1,
        _ => unreachable!(),
    }
    fs::write(path, bytes)
}

#[test]
fn interrupted_suffix_on_either_journal_requires_explicit_review() -> io::Result<()> {
    for start in [1, 2] {
        for stop in [Stop::Torn, Stop::Checksum] {
            let dir = tempfile::tempdir()?;
            let store = store(&dir);
            let id = dropped_with_stale(&store)?;
            interrupt(&store, id, start, stop)?;
            let before = tree(&store)?;
            assert!(store.recover(id)?.discard().is_err());
            assert_eq!(tree(&store)?, before);
            let found = store.recover(id)?;
            assert_eq!(found.discard_status(), Ok(Some(stop)));
            assert_eq!(found.prefix.as_ref().expect("shown").text, "b!");
            found.discard_incomplete()?;
            assert!(store.list()?.ids.is_empty());
        }
    }
    Ok(())
}

#[test]
fn an_interruption_does_not_relax_lease_or_journal_count_limits() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = dropped_with_stale(&store)?;
    interrupt(&store, id, 1, Stop::Checksum)?;
    interrupt(&store, id, 2, Stop::Torn)?;
    let folder = store.folder(id);
    fs::write(folder.join(LEASE), b"keep")?;
    assert_kept(&store, id, DiscardRefusal::Lease, Some("b!"))?;
    fs::write(folder.join(LEASE), b"")?;
    fs::write(journal_path(&folder, 0), encode(id, 0, None, &[], "older"))?;
    assert_kept(&store, id, DiscardRefusal::TooManyJournals, Some("b!"))
}

#[test]
fn verified_empty_note_and_an_in_place_change_during_review() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let empty = store.create("")?.id();
    let found = store.recover(empty)?;
    assert_eq!(found.prefix.as_ref().expect("empty note").text, "");
    assert_eq!(found.discard_status(), Ok(None));
    found.discard()?;
    let id = dropped_with_stale(&store)?;
    interrupt(&store, id, 2, Stop::Torn)?;
    let found = store.recover(id)?;
    let path = journal_path(&store.folder(id), 2);
    flip(&path, fs::metadata(&path)?.len() as usize - 1)?;
    let before = tree(&store)?;
    assert!(found.discard_incomplete().is_err());
    assert_eq!(tree(&store)?, before);
    Ok(())
}

#[test]
fn a_new_lease_owner_keeps_the_shown_journal_after_the_older_unlink() -> io::Result<()> {
    for incomplete in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let id = dropped_with_stale(&store)?;
        if incomplete {
            interrupt(&store, id, 2, Stop::Torn)?;
        }
        let folder = store.folder(id);
        let shown = journal_path(&folder, 2);
        let bytes = fs::read(&shown)?;
        let found = store.recover(id)?;
        let other = Store::open_existing(&store.root, 8)?.expect("second owner");
        let replacement = Rc::new(RefCell::new(None));
        let held = replacement.clone();
        let older = journal_path(&folder, 1);
        let lease = folder.join(LEASE);
        PROBE.set(Some(Box::new(move || {
            // The first step after unlink is the folder sync.
            if !older.exists() && held.borrow().is_none() {
                replace_file(&lease).expect("replace lease");
                held.replace(Some(other.recover(id).expect("take replacement lease")));
            }
        })));
        let result = if incomplete {
            found.discard_incomplete()
        } else {
            found.discard()
        };
        PROBE.set(None);
        let owner = replacement.take().expect("second owner acquired the draft");
        assert_eq!(owner.prefix.as_ref().expect("shown text").text, "b!");
        assert_eq!(
            result.expect_err("replaced lease").kind(),
            ErrorKind::AlreadyExists
        );
        assert!(!journal_path(&folder, 1).exists());
        assert_eq!(fs::read(&shown)?, bytes);
        assert_eq!(
            store.recover(id).err().expect("still leased").kind(),
            ErrorKind::WouldBlock
        );
        drop(owner);
        assert_eq!(text(&store, id), ("b!".into(), 3));
    }
    Ok(())
}

#[test]
fn interrupted_removal_preserves_shown_text_until_its_unlink() -> io::Result<()> {
    // Older unlink, sync, shown unlink, sync, lease unlink, folder removal.
    for step in 0..=5 {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let id = dropped_with_stale(&store)?;
        interrupt(&store, id, 2, Stop::Checksum)?;
        let found = store.recover(id)?;
        FAULT.set(Some((step, true)));
        let result = found.discard_incomplete();
        assert!(disarm());
        assert_eq!(
            result.expect_err("interrupted").kind(),
            ErrorKind::StorageFull
        );
        let folder = store.folder(id);
        assert_eq!(journal_path(&folder, 1).exists(), step == 0);
        assert_eq!(journal_path(&folder, 2).exists(), step <= 2);
        assert_eq!(folder.join(LEASE).exists(), step <= 4);
        if step <= 2 {
            assert_eq!(text(&store, id), ("b!".into(), 3));
        } else if step <= 4 {
            assert!(store.recover(id)?.prefix.is_err());
        } else {
            assert_eq!(
                store.recover(id).err().expect("lease gone").kind(),
                ErrorKind::NotFound
            );
        }
    }
    Ok(())
}

const CHILD_ROOT: &str = "PELL_DRAFT_LOCK_TEST_ROOT";

#[test]
#[ignore = "spawned with a temporary store by the review test"]
fn try_held_draft() -> io::Result<()> {
    let root = PathBuf::from(std::env::var_os(CHILD_ROOT).expect("fixture"));
    let store = Store::open_existing(&root, 8)?.expect("existing");
    let id = store.list()?.ids[0];
    assert_eq!(
        store.recover(id).err().expect("held").kind(),
        ErrorKind::WouldBlock
    );
    File::create_new(root.with_file_name("observed"))?;
    Ok(())
}

#[test]
fn held_incomplete_review_excludes_another_process() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let id = store.create("held")?.id();
    interrupt(&store, id, 1, Stop::Torn)?;
    let found = store.recover(id)?;
    let status = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "draft::store::tests::recovery::try_held_draft",
        ])
        .env(CHILD_ROOT, &store.root)
        .status()?;
    assert!(status.success());
    assert!(dir.path().join("observed").exists());
    found.discard_incomplete()
}
