//! Fixtures shared by the draft capture tests. Every store lives in a fresh
//! temporary folder, so no test touches a person's drafts.

use pell_actions::draft::{DraftIdentity, DraftStore};
use pell_actions::{Edit, EditOutcome, Session};
use pell_storage::draft::store::Store;
use pell_storage::draft::{DraftId, Prefix, recover};
use std::fs;
use std::path::{Path, PathBuf};

pub const BOM: &str = "\u{feff}";

pub fn text(session: &Session) -> String {
    let content = session.document().content();
    content
        .chunks(0..content.len_bytes())
        .expect("whole document range is valid UTF-8")
        .collect()
}

pub fn edit(session: &mut Session, edit: Edit<'_>) -> EditOutcome {
    session
        .apply(session.snapshot(), edit)
        .expect("editing continues whatever the draft does")
}

pub fn type_at_end(session: &mut Session, value: &str) -> EditOutcome {
    let end = session.document().content().len_bytes();
    edit(
        session,
        Edit::Replace {
            range: end..end,
            value,
        },
    )
}

/// A fresh, exclusive temporary folder with a store below it.
pub fn scratch() -> (tempfile::TempDir, DraftStore) {
    let dir = tempfile::Builder::new()
        .prefix("pell-capture-")
        .tempdir()
        .expect("temporary directory");
    let store = DraftStore::open(&dir.path().join("drafts"), 4).expect("store");
    (dir, store)
}

pub fn folder(dir: &Path, draft: DraftIdentity) -> PathBuf {
    dir.join("drafts")
        .join(format!("{:032x}", u128::from_be_bytes(*draft.as_bytes())))
}

/// Read the newest journal without taking the lease, so a live draft can be
/// checked at each durable sequence.
pub fn peek(dir: &Path, draft: DraftIdentity) -> Prefix {
    let folder = folder(dir, draft);
    let start = fs::read_dir(&folder)
        .expect("draft folder")
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            u64::from_str_radix(name.strip_suffix(".draft")?, 16).ok()
        })
        .max()
        .expect("a journal");
    let bytes = fs::read(folder.join(format!("{start:016x}.draft"))).expect("journal bytes");
    recover(&bytes, DraftId(*draft.as_bytes()), start, 8192).expect("verified prefix")
}

/// Under a fresh lease, the draft holds exactly `expected` at `sequence`.
pub fn assert_recovers(dir: &Path, draft: DraftIdentity, sequence: u64, expected: &str) {
    let store = Store::open(&dir.join("drafts"), 4).expect("recovery store");
    let recovery = store
        .recover(DraftId(*draft.as_bytes()))
        .expect("fresh lease");
    let prefix = recovery.prefix.expect("verified checkpoint");
    assert_eq!(prefix.stopped, None);
    assert_eq!(prefix.sequence, sequence);
    assert_eq!(prefix.text.as_bytes(), expected.as_bytes());
    assert_eq!(recovery.newer_rejected, None);
    assert_eq!(recovery.newer_unreadable, None);
}
