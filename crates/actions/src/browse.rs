//! Read-only browsing below a folder the user picked. Storage types and the
//! authority to list stay inside this boundary. Every call that opens or reads
//! a folder or file can block, so run it on a worker.
use pell_storage::listing::{Batch, Entry, Kind, Listing, Root};
use std::{
    ffi::{OsStr, OsString},
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

#[cfg(feature = "test-support")]
mod fixture;
mod pinned;
pub use pinned::PinnedFile;

/// What a folder reported about an entry. A link is never followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    /// A symbolic link or a Windows reparse point. Its target is unknown.
    Link,
    /// A special file, or an entry whose kind could not be read.
    Unavailable,
}

/// One direct child under its original native name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedEntry {
    pub name: OsString,
    pub kind: EntryKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowseError {
    Missing,
    Denied,
    /// The system reported a lost connection. An unmounted drive usually
    /// reports `Missing` instead.
    Offline,
    /// The picked location now leads to a different folder.
    Replaced,
    /// A file or a link stands where a folder was expected.
    NotFolder,
    /// The volume cannot identify its folders, or something other than a
    /// regular file, such as a link, stands where a file was expected.
    Unsupported,
    Failed,
}

impl BrowseError {
    fn classify(error: &io::Error) -> Self {
        match error.kind() {
            ErrorKind::NotFound => Self::Missing,
            ErrorKind::PermissionDenied => Self::Denied,
            ErrorKind::NotADirectory => Self::NotFolder,
            ErrorKind::Unsupported => Self::Unsupported,
            ErrorKind::NotConnected
            | ErrorKind::ConnectionAborted
            | ErrorKind::ConnectionReset
            | ErrorKind::HostUnreachable
            | ErrorKind::NetworkDown
            | ErrorKind::NetworkUnreachable
            | ErrorKind::StaleNetworkFileHandle
            | ErrorKind::TimedOut => Self::Offline,
            _ => Self::Failed,
        }
    }

    /// Classify a failure at or below an authorized root.
    fn below_root(error: &io::Error) -> Self {
        match error.kind() {
            // Storage reports only a changed root identity this way.
            ErrorKind::Other => Self::Replaced,
            _ => Self::classify(error),
        }
    }
}

/// Production has a single backend. Only test builds can script a folder.
#[derive(Clone)]
pub enum BrowseFiles {
    Native,
    #[cfg(feature = "test-support")]
    Fixture(fixture::Folders),
}

impl BrowseFiles {
    /// Authorize the location returned by a folder picker. Never pass a path
    /// built from a listing, a label or a recent file.
    pub fn open(&self, picked: PathBuf) -> Result<BrowseRoot, BrowseError> {
        let source = match self {
            Self::Native => {
                RootSource::Native(Root::open(&picked).map_err(|e| BrowseError::classify(&e))?)
            }
            #[cfg(feature = "test-support")]
            Self::Fixture(folders) => RootSource::Fixture(folders.clone()),
        };
        Ok(BrowseRoot(Arc::new(Picked {
            path: picked,
            source,
        })))
    }
}

/// The picked folder. Clones share one authority to list it and the real
/// folders below it. File contents need a [`ListedFile`] and its checked open.
#[derive(Clone)]
pub struct BrowseRoot(Arc<Picked>);

struct Picked {
    path: PathBuf,
    source: RootSource,
}

enum RootSource {
    Native(Root),
    #[cfg(feature = "test-support")]
    Fixture(fixture::Folders),
}

impl BrowseRoot {
    /// The picked location, for display only.
    pub fn path(&self) -> &Path {
        &self.0.path
    }

    /// Open one folder below the root by its original child names. No names
    /// means the root itself. Storage checks the root and every step again.
    pub fn list(&self, names: &[OsString]) -> Result<FolderReader, BrowseError> {
        let relative = relative(names).ok_or(BrowseError::Failed)?;
        match &self.0.source {
            RootSource::Native(root) => root
                .list(&relative)
                .map(|listing| FolderReader(Source::Native(listing)))
                .map_err(|error| BrowseError::below_root(&error)),
            #[cfg(feature = "test-support")]
            RootSource::Fixture(folders) => folders.list(names),
        }
    }

    /// Name a listed file for a later checked Open. This reads nothing and
    /// refuses a name that could lead anywhere but to a child.
    pub fn file(&self, names: Vec<OsString>) -> Option<ListedFile> {
        (!names.is_empty() && relative(&names).is_some()).then(|| ListedFile {
            root: self.clone(),
            names,
        })
    }
}

/// Where a file was listed. It is not evidence that the file is still there and
/// holds nothing open. Reading starts from the root again with [`Self::open`],
/// and nothing here grants a write.
#[derive(Clone)]
pub struct ListedFile {
    root: BrowseRoot,
    names: Vec<OsString>,
}

impl ListedFile {
    pub fn root(&self) -> &BrowseRoot {
        &self.root
    }

    /// Original names from the root down to the file, one per level.
    pub fn components(&self) -> &[OsString] {
        &self.names
    }

    /// Open the regular file that has these names now, for reading only. Storage
    /// checks the root and every step again, and refuses a link. There is no
    /// fallback to a path, so a scripted root has no file to open.
    pub fn open(&self) -> Result<PinnedFile, BrowseError> {
        let relative = relative(&self.names).ok_or(BrowseError::Failed)?;
        match &self.root.0.source {
            RootSource::Native(root) => root
                .open_file(&relative)
                .map(PinnedFile::new)
                .map_err(|error| BrowseError::below_root(&error)),
            #[cfg(feature = "test-support")]
            RootSource::Fixture(_) => Err(BrowseError::Unsupported),
        }
    }
}

/// An open folder with entries left to read. Dropping it closes the folder,
/// which can also block.
pub struct FolderReader(Source);

enum Source {
    Native(Listing),
    #[cfg(feature = "test-support")]
    Fixture(fixture::Entries),
}

/// The result of one bounded step. Only `Partial` can continue.
pub enum FolderBatch {
    Partial {
        entries: Vec<ListedEntry>,
        rest: FolderReader,
    },
    Complete(Vec<ListedEntry>),
    /// Reading stopped early. The folder may hold more than these entries.
    Failed {
        entries: Vec<ListedEntry>,
        error: BrowseError,
    },
    Cancelled,
}

impl FolderReader {
    pub fn next_batch(self, cancelled: impl Fn() -> bool) -> FolderBatch {
        match self.0 {
            Source::Native(listing) => match listing.next_batch(cancelled) {
                Batch::Partial { entries, rest } => FolderBatch::Partial {
                    entries: convert(entries),
                    rest: Self(Source::Native(rest)),
                },
                Batch::Complete(entries) => FolderBatch::Complete(convert(entries)),
                Batch::Failed { entries, error } => FolderBatch::Failed {
                    entries: convert(entries),
                    error: BrowseError::classify(&error),
                },
                Batch::Cancelled => FolderBatch::Cancelled,
            },
            #[cfg(feature = "test-support")]
            Source::Fixture(entries) => entries.next_batch(cancelled),
        }
    }
}

fn convert(entries: Vec<Entry>) -> Vec<ListedEntry> {
    entries
        .into_iter()
        .map(|entry| ListedEntry {
            name: entry.name,
            kind: match entry.kind {
                Kind::File => EntryKind::File,
                Kind::Directory => EntryKind::Folder,
                Kind::Link => EntryKind::Link,
                Kind::Unavailable => EntryKind::Unavailable,
            },
        })
        .collect()
}

/// Join child names. A server can report a name that contains a separator or
/// `..`, and joining it would silently name a different entry.
fn relative(names: &[OsString]) -> Option<PathBuf> {
    names
        .iter()
        .all(|name| is_child_name(name))
        .then(|| names.iter().collect())
}

fn is_child_name(name: &OsStr) -> bool {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(part)), None) if part == name
    )
}
