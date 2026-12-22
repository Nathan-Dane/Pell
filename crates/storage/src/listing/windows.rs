//! Folder access through the metadata bridge, relative to open handles.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

pub(super) use pell_file_metadata::{FileIdentity as Identity, Folder};

use super::{Entry, Kind};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Open the authorized location itself, following links.
pub(super) fn open_root(path: &Path) -> io::Result<Folder> {
    Folder::open(path)
}

/// Open one direct child, refusing a link.
pub(super) fn open_child(folder: &Folder, name: &OsStr) -> io::Result<Folder> {
    folder.open_child(name)
}

/// Open one direct child that is a regular file, and read which file it is.
pub(super) fn open_file(folder: &Folder, name: &OsStr) -> io::Result<(File, Identity)> {
    let file = folder.open_file(name)?;
    let identity = pell_file_metadata::identity(&file)?;
    Ok((file, identity))
}

pub(super) fn identity(folder: &Folder) -> io::Result<Identity> {
    folder.identity()
}

/// Read from the open folder. `path` only labels the entries.
pub(super) fn read(
    folder: Folder,
    path: PathBuf,
) -> io::Result<impl Iterator<Item = io::Result<Entry>> + Send> {
    Ok(folder.entries().map(move |entry| {
        let entry = entry?;
        Ok(Entry {
            path: path.join(&entry.name),
            name: entry.name,
            // Any reparse point counts as a link, whatever its tag.
            kind: if entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                Kind::Link
            } else if entry.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                Kind::Directory
            } else {
                Kind::File
            },
        })
    }))
}
