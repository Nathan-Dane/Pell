use pell_actions::browse::{
    BrowseError, BrowseFiles, BrowseRoot, EntryKind, FolderBatch, ListedEntry, ListedFile,
    ListedFolder, PinnedFile,
};
use pell_actions::{
    OpenId,
    files::{
        CheckedFiles, DiskVersion, HeldFile, HeldOwner, PageReader, ReadError, SourcePage,
        SourceSpan,
    },
};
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

fn open(root: &Path) -> Result<BrowseRoot, BrowseError> {
    BrowseFiles::Native.open(root.to_owned())
}

fn read(folder: &ListedFolder) -> Result<Vec<ListedEntry>, BrowseError> {
    match folder.list()?.next_batch(|| false) {
        FolderBatch::Complete(entries) => Ok(entries),
        _ => panic!("a small folder completes in one batch"),
    }
}

/// Reach a folder through the listing of each one above it.
fn below(root: &BrowseRoot, names: &[&str]) -> Result<ListedFolder, BrowseError> {
    let mut folder = root.folder();
    for name in names {
        let entries = read(&folder)?;
        let entry = entries.iter().find(|entry| entry.name() == *name);
        let listed = entry.expect("listed entry").folder();
        folder = listed.expect("listed as a folder");
    }
    Ok(folder)
}

fn entries(root: &BrowseRoot, names: &[&str]) -> Result<Vec<ListedEntry>, BrowseError> {
    read(&below(root, names)?)
}

fn list(root: &Path, below: &[&str]) -> Result<Vec<(OsString, EntryKind)>, BrowseError> {
    let mut listed: Vec<_> = entries(&open(root)?, below)?
        .iter()
        .map(|entry| (entry.name().to_owned(), entry.kind()))
        .collect();
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(listed)
}

/// Take the file from the listing of its folder, as a window does.
fn file(root: &BrowseRoot, folder: &[&str], name: &str) -> ListedFile {
    entries(root, folder)
        .expect("listed folder")
        .iter()
        .find(|entry| entry.name() == name)
        .expect("listed entry")
        .file()
        .expect("listed as a file")
}

fn entry(name: &str, kind: EntryKind) -> (OsString, EntryKind) {
    (name.into(), kind)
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

    // The same names lead to nothing, and then to a file.
    let root = open(&folder.0).expect("picked folder");
    let transport = below(&root, &["Transport"]).expect("listed folder");
    fs::remove_dir_all(folder.0.join("Transport"))?;
    assert_eq!(read(&transport).err(), Some(BrowseError::Missing));
    fs::write(folder.0.join("Transport"), "")?;
    assert_eq!(read(&transport).err(), Some(BrowseError::NotFolder));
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
    assert!(matches!(root.folder().list(), Err(BrowseError::Missing)));
    fs::create_dir(&picked)?;
    assert!(matches!(root.folder().list(), Err(BrowseError::Replaced)));
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_is_reported_and_never_followed() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("loop");
    fs::create_dir(&path)?;
    let root = open(&folder.0).expect("picked folder");
    let listed = below(&root, &["loop"]).expect("listed folder");

    fs::remove_dir(&path)?;
    std::os::unix::fs::symlink(&folder.0, &path)?;
    assert_eq!(read(&listed).err(), Some(BrowseError::NotFolder));
    let entries = entries(&root, &[]).expect("listed folder");
    assert_eq!(entries[0].kind(), EntryKind::Link);
    assert!(entries[0].folder().is_none() && entries[0].file().is_none());
    Ok(())
}

#[test]
fn a_listed_file_opens_itself_and_never_a_sibling() -> io::Result<()> {
    let folder = Folder::new()?;
    let transport = folder.0.join("Transport");
    fs::create_dir(&transport)?;
    fs::write(transport.join("Blåbær 🌱.md"), TEXT)?;
    let root = open(&folder.0).expect("picked folder");
    let listed = entries(&root, &["Transport"]).expect("listed folder");
    // These exist by the time of the open, but this listing never reported them.
    fs::write(transport.join("unlisted.md"), "secret")?;
    fs::write(folder.0.join("Blåbær 🌱.md"), "other folder")?;

    assert_eq!(listed.len(), 1);
    let file = listed[0].file().expect("listed as a file");
    let path = [OsStr::new("Transport"), OsStr::new("Blåbær 🌱.md")];
    assert_eq!(file.components(), path);
    // The token stands on its own once its listing and root are gone.
    drop((listed, root));
    let pinned = file.open().expect("the listed file");
    assert_eq!(read_all(pinned.reader()), TEXT.as_bytes());

    // Once the file is gone, nothing beside it is opened instead.
    drop(pinned);
    fs::remove_file(transport.join("Blåbær 🌱.md"))?;
    assert_eq!(file.open().err(), Some(BrowseError::Missing));
    Ok(())
}

const TEXT: &str = "\u{feff}one\r\nBlåbær 🌱\n";

fn pin(root: &Path, folder: &[&str], name: &str) -> Result<PinnedFile, BrowseError> {
    file(&open(root)?, folder, name).open()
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
    let pin_listed = || pin(&folder.0, &["Transport"], "Blåbær 🌱.md");

    let pinned = pin_listed().expect("listed file");
    assert_eq!(pinned.label(), path);
    assert!(pinned.same_file(&pin_listed().expect("same file")));

    // This reader has not opened anything when the name changes hands.
    let waiting = pinned.reader();
    fs::rename(&path, folder.0.join("moved.md"))?;
    fs::write(&path, "substitute")?;
    assert_eq!(read_all(waiting), TEXT.as_bytes());
    assert_eq!(read_all(pinned.clone().reader()), TEXT.as_bytes());

    let substitute = pin_listed().expect("substitute");
    assert_eq!(substitute.label(), pinned.label());
    assert!(!pinned.same_file(&substitute));
    assert!(pinned.same_file(&pin(&folder.0, &[], "moved.md").expect("moved file")));
    Ok(())
}

/// Look the pin up in both orders, which must agree.
fn owner(pin: &PinnedFile, held: &[(OpenId, HeldFile)]) -> HeldOwner {
    let found = HeldOwner::find(pin, held.iter().copied());
    assert_eq!(found, HeldOwner::find(pin, held.iter().rev().copied()));
    found
}

fn probe(path: &Path) -> io::Result<DiskVersion> {
    CheckedFiles::Native.probe(path)
}

#[test]
fn a_held_owner_follows_its_file_and_not_a_name_or_equal_bytes() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("note.md");
    fs::write(&path, TEXT)?;
    let version = probe(&path)?;
    let pinned = pin(&folder.0, &[], "note.md").expect("listed file");
    fs::rename(&path, folder.0.join("moved.md"))?;
    fs::write(&path, TEXT)?;
    let moved = pin(&folder.0, &[], "moved.md").expect("moved file");
    let copy = pin(&folder.0, &[], "note.md").expect("identical copy");
    let copy_version = probe(&path)?;

    let [first, second] = [OpenId::new(), OpenId::new()];
    for original in [HeldFile::Version(&version), HeldFile::Pinned(&pinned)] {
        assert_eq!(owner(&moved, &[(first, original)]), HeldOwner::One(first));
        // The copy has the original name and bytes, but nothing holds it.
        assert_eq!(owner(&copy, &[(first, original)]), HeldOwner::Unmatched);
        for replacement in [HeldFile::Version(&copy_version), HeldFile::Pinned(&copy)] {
            let held = [(first, original), (second, replacement)];
            assert_eq!(owner(&moved, &held), HeldOwner::One(first));
            assert_eq!(owner(&copy, &held), HeldOwner::One(second));
        }
    }
    assert_eq!(owner(&moved, &[]), HeldOwner::Unmatched);
    Ok(())
}

#[test]
fn only_different_items_compete_for_a_held_file() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("note.md");
    fs::write(&path, TEXT)?;
    let versions = [probe(&path)?, probe(&path)?];
    let pinned = pin(&folder.0, &[], "note.md").expect("listed file");
    let again = pin(&folder.0, &[], "note.md").expect("same file");

    let [first, second] = [OpenId::new(), OpenId::new()];
    let files = [
        HeldFile::Version(&versions[0]),
        HeldFile::Version(&versions[1]),
        HeldFile::Pinned(&again),
    ];
    let same = files.map(|file| (first, file));
    assert_eq!(owner(&pinned, &same), HeldOwner::One(first));
    for one in files {
        for other in files {
            let held = [(first, one), (second, other)];
            assert_eq!(owner(&pinned, &held), HeldOwner::Competing);
        }
    }
    Ok(())
}

#[cfg(feature = "test-support")]
#[test]
fn evidence_that_cannot_be_compared_leaves_the_owner_unknown() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("note.md");
    fs::write(&path, TEXT)?;
    fs::write(folder.0.join("other.md"), TEXT)?;
    let version = probe(&path)?;
    let pinned = pin(&folder.0, &[], "note.md").expect("listed file");
    let other = pin(&folder.0, &[], "other.md").expect("other file");
    // Equal bytes do not stand in for a file that was never opened.
    let scripted = DiskVersion::fixture(TEXT, 1);

    let [first, second, third] = [OpenId::new(), OpenId::new(), OpenId::new()];
    let unknown = HeldFile::Version(&scripted);
    let matching = HeldFile::Version(&version);
    assert_eq!(owner(&pinned, &[(first, unknown)]), HeldOwner::Unknown);
    let different = [(first, unknown), (second, HeldFile::Pinned(&other))];
    assert_eq!(owner(&pinned, &different), HeldOwner::Unknown);
    // One match does not settle it, not even for the same item.
    for id in [first, second] {
        let held = [(first, unknown), (id, matching)];
        assert_eq!(owner(&pinned, &held), HeldOwner::Unknown);
    }
    // Two owners compete wherever the unknown one stands.
    let mut held = [(first, unknown), (second, matching), (third, matching)];
    for _ in 0..held.len() {
        assert_eq!(owner(&pinned, &held), HeldOwner::Competing);
        held.rotate_left(1);
    }
    Ok(())
}

#[test]
fn pinned_readers_are_independent_and_retry_the_same_file() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("large.bin");
    // Raw bytes keep every page to one window.
    let mut input: Vec<u8> = (0..20_000_u32).map(|index| (index % 251) as u8).collect();
    fs::write(&path, &input)?;
    let pinned = pin(&folder.0, &[], "large.bin").expect("listed file");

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
    let root = open(&picked).expect("picked folder");
    let file = file(&root, &[], "note.md");

    fs::rename(&picked, folder.0.join("moved"))?;
    assert_eq!(file.open().err(), Some(BrowseError::Missing));
    fs::create_dir(&picked)?;
    fs::write(picked.join("note.md"), "substitute")?;
    assert_eq!(file.open().err(), Some(BrowseError::Replaced));
    Ok(())
}

#[test]
fn a_folder_in_place_of_a_listed_file_is_refused() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("note.md");
    fs::write(&path, TEXT)?;
    let root = open(&folder.0).expect("picked folder");
    let file = file(&root, &[], "note.md");
    fs::remove_file(&path)?;
    fs::create_dir(&path)?;
    assert_eq!(file.open().err(), Some(BrowseError::Unsupported));

    let listed = entries(&root, &[]).expect("listed folder");
    assert_eq!(listed[0].kind(), EntryKind::Folder);
    assert!(listed[0].file().is_none());
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_a_listed_file_or_above_it_is_refused() -> io::Result<()> {
    use std::os::unix::fs::symlink;

    let folder = Folder::new()?;
    let transport = folder.0.join("Transport");
    let path = transport.join("note.md");
    fs::create_dir(&transport)?;
    fs::write(&path, TEXT)?;
    let root = open(&folder.0).expect("picked folder");
    let file = file(&root, &["Transport"], "note.md");

    fs::rename(&path, transport.join("moved.md"))?;
    symlink("moved.md", &path)?;
    assert_eq!(file.open().err(), Some(BrowseError::Unsupported));
    let listed = entries(&root, &["Transport"]).expect("listed folder");
    let link = listed.iter().find(|entry| entry.name() == "note.md");
    assert!(link.expect("listed link").file().is_none());

    fs::remove_file(&path)?;
    fs::rename(transport.join("moved.md"), &path)?;
    fs::rename(&transport, folder.0.join("moved"))?;
    symlink("moved", &transport)?;
    assert_eq!(file.open().err(), Some(BrowseError::NotFolder));
    Ok(())
}

#[cfg(feature = "test-support")]
#[test]
fn a_scripted_entry_cannot_forge_a_file() -> io::Result<()> {
    use pell_actions::browse::{FixtureEntry, FixtureFolder};

    let folder = Folder::new()?;
    fs::write(folder.0.join("note.md"), TEXT)?;
    let script = |reported: Vec<(&'static str, EntryKind)>| {
        let files = BrowseFiles::fixture(move |_| {
            let entries = reported.clone().into_iter().map(|(name, kind)| {
                Ok(FixtureEntry {
                    name: name.into(),
                    kind,
                })
            });
            Ok(FixtureFolder::new(entries))
        });
        let root = files.open(folder.0.clone()).expect("scripted root");
        entries(&root, &[]).expect("scripted folder")
    };

    // A server can report any name. None of these is a child.
    for name in ["", ".", "..", "/", "a/b", "note.md/", "../note.md", "/etc"] {
        assert!(script(vec![(name, EntryKind::File)])[0].file().is_none());
        let listed = script(vec![(name, EntryKind::Folder)])[0].folder();
        let refused = read(&listed.expect("scripted folder")).err();
        assert_eq!(refused, Some(BrowseError::Failed), "{name}");
    }
    for kind in [EntryKind::Folder, EntryKind::Link, EntryKind::Unavailable] {
        let entry = &script(vec![("note.md", kind)])[0];
        assert!(entry.file().is_none());
        assert_eq!(entry.folder().is_some(), kind == EntryKind::Folder);
    }
    // The name leads to a real file, but a scripted root never reads one.
    let file = script(vec![("note.md", EntryKind::File)])[0].file();
    let refused = file.expect("scripted file").open().err();
    assert_eq!(refused, Some(BrowseError::Unsupported));
    Ok(())
}

/// Whole paths of these names would take about 500 MB. The stack leaves about
/// 130 bytes for each level, so releasing one inside another would overflow it.
#[cfg(feature = "test-support")]
#[test]
fn retained_listings_of_long_names_share_every_prefix() {
    use pell_actions::browse::{FixtureEntry, FixtureFolder};
    const DEPTH: usize = 2000;

    let run = || {
        let long = "x".repeat(255);
        let files = BrowseFiles::fixture(move |_| {
            let entries = [
                ("note.md", EntryKind::File),
                (long.as_str(), EntryKind::Folder),
            ];
            let entries = entries.map(|(name, kind)| {
                Ok(FixtureEntry {
                    name: name.into(),
                    kind,
                })
            });
            Ok(FixtureFolder::new(entries.into_iter()))
        });
        let root = files.open("/Engadin".into()).expect("scripted root");
        let mut folder = root.folder();
        let mut retained = Vec::new();
        for _ in 0..DEPTH {
            // Two listings of one folder, as during a refresh.
            for _ in 0..2 {
                let entries = read(&folder).expect("scripted folder");
                let child = entries[1].folder().expect("listed folder");
                assert!(child.shares(&folder), "names were copied");
                retained.push(entries);
            }
            let newest = retained.last().expect("listing");
            folder = newest[1].folder().expect("listed folder");
        }
        assert_eq!(folder.components().len(), DEPTH);
        let file = retained.last().expect("listing")[0].file();
        let file = file.expect("listed file");
        assert_eq!(file.components().len(), DEPTH);

        // The deepest file alone keeps the chain until it is released.
        drop((retained, folder, root));
        assert_eq!(file.components().len(), DEPTH);
        drop(file);
    };
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(run)
        .expect("start a thread")
        .join()
        .expect("deep listings");
}

#[test]
#[cfg(feature = "test-support")]
fn one_match_cannot_hide_a_failed_comparison() -> io::Result<()> {
    use pell_actions::files::{OpenTarget, ResolveError};
    let temp = Folder::new()?;
    let path = temp.0.join("note");
    fs::write(&path, "text")?;
    let root = open(&temp.0).expect("root");
    let pin = file(&root, &[], "note").open().expect("pin");
    let version = DiskVersion::bind(&pin)?;
    let owner = OpenId::new();
    let mut tabs = [
        (owner, OpenTarget::new(path.clone(), Some(version.clone()))),
        (
            OpenId::new(),
            OpenTarget::new(
                temp.0.join("other"),
                Some(DiskVersion::fixture("unknown", 1)),
            ),
        ),
    ];
    let loaded = OpenTarget::new(path, Some(version));
    for _ in 0..2 {
        assert_eq!(
            OpenTarget::listed_owner(&pin, &tabs),
            Err(ResolveError::Unverified)
        );
        assert_eq!(
            loaded.loaded_owner(&tabs, Some(owner)),
            Err(ResolveError::Unverified)
        );
        tabs.reverse();
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn moving_the_same_leaf_under_a_substitute_parent_prevents_binding() -> io::Result<()> {
    let temp = Folder::new()?;
    let parent = temp.0.join("notes");
    fs::create_dir(&parent)?;
    fs::write(parent.join("note"), "original")?;
    let root = open(&temp.0).expect("root");
    let pin = file(&root, &["notes"], "note").open().expect("pin");
    fs::rename(&parent, temp.0.join("old"))?;
    fs::create_dir(&parent)?;
    fs::rename(temp.0.join("old/note"), parent.join("note"))?;
    assert!(DiskVersion::bind(&pin).is_err());
    assert_eq!(
        pin.reader().page(0).expect("pinned read").copy_body(&[]),
        Some("original")
    );
    Ok(())
}
