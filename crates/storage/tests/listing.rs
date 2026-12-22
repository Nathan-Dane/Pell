use pell_storage::listing::{BATCH_LIMIT, Batch, Entry, Kind, Listing};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::Path;

#[test]
fn lists_one_level_with_native_names_and_paths() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("folder"))?;
    File::create_new(dir.path().join("folder/nested.md"))?;
    File::create_new(dir.path().join("Blåbær 🌱.md"))?;

    let entries = complete(dir.path())?;
    let expected = [
        (OsString::from("Blåbær 🌱.md"), Kind::File),
        (OsString::from("folder"), Kind::Directory),
    ];
    assert_eq!(kinds(&entries), expected);
    for entry in &entries {
        assert_eq!(entry.path, dir.path().join(&entry.name));
        assert!(fs::exists(&entry.path)?);
    }

    let nested = complete(&dir.path().join("folder"))?;
    assert_eq!(kinds(&nested), [(OsString::from("nested.md"), Kind::File)]);
    Ok(())
}

#[test]
fn a_real_folder_continues_across_batches() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let total = BATCH_LIMIT + 1;
    for index in 0..total {
        File::create_new(dir.path().join(index.to_string()))?;
    }
    let Batch::Partial { entries, rest } = Listing::open(dir.path())?.next_batch(|| false) else {
        panic!("more than one batch");
    };
    assert_eq!(entries.len(), BATCH_LIMIT);
    let Batch::Complete(last) = rest.next_batch(|| false) else {
        panic!("one entry remains");
    };
    let names: BTreeSet<_> = entries.into_iter().chain(last).map(|e| e.name).collect();
    assert_eq!(names.len(), total);
    Ok(())
}

#[test]
fn empty_missing_and_ordinary_file_locations_differ() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(complete(dir.path())?.is_empty());

    let path = dir.path().join("note.md");
    let missing = Listing::open(&path).err().expect("missing folder");
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    File::create_new(&path)?;
    let file = Listing::open(&path).err().expect("not a folder");
    assert_eq!(file.kind(), io::ErrorKind::NotADirectory);
    Ok(())
}

#[cfg(unix)]
#[test]
fn links_and_special_files_are_reported_without_following() -> io::Result<()> {
    use std::os::unix::{fs::symlink, net::UnixListener};

    let dir = tempfile::tempdir()?;
    symlink(dir.path(), dir.path().join("loop"))?;
    symlink("missing", dir.path().join("dangling"))?;
    let _socket = UnixListener::bind(dir.path().join("socket"))?;

    let expected = [
        (OsString::from("dangling"), Kind::Link),
        (OsString::from("loop"), Kind::Link),
        (OsString::from("socket"), Kind::Unavailable),
    ];
    assert_eq!(kinds(&complete(dir.path())?), expected);
    // Asking for the link itself reads one level and reports the loop again.
    assert_eq!(kinds(&complete(&dir.path().join("loop"))?), expected);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_denied_folder_is_listed_but_cannot_be_opened() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir()?;
    let denied = dir.path().join("denied");
    fs::create_dir(&denied)?;
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000))?;
    let parent = complete(dir.path());
    let opened = Listing::open(&denied);
    // Restore access before asserting so the fixture can be removed.
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700))?;

    assert_eq!(
        kinds(&parent?),
        [(OsString::from("denied"), Kind::Directory)]
    );
    let error = opened.err().expect("denied folder");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_junction_loop_is_reported_without_following() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    // Unlike a symbolic link, a junction needs no extra privilege.
    let created = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dir.path().join("loop"))
        .arg(dir.path())
        .output()?;
    assert!(created.status.success());

    let expected = [(OsString::from("loop"), Kind::Link)];
    assert_eq!(kinds(&complete(dir.path())?), expected);
    assert_eq!(kinds(&complete(&dir.path().join("loop"))?), expected);
    Ok(())
}

// APFS refuses names that are not valid Unicode.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn names_that_are_not_unicode_survive() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let name: OsString = std::os::unix::ffi::OsStringExt::from_vec(b"note-\xff".to_vec());
    #[cfg(windows)]
    let name: OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0x6e, 0xd800]);
    assert!(name.to_str().is_none());

    let dir = tempfile::tempdir()?;
    File::create_new(dir.path().join(&name))?;
    let entries = complete(dir.path())?;
    assert_eq!(kinds(&entries), [(name.clone(), Kind::File)]);
    assert_eq!(entries[0].path, dir.path().join(name));
    Ok(())
}

fn complete(path: &Path) -> io::Result<Vec<Entry>> {
    match Listing::open(path)?.next_batch(|| false) {
        Batch::Complete(entries) => Ok(entries),
        Batch::Failed { error, .. } => Err(error),
        _ => panic!("a small folder completes in one batch"),
    }
}

fn kinds(entries: &[Entry]) -> Vec<(OsString, Kind)> {
    let mut kinds: Vec<_> = entries.iter().map(|e| (e.name.clone(), e.kind)).collect();
    kinds.sort_by(|a, b| a.0.cmp(&b.0));
    kinds
}
