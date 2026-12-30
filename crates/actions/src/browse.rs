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
#[cfg(feature = "test-support")]
pub use fixture::{FixtureEntry, FixtureFolder};
mod folder;
use folder::Folder;
pub use folder::{FolderPage, FolderRow, FolderToken, FolderWalk, FolderWalkError, ListedFolder};
pub mod organize;
mod pinned;
pub mod prepare;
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

/// One direct child under its original native name. Only a listing creates it,
/// and nothing can change what the folder reported.
///
/// ```compile_fail,E0616
/// use pell_actions::browse::{EntryKind, ListedEntry};
/// fn forge(entry: &mut ListedEntry) {
///     entry.kind = EntryKind::File;
/// }
/// ```
pub struct ListedEntry {
    /// The folder that listed it, shared by all entries of that listing.
    folder: Arc<Folder>,
    name: OsString,
    kind: EntryKind,
}

impl ListedEntry {
    pub fn name(&self) -> &OsStr {
        &self.name
    }

    pub fn kind(&self) -> EntryKind {
        self.kind
    }

    /// Name this entry for a later checked Open. This reads nothing. It refuses
    /// anything but a file, and a name that could lead anywhere but to a child.
    pub fn file(&self) -> Option<ListedFile> {
        (self.kind == EntryKind::File && is_child_name(&self.name)).then(|| ListedFile {
            folder: self.folder.clone(),
            name: self.name.clone(),
        })
    }

    /// Name this entry for a later listing. This reads nothing and refuses
    /// anything but a folder.
    pub fn folder(&self) -> Option<ListedFolder> {
        (self.kind == EntryKind::Folder)
            .then(|| ListedFolder::child(&self.folder, self.name.clone()))
    }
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
/// folders below it. It cannot name any of them. Only a [`ListedEntry`] can.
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

    /// The picked folder itself. Every folder below it comes from a listing.
    pub fn folder(&self) -> ListedFolder {
        ListedFolder::picked(self.clone())
    }

    /// Describe a listed path using its original components. This does no I/O.
    pub fn listed_path(&self, names: &[&OsStr], kind: EntryKind) -> Option<ListedPath> {
        Some(ListedPath {
            root: self.clone(),
            relative: relative(names)?,
            kind,
        })
    }
}

/// A native spelling below the picked folder, with enough authority to check
/// its listed kind just before handing the spelling to the system file manager.
pub struct ListedPath {
    root: BrowseRoot,
    relative: PathBuf,
    kind: EntryKind,
}

impl ListedPath {
    pub fn kind(&self) -> EntryKind {
        self.kind
    }

    pub fn relative(&self) -> &Path {
        &self.relative
    }

    pub fn absolute(&self) -> PathBuf {
        let root = self.root.path();
        if self.relative.as_os_str().is_empty() {
            // A selected volume keeps its root separator.
            root.components().collect()
        } else {
            root.join(&self.relative)
        }
    }

    /// Run off the input thread. A successful check does not pin the path for
    /// the system file manager, which resolves the spelling independently.
    pub fn check_reveal(&self) -> Result<(), BrowseError> {
        let kind = match self.kind {
            EntryKind::File => Kind::File,
            EntryKind::Folder => Kind::Directory,
            EntryKind::Link => Kind::Link,
            EntryKind::Unavailable => return Err(BrowseError::Unsupported),
        };
        match &self.root.0.source {
            RootSource::Native(root) => root
                .check_reveal(&self.relative, kind)
                .map_err(|error| BrowseError::below_root(&error)),
            #[cfg(feature = "test-support")]
            RootSource::Fixture(_) => Err(BrowseError::Unsupported),
        }
    }
}

/// Where a file was listed. It is not evidence that the file is still there and
/// holds nothing open. Reading starts from the root again with [`Self::open`],
/// and nothing here grants a write.
///
/// Only [`ListedEntry::file`] issues it. It gives no access to its root and
/// cannot be turned towards a sibling.
///
/// ```compile_fail,E0616
/// use pell_actions::browse::ListedFile;
/// fn substitute(file: &mut ListedFile) {
///     file.name = "sibling.md".into();
/// }
/// ```
#[derive(Clone)]
pub struct ListedFile {
    folder: Arc<Folder>,
    name: OsString,
}

impl ListedFile {
    /// Display only, including when activation fails before a pin exists.
    pub fn label(&self) -> PathBuf {
        self.folder
            .root
            .path()
            .join(self.components().into_iter().collect::<PathBuf>())
    }

    /// Original names from the root down to the file, one per level. They
    /// describe the file and cannot be used to open one. The cost grows with the
    /// depth.
    pub fn components(&self) -> Vec<&OsStr> {
        let mut names = self.folder.names();
        names.push(&self.name);
        names
    }

    /// Open the regular file that has these names now, for reading only. Storage
    /// checks the root and every step again, and refuses a link. There is no
    /// fallback to a path, so a scripted root has no file to open.
    pub fn open(&self) -> Result<PinnedFile, BrowseError> {
        let relative = relative(&self.components()).ok_or(BrowseError::Failed)?;
        match &self.folder.root.0.source {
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
pub struct FolderReader {
    folder: Arc<Folder>,
    source: Source,
}

enum Source {
    Native(Listing),
    #[cfg(feature = "test-support")]
    Fixture(FixtureFolder),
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
        let Self { folder, source } = self;
        match source {
            Source::Native(listing) => match listing.next_batch(cancelled) {
                Batch::Partial { entries, rest } => FolderBatch::Partial {
                    entries: convert(&folder, entries),
                    rest: Self {
                        folder,
                        source: Source::Native(rest),
                    },
                },
                Batch::Complete(entries) => FolderBatch::Complete(convert(&folder, entries)),
                Batch::Failed { entries, error } => FolderBatch::Failed {
                    entries: convert(&folder, entries),
                    error: BrowseError::classify(&error),
                },
                Batch::Cancelled => FolderBatch::Cancelled,
            },
            #[cfg(feature = "test-support")]
            Source::Fixture(entries) => entries.next_batch(folder, cancelled),
        }
    }
}

fn convert(folder: &Arc<Folder>, entries: Vec<Entry>) -> Vec<ListedEntry> {
    entries
        .into_iter()
        .map(|entry| {
            let kind = match entry.kind {
                Kind::File => EntryKind::File,
                Kind::Directory => EntryKind::Folder,
                Kind::Link => EntryKind::Link,
                Kind::Unavailable => EntryKind::Unavailable,
            };
            Folder::entry(folder, entry.name, kind)
        })
        .collect()
}

/// Join child names. A server can report a name that contains a separator or
/// `..`, and joining it would silently name a different entry.
fn relative(names: &[&OsStr]) -> Option<PathBuf> {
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
