use pell_actions::browse::{BrowseError, BrowseFiles, EntryKind, FolderBatch, ListedEntry};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

/// A folder that removes itself, so no test needs another dependency.
struct Folder(PathBuf);

impl Folder {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "pell-browse-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().canonicalize()?.join(name);
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(names: &[&str]) -> Vec<OsString> {
    names.iter().map(OsString::from).collect()
}

fn list(root: &Path, below: &[&str]) -> Result<Vec<ListedEntry>, BrowseError> {
    let root = BrowseFiles::Native.open(root.to_owned())?;
    match root.list(&names(below))?.next_batch(|| false) {
        FolderBatch::Complete(mut entries) => {
            entries.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(entries)
        }
        _ => panic!("a small folder completes in one batch"),
    }
}

fn entry(name: &str, kind: EntryKind) -> ListedEntry {
    ListedEntry {
        name: name.into(),
        kind,
    }
}

#[test]
fn a_picked_root_lists_real_folders_one_level_at_a_time() -> io::Result<()> {
    let folder = Folder::new()?;
    fs::create_dir(folder.0.join("Transport"))?;
    fs::write(folder.0.join("Transport/Route.csv"), "")?;
    fs::write(folder.0.join("Lake Sils.md"), "")?;

    assert_eq!(
        list(&folder.0, &[]),
        Ok(vec![
            entry("Lake Sils.md", EntryKind::File),
            entry("Transport", EntryKind::Folder),
        ])
    );
    assert_eq!(
        list(&folder.0, &["Transport"]),
        Ok(vec![entry("Route.csv", EntryKind::File)])
    );
    assert_eq!(list(&folder.0, &["Gone"]), Err(BrowseError::Missing));
    assert_eq!(
        list(&folder.0, &["Lake Sils.md"]),
        Err(BrowseError::NotFolder)
    );
    Ok(())
}

#[test]
fn a_replaced_root_is_told_apart_from_other_failures() -> io::Result<()> {
    let folder = Folder::new()?;
    let picked = folder.0.join("picked");
    fs::create_dir(&picked)?;
    let Ok(root) = BrowseFiles::Native.open(picked.clone()) else {
        panic!("the picked folder opens");
    };
    fs::rename(&picked, folder.0.join("moved"))?;
    assert!(matches!(root.list(&[]), Err(BrowseError::Missing)));
    fs::create_dir(&picked)?;
    assert!(matches!(root.list(&[]), Err(BrowseError::Replaced)));
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_is_reported_and_never_followed() -> io::Result<()> {
    let folder = Folder::new()?;
    std::os::unix::fs::symlink(&folder.0, folder.0.join("loop"))?;
    assert_eq!(
        list(&folder.0, &[]),
        Ok(vec![entry("loop", EntryKind::Link)])
    );
    assert_eq!(list(&folder.0, &["loop"]), Err(BrowseError::NotFolder));
    Ok(())
}

#[test]
fn a_listed_file_keeps_native_names_and_refuses_other_routes() -> io::Result<()> {
    let folder = Folder::new()?;
    let Ok(root) = BrowseFiles::Native.open(folder.0.clone()) else {
        panic!("the picked folder opens");
    };
    let Some(file) = root.file(names(&["Transport", "Blåbær 🌱.md"])) else {
        panic!("two child names");
    };
    assert_eq!(
        file.components(),
        [OsStr::new("Transport"), OsStr::new("Blåbær 🌱.md")]
    );
    assert_eq!(file.root().path(), folder.0);

    for hostile in ["", ".", "..", "/", "a/b", "a/", "/etc"] {
        assert!(
            root.file(names(&["Transport", hostile])).is_none(),
            "{hostile}"
        );
        assert!(matches!(
            root.list(&names(&[hostile])),
            Err(BrowseError::Failed)
        ));
    }
    assert!(root.file(Vec::new()).is_none());
    Ok(())
}
