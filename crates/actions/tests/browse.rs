use pell_actions::browse::{
    BrowseError, BrowseFiles, EntryKind, FolderBatch, ListedEntry, PinnedFile,
};
use pell_actions::files::{PageReader, ReadError, SourcePage, SourceSpan};
use std::{
    ffi::{OsStr, OsString},
    fs,
    io::{self, Write},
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

const TEXT: &str = "\u{feff}one\r\nBlåbær 🌱\n";

fn pin(root: &Path, below: &[&str]) -> Result<PinnedFile, BrowseError> {
    let root = BrowseFiles::Native.open(root.to_owned())?;
    root.file(names(below)).expect("child names").open()
}

fn append(page: &SourcePage, bytes: &mut Vec<u8>) {
    for span in &page.spans {
        bytes.extend_from_slice(match span {
            SourceSpan::Text(text) => text.as_bytes(),
            SourceSpan::Raw(raw) => raw,
        });
    }
}

fn read_all(mut reader: PageReader) -> Vec<u8> {
    let mut bytes = Vec::new();
    for index in 0.. {
        let page = reader.page(index).expect("page of the pinned file");
        append(&page, &mut bytes);
        if !page.more {
            break;
        }
    }
    bytes
}

#[test]
fn a_pinned_file_keeps_its_bytes_and_identity_after_a_swap() -> io::Result<()> {
    let folder = Folder::new()?;
    fs::create_dir(folder.0.join("Transport"))?;
    let path = folder.0.join("Transport").join("Blåbær 🌱.md");
    fs::write(&path, TEXT)?;
    let below = ["Transport", "Blåbær 🌱.md"];

    let pinned = pin(&folder.0, &below).expect("listed file");
    assert_eq!(pinned.label(), path);
    assert!(pinned.same_file(&pin(&folder.0, &below).expect("same file")));

    // This reader has not opened anything when the name changes hands.
    let waiting = pinned.reader();
    fs::rename(&path, folder.0.join("moved.md"))?;
    fs::write(&path, "substitute")?;
    assert_eq!(read_all(waiting), TEXT.as_bytes());
    assert_eq!(read_all(pinned.clone().reader()), TEXT.as_bytes());

    let substitute = pin(&folder.0, &below).expect("substitute");
    assert_eq!(substitute.label(), pinned.label());
    assert!(!pinned.same_file(&substitute));
    assert!(pinned.same_file(&pin(&folder.0, &["moved.md"]).expect("moved file")));
    Ok(())
}

#[test]
fn pinned_readers_are_independent_and_retry_the_same_file() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("large.bin");
    // Raw bytes keep every page to one window.
    let mut input: Vec<u8> = (0..20_000_u32).map(|index| (index % 251) as u8).collect();
    fs::write(&path, &input)?;
    let pinned = pin(&folder.0, &["large.bin"]).expect("listed file");

    let mut readers = [pinned.reader(), pinned.reader()];
    let mut seen = [Vec::new(), Vec::new()];
    for index in 0..3 {
        for (reader, seen) in readers.iter_mut().zip(&mut seen) {
            let page = reader.page(index).expect("page of the original");
            append(&page, seen);
            assert_eq!(page.more, index != 2);
        }
        if index == 0 {
            fs::rename(&path, folder.0.join("moved"))?;
            fs::write(&path, "substitute")?;
        }
    }
    assert!(seen.iter().all(|seen| *seen == input));

    // An edit in place ends the readers that saw the earlier bytes. Only a new
    // reader accepts the edit, and it stays with the original file.
    let mut writer = fs::File::options()
        .append(true)
        .open(folder.0.join("moved"))?;
    writer.write_all(b"more")?;
    for reader in &mut readers {
        for _ in 0..2 {
            assert!(matches!(reader.page(0), Err(ReadError::Changed)));
        }
    }
    input.extend_from_slice(b"more");
    assert_eq!(read_all(pinned.reader()), input);
    Ok(())
}

#[test]
fn a_file_below_a_stale_root_is_refused() -> io::Result<()> {
    let folder = Folder::new()?;
    let picked = folder.0.join("picked");
    fs::create_dir(&picked)?;
    fs::write(picked.join("note.md"), TEXT)?;
    let root = BrowseFiles::Native
        .open(picked.clone())
        .expect("picked folder");
    let file = root.file(names(&["note.md"])).expect("child name");

    fs::rename(&picked, folder.0.join("moved"))?;
    assert_eq!(file.open().err(), Some(BrowseError::Missing));
    fs::create_dir(&picked)?;
    fs::write(picked.join("note.md"), "substitute")?;
    assert_eq!(file.open().err(), Some(BrowseError::Replaced));
    Ok(())
}

#[test]
fn only_an_existing_regular_file_can_be_pinned() -> io::Result<()> {
    let folder = Folder::new()?;
    fs::create_dir(folder.0.join("Transport"))?;
    fs::write(folder.0.join("note.md"), TEXT)?;
    let refusal = |below: &[&str]| pin(&folder.0, below).err();

    assert_eq!(refusal(&["gone.md"]), Some(BrowseError::Missing));
    assert_eq!(refusal(&["Transport"]), Some(BrowseError::Unsupported));
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_or_above_it_is_refused() -> io::Result<()> {
    use std::os::unix::fs::symlink;

    let folder = Folder::new()?;
    fs::create_dir(folder.0.join("Transport"))?;
    fs::write(folder.0.join("Transport").join("note.md"), TEXT)?;
    symlink("Transport/note.md", folder.0.join("link.md"))?;
    symlink("Transport", folder.0.join("linked"))?;

    let refusal = |below: &[&str]| pin(&folder.0, below).err();
    assert_eq!(refusal(&["link.md"]), Some(BrowseError::Unsupported));
    assert_eq!(
        refusal(&["linked", "note.md"]),
        Some(BrowseError::NotFolder)
    );
    Ok(())
}

#[cfg(feature = "test-support")]
#[test]
fn a_scripted_root_never_falls_back_to_a_real_path() -> io::Result<()> {
    let folder = Folder::new()?;
    fs::write(folder.0.join("note.md"), TEXT)?;
    let root = BrowseFiles::fixture(|_| Err(BrowseError::Missing))
        .open(folder.0.clone())
        .expect("scripted folder");
    let file = root.file(names(&["note.md"])).expect("child name");
    assert_eq!(file.open().err(), Some(BrowseError::Unsupported));
    Ok(())
}
