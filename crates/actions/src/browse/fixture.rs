//! Scripted folders for deterministic browsing tests. Their entries belong to a
//! scripted root, which never opens a file.
use super::{BrowseError, BrowseFiles, EntryKind, Folder, FolderBatch, FolderReader, Source};
use pell_storage::listing::BATCH_LIMIT;
use std::{ffi::OsString, sync::Arc};

type List = dyn Fn(&[OsString]) -> Result<FixtureFolder, BrowseError> + Send + Sync;

#[derive(Clone)]
pub struct Folders(Arc<List>);

impl Folders {
    pub(super) fn list(&self, names: &[OsString]) -> Result<FixtureFolder, BrowseError> {
        (self.0)(names)
    }
}

impl BrowseFiles {
    /// Answer every listing from a script. Any picked location opens.
    pub fn fixture(
        list: impl Fn(&[OsString]) -> Result<FixtureFolder, BrowseError> + Send + Sync + 'static,
    ) -> Self {
        Self::Fixture(Folders(Arc::new(list)))
    }
}

/// What a script reports. Only a scripted root can turn it into a listed entry.
#[derive(Clone)]
pub struct FixtureEntry {
    pub name: OsString,
    pub kind: EntryKind,
}

pub struct FixtureFolder(Box<dyn Iterator<Item = Result<FixtureEntry, BrowseError>> + Send>);

impl FixtureFolder {
    pub fn new(
        entries: impl Iterator<Item = Result<FixtureEntry, BrowseError>> + Send + 'static,
    ) -> Self {
        Self(Box::new(entries))
    }

    /// Follow the batch rules of the native listing.
    pub(super) fn next_batch(
        mut self,
        folder: Arc<Folder>,
        cancelled: impl Fn() -> bool,
    ) -> FolderBatch {
        let mut entries = Vec::new();
        while entries.len() < BATCH_LIMIT {
            if cancelled() {
                return FolderBatch::Cancelled;
            }
            match self.0.next() {
                Some(Ok(entry)) => entries.push(Folder::entry(&folder, entry.name, entry.kind)),
                Some(Err(error)) => return FolderBatch::Failed { entries, error },
                None => return FolderBatch::Complete(entries),
            }
        }
        FolderBatch::Partial {
            entries,
            rest: FolderReader {
                folder,
                source: Source::Fixture(self),
            },
        }
    }
}
