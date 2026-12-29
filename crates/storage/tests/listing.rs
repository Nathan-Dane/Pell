use pell_storage::listing::{BATCH_LIMIT, Batch, Entry, Kind, Listing, Root};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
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
    let Batch::Partial { entries, rest } = open(dir.path())?.next_batch(|| false) else {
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
    let missing = open(&path).err().expect("missing folder");
    assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    File::create_new(&path)?;
    let file = open(&path).err().expect("not a folder");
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
    let opened = open(&denied);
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
    link(dir.path(), &dir.path().join("loop"))?;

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
    assert_eq!(entries[0].path, dir.path().join(&name));

    // The same name also has to reach the folder when it is expanded.
    fs::remove_file(dir.path().join(&name))?;
    fs::create_dir(dir.path().join(&name))?;
    File::create_new(dir.path().join(&name).join("nested.md"))?;
    let nested = Root::open(dir.path())?.list(Path::new(&name))?;
    let Batch::Complete(nested) = nested.next_batch(|| false) else {
        panic!("a small folder completes in one batch");
    };
    assert_eq!(kinds(&nested), [(OsString::from("nested.md"), Kind::File)]);
    Ok(())
}

fn open(path: &Path) -> io::Result<Listing> {
    Root::open(path)?.list(Path::new(""))
}

fn complete(path: &Path) -> io::Result<Vec<Entry>> {
    match open(path)?.next_batch(|| false) {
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

/// Link a folder. On Windows this is a junction, which unlike a symbolic link
/// needs no extra privilege.
fn link(target: &Path, at: &Path) -> io::Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at)?;
    #[cfg(windows)]
    {
        let created = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(windows_path(at))
            .arg(windows_path(target))
            .output()?;
        assert!(created.status.success());
    }
    Ok(())
}

// Mklink reads a forward slash as the start of an option.
#[cfg(windows)]
fn windows_path(path: &Path) -> std::path::PathBuf {
    path.components().collect()
}

#[path = "listing/activation.rs"]
mod activation;
#[path = "listing/organize.rs"]
mod organize;

mod expansion {
    use super::*;

    /// `root/outer/inner/kept.md` beside `elsewhere/inner/secret.md`.
    fn fixture() -> io::Result<tempfile::TempDir> {
        let dir = tempfile::tempdir()?;
        fs::create_dir_all(dir.path().join("root/outer/inner"))?;
        fs::create_dir_all(dir.path().join("elsewhere/inner"))?;
        File::create_new(dir.path().join("root/outer/inner/kept.md"))?;
        File::create_new(dir.path().join("elsewhere/inner/secret.md"))?;
        Ok(dir)
    }

    #[test]
    fn expands_original_child_names_from_the_root() -> io::Result<()> {
        let dir = fixture()?;
        let path = dir.path().join("root");
        let root = Root::open(&path)?;
        // Listings of the same folder do not share a position.
        let first = root.list(Path::new(""))?;
        for listing in [root.list(Path::new(""))?, first] {
            let top = complete(listing);
            assert_eq!(names(&top), ["outer"]);
            assert_eq!(top[0].path, path.join("outer"));
        }
        let relative = Path::new("outer").join("inner");
        let inner = complete(root.list(&relative)?);
        assert_eq!(names(&inner), ["kept.md"]);
        assert_eq!(inner[0].path, path.join(&relative).join("kept.md"));
        Ok(())
    }

    #[test]
    fn a_folder_exchanged_for_a_link_is_refused() -> io::Result<()> {
        let dir = fixture()?;
        let root = Root::open(&dir.path().join("root"))?;
        assert_eq!(names(&complete(root.list(Path::new("outer"))?)), ["inner"]);

        let inner = dir.path().join("root/outer/inner");
        fs::rename(&inner, dir.path().join("moved"))?;
        link(&dir.path().join("elsewhere/inner"), &inner)?;
        // A trailing separator must not turn the link into its target.
        for relative in ["outer/inner", "outer/inner/"] {
            assert_error(root.list(Path::new(relative)), io::ErrorKind::NotADirectory);
        }
        Ok(())
    }

    #[test]
    fn an_ancestor_exchanged_for_a_link_is_refused() -> io::Result<()> {
        let dir = fixture()?;
        let root = Root::open(&dir.path().join("root"))?;
        let outer = dir.path().join("root/outer");
        fs::rename(&outer, dir.path().join("moved"))?;
        link(&dir.path().join("elsewhere"), &outer)?;
        // The path itself now resolves to a real folder outside the root.
        assert!(fs::exists(outer.join("inner/secret.md"))?);
        assert_error(
            root.list(Path::new("outer/inner")),
            io::ErrorKind::NotADirectory,
        );
        Ok(())
    }

    #[test]
    fn another_real_folder_with_the_same_name_is_a_new_observation() -> io::Result<()> {
        let dir = fixture()?;
        let root = Root::open(&dir.path().join("root"))?;
        let inner = dir.path().join("root/outer/inner");
        fs::rename(&inner, dir.path().join("moved"))?;
        fs::create_dir(&inner)?;
        File::create_new(inner.join("new.md"))?;
        let entries = complete(root.list(Path::new("outer/inner"))?);
        assert_eq!(names(&entries), ["new.md"]);
        Ok(())
    }

    #[test]
    fn a_replaced_root_is_refused_until_it_returns() -> io::Result<()> {
        let dir = fixture()?;
        let path = dir.path().join("root");
        let moved = dir.path().join("moved");
        let root = Root::open(&path)?;

        // An idle root does not stop its folder from being moved.
        fs::rename(&path, &moved)?;
        assert_error(root.list(Path::new("")), io::ErrorKind::NotFound);
        fs::create_dir(&path)?;
        assert_error(root.list(Path::new("")), io::ErrorKind::Other);
        fs::remove_dir(&path)?;
        link(&dir.path().join("elsewhere"), &path)?;
        assert!(fs::exists(path.join("inner/secret.md"))?);
        for relative in ["", "inner"] {
            assert_error(root.list(Path::new(relative)), io::ErrorKind::Other);
        }

        remove_link(&path)?;
        fs::rename(&moved, &path)?;
        assert_eq!(names(&complete(root.list(Path::new(""))?)), ["outer"]);
        Ok(())
    }

    #[test]
    fn a_chosen_link_is_followed_until_it_changes_target() -> io::Result<()> {
        let dir = fixture()?;
        let chosen = dir.path().join("chosen");
        link(&dir.path().join("root"), &chosen)?;
        let root = Root::open(&chosen)?;
        let entries = complete(root.list(Path::new("outer"))?);
        assert_eq!(names(&entries), ["inner"]);

        remove_link(&chosen)?;
        link(&dir.path().join("elsewhere"), &chosen)?;
        assert_error(root.list(Path::new("inner")), io::ErrorKind::Other);
        Ok(())
    }

    #[test]
    fn a_swap_between_batches_keeps_reading_the_open_folder() -> io::Result<()> {
        let dir = fixture()?;
        let inner = dir.path().join("root/outer/inner");
        for index in 0..BATCH_LIMIT {
            File::create_new(inner.join(index.to_string()))?;
        }
        let root = Root::open(&dir.path().join("root"))?;
        let Batch::Partial { mut entries, rest } =
            root.list(Path::new("outer/inner"))?.next_batch(|| false)
        else {
            panic!("more than one batch");
        };
        fs::rename(&inner, dir.path().join("moved"))?;
        link(&dir.path().join("elsewhere/inner"), &inner)?;
        entries.extend(complete(rest));

        let names = names(&entries);
        assert_eq!(names.len(), BATCH_LIMIT + 1);
        assert!(names.contains(&OsStr::new("kept.md")));
        assert!(!names.contains(&OsStr::new("secret.md")));
        Ok(())
    }

    #[test]
    fn only_child_names_below_the_root_are_accepted() -> io::Result<()> {
        let dir = fixture()?;
        let root = Root::open(&dir.path().join("root"))?;
        for relative in ["..", "outer/../..", "/"] {
            assert_error(root.list(Path::new(relative)), io::ErrorKind::InvalidInput);
        }
        assert_error(root.list(Path::new("gone")), io::ErrorKind::NotFound);
        Ok(())
    }

    // macOS has no direct way to ask which folders this process holds open.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn every_outcome_releases_the_folder() -> io::Result<()> {
        let dir = fixture()?;
        let path = dir.path().canonicalize()?.join("root");
        let outer = path.join("outer");
        let inner = outer.join("inner");
        let root = Root::open(&path)?;
        assert!(!is_open(&path)?);

        let listing = root.list(Path::new("outer/inner"))?;
        assert!(is_open(&inner)?);
        assert!(!is_open(&outer)?);
        assert!(!is_open(&path)?);
        drop(listing);
        assert!(!is_open(&inner)?);

        let listing = root.list(Path::new("outer/inner"))?;
        assert!(matches!(listing.next_batch(|| true), Batch::Cancelled));
        assert!(!is_open(&inner)?);

        let entries = complete(root.list(Path::new("outer/inner"))?);
        assert_eq!(names(&entries), ["kept.md"]);
        assert!(!is_open(&inner)?);

        assert_error(root.list(Path::new("outer/gone")), io::ErrorKind::NotFound);
        assert!(!is_open(&outer)?);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn is_open(path: &Path) -> io::Result<bool> {
        Ok(fs::read_dir("/proc/self/fd")?
            .flatten()
            .any(|fd| fs::read_link(fd.path()).is_ok_and(|target| target == path)))
    }

    /// Exclusive access fails while any other handle can read the path.
    #[cfg(windows)]
    pub(super) fn is_open(path: &Path) -> io::Result<bool> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let exclusive = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path);
        match exclusive {
            Ok(_) => Ok(false),
            Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(true),
            Err(error) => Err(error),
        }
    }

    #[cfg(unix)]
    fn remove_link(at: &Path) -> io::Result<()> {
        fs::remove_file(at)
    }

    #[cfg(windows)]
    fn remove_link(at: &Path) -> io::Result<()> {
        fs::remove_dir(at)
    }

    fn complete(listing: Listing) -> Vec<Entry> {
        match listing.next_batch(|| false) {
            Batch::Complete(entries) => entries,
            _ => panic!("the remaining entries fit in one batch"),
        }
    }

    fn names(entries: &[Entry]) -> Vec<&OsStr> {
        entries.iter().map(|entry| entry.name.as_os_str()).collect()
    }

    fn assert_error(result: io::Result<Listing>, kind: io::ErrorKind) {
        let error = result.err().expect("the listing is refused");
        assert_eq!(error.kind(), kind, "{error}");
    }
}
