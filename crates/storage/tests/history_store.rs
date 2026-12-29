#![cfg(all(
    feature = "test-support",
    any(target_os = "linux", target_os = "macos")
))]

use pell_document::EDITABLE_LIMIT;
use pell_storage::history::store::Archive;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn reopen_preserves_commit_order_identity_and_exact_bytes() -> io::Result<()> {
    let rows = [(9, "\u{feff}é\r\nα\n"), (8, ""), (8, "🦀\r")];
    let archive = Archive::fixture(&rows)?;
    let first = archive.read()?;
    let ids: Vec<_> = first.iter().map(|version| version.id).collect();
    drop(first);
    let reopened = archive.read()?;
    assert_eq!(reopened.len(), rows.len());
    for (i, version) in reopened.iter().enumerate() {
        assert_eq!(ids[i], version.id);
        assert_eq!((version.saved_seconds, version.text.as_str()), rows[i]);
    }
    assert_ne!(ids[0], Archive::fixture(&rows)?.read()?[0].id);
    Ok(())
}

#[test]
fn reject_tail_loss_reordering_and_trailing_bytes_before_exposing_any_row() -> io::Result<()> {
    let archive = Archive::fixture(&[(1, "ab"), (2, "cd")])?;
    let path = archive.fixture_path();
    let bytes = fs::read(&path)?;
    let mut swapped = bytes.clone();
    swapped[24..].rotate_left(14);
    for damaged in [
        bytes[..bytes.len() - 14].to_vec(),
        swapped,
        [bytes.as_slice(), b"!"].concat(),
    ] {
        fs::write(&path, damaged)?;
        assert_eq!(
            archive.read().err().expect("damage").kind(),
            ErrorKind::InvalidData
        );
    }
    Ok(())
}

#[test]
fn reject_links_permission_changes_and_even_identical_substitutes() -> io::Result<()> {
    let archive = Archive::fixture(&[(1, "abc")])?;
    let path = archive.fixture_path();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    assert!(archive.read().is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let original = path.with_extension("original");
    fs::rename(&path, &original)?;
    symlink(&original, &path)?;
    assert!(archive.read().is_err());
    let other = path.with_extension("other");
    fs::copy(&original, &other)?;
    fs::rename(&other, &path)?;
    assert!(archive.read().is_err());
    assert_eq!(fs::read(original)?, fs::read(path)?);
    Ok(())
}

#[test]
fn reject_invalid_or_unbounded_fixture_inputs() -> io::Result<()> {
    assert!(Archive::fixture(&[(1, "a\0b")]).is_err());
    assert!(Archive::fixture(&[(1, ""); 21]).is_err());
    let text = "a".repeat(EDITABLE_LIMIT);
    assert_eq!(Archive::fixture(&[(1, &text)])?.read()?[0].text, text);
    assert!(Archive::fixture(&[(1, &format!("\u{feff}{text}"))]).is_err());
    Ok(())
}
