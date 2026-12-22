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
            let kind = match entry.file_type() {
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
                kind: match kind {
                    FileType::RegularFile => Kind::File,
                    FileType::Directory => Kind::Directory,
                    FileType::Symlink => Kind::Link,
                    _ => Kind::Unavailable,
                },
            }));
        }
    }))
}
