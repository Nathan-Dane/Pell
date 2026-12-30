//! Read-only listing of one physical folder level in bounded batches.

use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

pub mod duplicate;
mod file;
mod organize;
pub use file::ListedFile;
pub use organize::{CreateResult, DirectoryPin, RootPin, SourcePin};

#[cfg(unix)]
use unix as native;
#[cfg(windows)]
use windows as native;

/// The most entries one batch can hold.
pub const BATCH_LIMIT: usize = 256;

/// What the folder reported about an entry, without following links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    /// A symbolic link, or any Windows reparse point such as a junction or
    /// cloud placeholder. The target is neither read nor checked.
    Link,
    /// A pipe, socket or device, or an entry whose kind could not be read.
    Unavailable,
}

/// One direct child. The kind can be out of date as soon as it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The native name, which might not be valid Unicode.
    pub name: OsString,
    /// The listed path joined with the name, for display only. It may lead
    /// elsewhere by now, so it identifies nothing for a later action.
    pub path: PathBuf,
    pub kind: Kind,
}

/// The result of one step. Only `Partial` can continue. Every other outcome
/// has already closed the folder.
pub enum Batch {
    /// A full batch. More entries may follow.
    Partial { entries: Vec<Entry>, rest: Listing },
    /// The folder is exhausted. These last entries can be empty.
    Complete(Vec<Entry>),
    /// Reading stopped early. Coverage is unknown beyond these entries.
    Failed {
        entries: Vec<Entry>,
        error: io::Error,
    },
    /// The caller stopped the listing. The unfinished batch is discarded.
    Cancelled,
}

/// The authority to list one folder the user chose, and the real folders and
/// files below it. It remembers the location and which folder was there, and
/// holds nothing open while idle. A filesystem can give a deleted folder's
/// identity to a new one.
#[derive(Clone)]
pub struct Root {
    path: PathBuf,
    identity: native::Identity,
}

impl Root {
    /// Authorize the folder at a location the user explicitly chose. A link at
    /// `path` is followed. Never pass a listed [`Entry::path`]. A volume that
    /// cannot identify its folders is [`io::ErrorKind::Unsupported`]. Run this and
    /// the other methods off the input thread, since each can block on a slow or
    /// disconnected drive.
    pub fn open(path: &Path) -> io::Result<Self> {
        let folder = native::open_root(path)?;
        Ok(Self {
            path: path.to_owned(),
            identity: native::identity(&folder)?,
        })
    }

    /// Start listing a descendant, or the root itself for an empty path.
    ///
    /// The location is opened again and must still lead to the authorized
    /// folder. `relative` holds the original child names. Each one is opened
    /// from its open parent and must be a real folder at that moment, so a link
    /// is [`io::ErrorKind::NotADirectory`] instead of a redirect. Another real
    /// folder with the same name is a new observation.
    pub fn list(&self, relative: &Path) -> io::Result<Listing> {
        let folder = self.descend(relative)?;
        Ok(Listing {
            entries: Box::new(native::read(folder, self.path.join(relative))?),
        })
    }

    /// Open a regular file the user activated, by the original child names that
    /// lead to it.
    ///
    /// The folders are checked as in [`Self::list`], and the file is opened from
    /// its open parent. A link, reparse point, folder or special file is
    /// [`io::ErrorKind::Unsupported`]. Names alone cannot show that a real file
    /// or folder was exchanged for another before this call.
    pub fn open_file(&self, relative: &Path) -> io::Result<ListedFile> {
        let name = relative.file_name().ok_or_else(not_child_names)?;
        let above = relative.parent().unwrap_or(Path::new(""));
        let parent = self.descend(above)?;
        let (file, identity) = native::open_file(&parent, name)?;
        ListedFile::new(self.clone(), relative, parent, file, identity)
    }

    /// Check a listed spelling before revealing it in the file manager.
    /// Descendants are checked relative to their open parent without following
    /// links. The caller must run this off the input thread.
    pub fn check_reveal(&self, relative: &Path, expected: Kind) -> io::Result<()> {
        if expected == Kind::Directory {
            return self.descend(relative).map(drop);
        }
        let name = relative.file_name().ok_or_else(not_child_names)?;
        let above = relative.parent().unwrap_or(Path::new(""));
        let parent = self.descend(above)?;
        match expected {
            #[cfg(unix)]
            Kind::File | Kind::Link if native::child_kind(&parent, name)? == expected => Ok(()),
            #[cfg(windows)]
            Kind::File => native::open_file(&parent, name).map(drop),
            _ => Err(io::ErrorKind::Unsupported.into()),
        }
    }

    /// Open a descendant folder, one checked child at a time.
    fn descend(&self, relative: &Path) -> io::Result<native::Folder> {
        let mut folder = native::open_root(&self.path)?;
        // Check the handle that is used below, not the path.
        if native::identity(&folder)? != self.identity {
            return Err(io::Error::other(
                "the chosen location now leads to another folder",
            ));
        }
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(not_child_names());
            };
            folder = native::open_child(&folder, name)?;
        }
        Ok(folder)
    }
}

fn not_child_names() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "expected only child names below the root",
    )
}

/// An open folder that has not been read to its end. Dropping it closes the
/// folder. Entries arrive in native order and are not a frozen snapshot, so
/// concurrent changes may or may not appear.
pub struct Listing {
    entries: Box<dyn Iterator<Item = io::Result<Entry>> + Send>,
}

impl Listing {
    /// Read up to [`BATCH_LIMIT`] entries, checking `cancelled` before each one.
    /// Cancellation cannot interrupt a system call, so discard replies that
    /// arrive after the caller has moved on.
    pub fn next_batch(mut self, cancelled: impl Fn() -> bool) -> Batch {
        let mut entries = Vec::new();
        while entries.len() < BATCH_LIMIT {
            if cancelled() {
                return Batch::Cancelled;
            }
            match self.entries.next() {
                Some(Ok(entry)) => entries.push(entry),
                // Native iterators can report a plain end after an error, which
                // would make a partial listing look complete.
                Some(Err(error)) => return Batch::Failed { entries, error },
                None => return Batch::Complete(entries),
            }
        }
        Batch::Partial {
            entries,
            rest: self,
        }
    }
}

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(test)]
mod tests;
