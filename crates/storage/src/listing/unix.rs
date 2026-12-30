//! Folder access relative to open descriptors, so a replaced path component
//! cannot redirect a listing.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::iter;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
use rustix::io::Errno;

use super::{Entry, Kind};

pub(super) type Folder = File;

/// The device and inode.
pub(super) type Identity = (u64, u64);

const FOLDER: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

/// Open the authorized location itself, following links.
pub(super) fn open_root(path: &Path) -> io::Result<File> {
    Ok(open(path, FOLDER, Mode::empty())?.into())
}

pub(super) fn identity(folder: &File) -> io::Result<Identity> {
    let metadata = folder.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

/// Open one direct child, refusing a link. `name` must be a single component.
/// A trailing separator would make the system follow a link despite `NOFOLLOW`.
pub(super) fn open_child(folder: &File, name: &OsStr) -> io::Result<File> {
    match openat(folder, name, FOLDER | OFlags::NOFOLLOW, Mode::empty()) {
        Ok(child) => Ok(child.into()),
        // Systems disagree on how they report a refused link.
        Err(Errno::LOOP) => Err(Errno::NOTDIR.into()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn child_kind(folder: &Folder, name: &OsStr) -> io::Result<Kind> {
    let stat = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(kind(FileType::from_raw_mode(stat.st_mode)))
}

/// Open one direct child that is a regular file, and read which file it is.
pub(super) fn open_file(folder: &Folder, name: &OsStr) -> io::Result<(File, Identity)> {
    // Opening a device can already have an effect, so look before opening.
    let stat = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let file = open_after_preflight(folder, name)?;
    let identity = identity(&file)?;
    Ok((file, identity))
}

/// Another object can take the name before this opens it. Refuse a link, and do
/// not wait for a pipe's writer or acquire a controlling terminal.
fn open_after_preflight(folder: &File, name: &OsStr) -> io::Result<File> {
    const LEAF: OFlags = OFlags::RDONLY
        .union(OFlags::CLOEXEC)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::NONBLOCK)
        .union(OFlags::NOCTTY);
    let file: File = match openat(folder, name, LEAF, Mode::empty()) {
        Ok(file) => file.into(),
        Err(Errno::LOOP) => return Err(io::ErrorKind::Unsupported.into()),
        Err(error) => return Err(error.into()),
    };
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(file)
}

/// Read from the open folder. `path` only labels the entries.
pub(super) fn read(
    folder: File,
    path: PathBuf,
) -> io::Result<impl Iterator<Item = io::Result<Entry>> + Send> {
    let mut dir = Dir::new(folder)?;
    Ok(iter::from_fn(move || {
        loop {
            let entry = match dir.read()? {
                Ok(entry) => entry,
                Err(error) => return Some(Err(error.into())),
            };
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            // Some filesystems leave the kind out of the directory entry.
            let file_type = match entry.file_type() {
                FileType::Unknown => dir
                    .fd()
                    .and_then(|fd| statat(fd, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW))
                    .map_or(FileType::Unknown, |stat| {
                        FileType::from_raw_mode(stat.st_mode)
                    }),
                kind => kind,
            };
            return Some(Ok(Entry {
                name: name.to_owned(),
                path: path.join(name),
                kind: kind(file_type),
            }));
        }
    }))
}

fn kind(file_type: FileType) -> Kind {
    match file_type {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Directory,
        FileType::Symlink => Kind::Link,
        _ => Kind::Unavailable,
    }
}

#[cfg(test)]
#[test]
fn reveal_checks_a_link_itself_and_rejects_replaced_descendants() -> io::Result<()> {
    use std::{fs, os::unix::fs::symlink};

    let dir = tempfile::tempdir()?;
    let root = super::Root::open(dir.path())?;
    let folder = dir.path().join("notes");
    fs::create_dir(&folder)?;
    fs::write(folder.join("Harbor.md"), "")?;
    symlink("missing", folder.join("alias"))?;
    let file = Path::new("notes/Harbor.md");
    let alias = Path::new("notes/alias");
    root.check_reveal(file, Kind::File)?;
    root.check_reveal(alias, Kind::Link)?;
    assert_eq!(
        root.check_reveal(alias, Kind::File)
            .expect_err("a link has the wrong kind")
            .kind(),
        io::ErrorKind::Unsupported
    );
    assert_eq!(
        root.check_reveal(Path::new("notes/missing"), Kind::File)
            .expect_err("missing leaf")
            .kind(),
        io::ErrorKind::NotFound
    );

    fs::rename(&folder, dir.path().join("moved"))?;
    symlink("moved", folder)?;
    assert_eq!(
        root.check_reveal(file, Kind::File)
            .expect_err("parent became a link")
            .kind(),
        io::ErrorKind::NotADirectory
    );
    assert_eq!(
        root.check_reveal(Path::new("notes"), Kind::Directory)
            .expect_err("folder became a link")
            .kind(),
        io::ErrorKind::NotADirectory
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn an_object_that_takes_the_name_after_preflight_is_refused() -> io::Result<()> {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = tempfile::tempdir()?;
    let fifo = dir.path().join("fifo");
    assert!(Command::new("mkfifo").arg(&fifo).status()?.success());
    std::fs::write(dir.path().join("note"), "outside")?;
    std::os::unix::fs::symlink("note", dir.path().join("link"))?;

    for name in ["fifo", "link"] {
        let folder = open_root(dir.path())?;
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(open_after_preflight(&folder, OsStr::new(name)));
        });
        let result = receive.recv_timeout(Duration::from_secs(5));
        if result.is_err() {
            // Release a regressed blocking open without ever blocking the test.
            let _ = open(&fifo, OFlags::WRONLY | OFlags::NONBLOCK, Mode::empty());
        }
        let error = result.expect("no wait for a writer").expect_err(name);
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
    Ok(())
}
