//! A listed file that a worker has opened from its checked root.
use crate::files::PageReader;
use pell_storage::listing;
use std::path::Path;

/// The file one activation opened. It permits reading that file and nothing
/// else. Clones and readers share the open handle, so a file that later takes
/// the same name is never read in its place.
///
/// Dropping the last holder closes the file, which can block. On Windows the
/// folders above the file cannot be renamed until then.
#[derive(Clone)]
pub struct PinnedFile(listing::ListedFile);

impl PinnedFile {
    pub(super) fn new(file: listing::ListedFile) -> Self {
        Self(file)
    }

    /// Where the file was opened, for display only. It may lead elsewhere by
    /// now, so never open it in place of [`Self::reader`].
    pub fn label(&self) -> &Path {
        self.0.path()
    }

    /// Whether both activations opened the same file, by any name. This only
    /// routes to an open item. It never grants a write.
    pub fn same_file(&self, other: &Self) -> bool {
        self.0.same_file(&other.0)
    }

    /// For comparison with a held version inside Actions.
    pub(crate) fn listed(&self) -> &listing::ListedFile {
        &self.0
    }

    /// Start an independent inspection of this file. It opens nothing until its
    /// first page. Take another reader to retry after `ReadError::Changed`.
    pub fn reader(&self) -> PageReader {
        PageReader::pinned(self.0.clone())
    }
}
