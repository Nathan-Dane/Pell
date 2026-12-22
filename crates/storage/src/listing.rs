//! Read-only listing of one physical folder level in bounded batches.

use std::ffi::OsString;
use std::fs::{self, DirEntry};
use std::io;
use std::path::{Path, PathBuf};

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
    /// The listed path joined with the name, without canonicalization.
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

/// An open folder that has not been read to its end. Dropping it closes the
/// folder. Entries arrive in native order and are not a frozen snapshot, so
/// concurrent changes may or may not appear.
pub struct Listing {
    entries: Box<dyn Iterator<Item = io::Result<Entry>> + Send>,
}

impl Listing {
    /// Open a folder the caller is already authorized to read. A link at `path`
    /// itself is followed. Run this and [`Self::next_batch`] off the input
    /// thread, since either can block on a slow or disconnected drive.
    pub fn open(path: &Path) -> io::Result<Self> {
        let entries = fs::read_dir(path)?.map(|entry| entry.map(|entry| read_entry(&entry)));
        Ok(Self {
            entries: Box::new(entries),
        })
    }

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

// Own the values. On Unix a retained DirEntry would keep the folder open.
fn read_entry(entry: &DirEntry) -> Entry {
    Entry {
        name: entry.file_name(),
        path: entry.path(),
        kind: kind(entry),
    }
}

fn kind(entry: &DirEntry) -> Kind {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        // The directory read already returned these attributes. FileType alone
        // reports some reparse points as ordinary files or folders.
        if entry
            .metadata()
            .is_ok_and(|data| data.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        {
            return Kind::Link;
        }
    }
    match entry.file_type() {
        Ok(kind) if kind.is_symlink() => Kind::Link,
        Ok(kind) if kind.is_dir() => Kind::Directory,
        Ok(kind) if kind.is_file() => Kind::File,
        _ => Kind::Unavailable,
    }
}

#[cfg(test)]
mod tests;
