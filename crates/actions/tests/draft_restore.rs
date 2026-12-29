#![cfg(any(target_os = "linux", target_os = "macos"))]

#[path = "draft_capture/support.rs"]
mod support;

use pell_actions::draft::{DraftIdentity, DraftStore, RecoveryStop, RestoreError};
use pell_actions::{EDITABLE_LIMIT, Edit, Rejection, Session};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use support::{BOM, assert_recovers, edit, folder, peek, scratch, text, type_at_end};

fn source(store: &DraftStore, prefix: &'static str, body: &str) -> DraftIdentity {
    let mut session =
        Session::bounded(String::new(), EDITABLE_LIMIT - prefix.len()).expect("bounded session");
    let mut worker = session.protect(prefix).expect("recording");
    type_at_end(&mut session, body);
    assert!(worker.serve_next(store));
    worker.draft().expect("initial source checkpoint")
}

fn journal(dir: &Path, id: DraftIdentity) -> PathBuf {
    folder(dir, id).join("0000000000000001.draft")
}

fn assert_draft_folders(dir: &Path, ids: &[DraftIdentity]) {
    let mut actual = Vec::new();
    for entry in fs::read_dir(dir.join("drafts")).expect("temporary store") {
        let entry = entry.expect("store entry");
        if entry.file_type().expect("entry type").is_dir() {
            actual.push(entry.path());
        }
    }
    actual.sort_unstable();
    let mut expected: Vec<_> = ids.iter().map(|&id| folder(dir, id)).collect();
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

#[test]
fn fresh_copy_preserves_history_boundary_and_exact_bytes_after_edits() {
    let (dir, store) = scratch();
    let body = "é\r\nα\nβ\r𝄞";
    let mut old = Session::bounded(String::new(), EDITABLE_LIMIT - BOM.len()).expect("session");
    let mut writer = old.protect(BOM).expect("recording");
    type_at_end(&mut old, body);
    assert!(writer.serve_next(&store));
    assert!(old.document().can_undo());
    let original = writer.draft().expect("original");
    let before = fs::read(journal(dir.path(), original)).expect("original bytes");
    drop(writer);

    let restored = store.restore(original).expect("restore");
    let (mut session, prefix) = restored.session.into_parts();
    assert!(!session.document().can_undo());
    assert!(!session.document().can_redo());
    assert!(!session.snapshot().same_session(old.snapshot()));
    assert_eq!(
        session.apply(old.snapshot(), Edit::Undo).err(),
        Some(Rejection::Stale)
    );
    assert_eq!(prefix, BOM);
    assert_eq!(session.byte_limit(), Some(EDITABLE_LIMIT - BOM.len()));
    assert_eq!(text(&session), body);
    assert_eq!(restored.source.sequence, 1);
    assert_eq!(restored.source.stopped, None);
    assert_eq!(session.refresh_protection(), None);
    assert_draft_folders(dir.path(), &[original]);
    let mut worker = session
        .protect_modified(prefix, &restored.label)
        .expect("independent protection");
    assert!(worker.serve_next(&store));
    let new = worker.draft().expect("copy checkpoint");
    assert_ne!(original, new);
    assert_eq!(
        session.refresh_protection().expect("protected").durable,
        Some(1)
    );
    assert_recovers(dir.path(), original, 1, &format!("{BOM}{body}"));
    assert!(matches!(store.restore(new), Err(RestoreError::Read(error))
        if error.kind() == ErrorKind::WouldBlock));
    assert_draft_folders(dir.path(), &[original, new]);
    assert_eq!(
        peek(dir.path(), new).text.as_bytes(),
        format!("{BOM}{body}").as_bytes()
    );
    assert_eq!(
        fs::read(journal(dir.path(), original)).expect("original"),
        before
    );

    edit(
        &mut session,
        Edit::Replace {
            range: 0..2,
            value: "€",
        },
    );
    assert!(worker.serve_next(&store));
    assert_eq!(
        session.refresh_protection().expect("protected").durable,
        Some(2)
    );
    assert!(session.document().can_undo());
    type_at_end(&mut session, "ø");
    assert!(worker.serve_next(&store));
    drop(worker);
    assert_eq!(
        session.refresh_protection().expect("protected").durable,
        Some(3)
    );
    assert_recovers(dir.path(), new, 3, "\u{feff}€\r\nα\nβ\r𝄞ø");
    assert_recovers(dir.path(), original, 1, &format!("{BOM}{body}"));
}

#[test]
fn full_store_allows_restore_without_touching_or_leasing_the_original() {
    let (dir, store) = scratch();
    let id = source(&store, "", "quota");
    let path = journal(dir.path(), id);
    let before = fs::read(&path).expect("original");
    let full = DraftStore::open(&dir.path().join("drafts"), 1).expect("one slot");
    let copy = full.restore(id).expect("read at quota");
    let (mut session, prefix) = copy.session.into_parts();
    assert_eq!(text(&session), "quota");
    assert_eq!(session.refresh_protection(), None);
    let mut worker = session.protect_modified(prefix, "").expect("protection");
    assert!(worker.serve_next(&full));
    assert_eq!(
        session.refresh_protection().expect("recording").failure,
        Some(ErrorKind::QuotaExceeded)
    );
    assert_draft_folders(dir.path(), &[id]);
    assert_eq!(fs::read(path).expect("original"), before);
    assert_recovers(dir.path(), id, 1, "quota");
}

#[test]
fn torn_suffix_yields_verified_prefix_and_preserves_original() {
    let (dir, store) = scratch();
    let mut session = Session::bounded(String::new(), EDITABLE_LIMIT - BOM.len()).expect("session");
    let mut worker = session.protect(BOM).expect("recording");
    for value in ["α\r\n", "tail"] {
        type_at_end(&mut session, value);
        assert!(worker.serve_next(&store));
    }
    let id = worker.draft().expect("original");
    drop(worker);
    let path = journal(dir.path(), id);
    let mut torn = fs::read(&path).expect("journal");
    torn.pop();
    fs::write(&path, &torn).expect("torn suffix fixture");
    let copy = store.restore(id).expect("verified prefix can be copied");
    assert_eq!(copy.source.sequence, 1);
    assert_eq!(copy.source.stopped, Some(RecoveryStop::Torn));
    let (session, prefix) = copy.session.into_parts();
    assert_eq!(prefix, BOM);
    assert_eq!(text(&session), "α\r\n");
    assert_draft_folders(dir.path(), &[id]);
    assert_eq!(fs::read(path).expect("untouched torn original"), torn);
}

#[test]
fn original_recovers_when_copy_journal_is_missing_or_changed() {
    for remove in [true, false] {
        let (dir, store) = scratch();
        let original = source(&store, BOM, "kept");
        let before = fs::read(journal(dir.path(), original)).expect("original journal");
        let restored = store.restore(original).expect("copy");
        let (mut session, prefix) = restored.session.into_parts();
        let mut writer = session.protect_modified(prefix, "").expect("recording");
        assert!(writer.serve_next(&store));
        let copy = writer.draft().expect("fresh checkpoint");
        assert_ne!(copy, original);
        let path = journal(dir.path(), copy);
        if remove {
            fs::remove_file(path).expect("remove copy journal from the temporary store");
        } else {
            let mut changed = fs::read(&path).expect("copy journal");
            *changed.last_mut().expect("checksum") ^= 1;
            fs::write(path, changed).expect("damage copy journal in the temporary store");
        }

        assert_recovers(dir.path(), original, 1, "\u{feff}kept");
        drop(writer);
        let stop = if remove {
            RecoveryStop::Torn
        } else {
            RecoveryStop::Checksum
        };
        assert!(
            matches!(store.restore(copy), Err(RestoreError::NoCheckpoint(reason))
            if reason == stop)
        );
        assert_recovers(dir.path(), original, 1, "\u{feff}kept");
        assert_eq!(
            fs::read(journal(dir.path(), original)).expect("original journal"),
            before
        );
        assert_draft_folders(dir.path(), &[original, copy]);
    }
}

#[test]
fn busy_original_refuses_copy_until_its_writer_releases_the_lease() {
    let (dir, store) = scratch();
    let mut session = Session::bounded(String::new(), EDITABLE_LIMIT).expect("session");
    let mut worker = session.protect("").expect("recording");
    type_at_end(&mut session, "leased");
    assert!(worker.serve_next(&store));
    let original = worker.draft().expect("original");
    let other = DraftStore::open(&dir.path().join("drafts"), 4).expect("second store");
    assert!(
        matches!(other.restore(original), Err(RestoreError::Read(error))
        if error.kind() == ErrorKind::WouldBlock)
    );
    assert_draft_folders(dir.path(), &[original]);

    drop(worker);
    let restored = other.restore(original).expect("copy after lease release");

    assert_recovers(dir.path(), original, 1, "leased");
    assert_eq!(text(&restored.session.into_parts().0), "leased");
    assert_draft_folders(dir.path(), &[original]);
}

#[test]
fn rejected_newer_checkpoint_preserves_fallback_diagnostics() {
    let (dir, store) = scratch();
    let original = source(&store, "", "verified");
    let newer = folder(dir.path(), original).join("0000000000000002.draft");
    fs::copy(journal(dir.path(), original), &newer).expect("private fixture file");
    let mut torn = fs::read(&newer).expect("copied checkpoint");
    torn.pop();
    fs::write(&newer, &torn).expect("incomplete newer checkpoint");
    let restored = store.restore(original).expect("copy older checkpoint");

    assert_eq!(restored.source.sequence, 1);
    assert_eq!(restored.source.stopped, None);
    assert_eq!(restored.source.newer_rejected, Some(RecoveryStop::Torn));
    assert_eq!(restored.source.newer_unreadable, None);
    assert_eq!(text(&restored.session.into_parts().0), "verified");
    assert_draft_folders(dir.path(), &[original]);
    assert_eq!(fs::read(newer).expect("untouched newer checkpoint"), torn);
}
