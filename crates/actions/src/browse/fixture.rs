//! Scripted folders for deterministic browsing tests.
use super::{BrowseError, BrowseFiles, FolderBatch, FolderReader, ListedEntry, Source};
use pell_storage::listing::BATCH_LIMIT;
use std::{ffi::OsString, sync::Arc};

type List = dyn Fn(&[OsString]) -> Result<FolderReader, BrowseError> + Send + Sync;

#[derive(Clone)]
pub struct Folders(Arc<List>);

impl Folders {
    pub(super) fn list(&self, names: &[OsString]) -> Result<FolderReader, BrowseError> {
        (self.0)(names)
    }
}

impl BrowseFiles {
    /// Answer every listing from a script. Any picked location opens.
    pub fn fixture(
        list: impl Fn(&[OsString]) -> Result<FolderReader, BrowseError> + Send + Sync + 'static,
    ) -> Self {
        Self::Fixture(Folders(Arc::new(list)))
    }
}

pub struct Entries(Box<dyn Iterator<Item = Result<ListedEntry, BrowseError>> + Send>);

impl FolderReader {
    pub fn fixture(
        entries: impl Iterator<Item = Result<ListedEntry, BrowseError>> + Send + 'static,
    ) -> Self {
        Self(Source::Fixture(Entries(Box::new(entries))))
    }
}

impl Entries {
    /// Follow the batch rules of the native listing.
    pub(super) fn next_batch(mut self, cancelled: impl Fn() -> bool) -> FolderBatch {
        let mut entries = Vec::new();
        while entries.len() < BATCH_LIMIT {
            if cancelled() {
                return FolderBatch::Cancelled;
            }
            match self.0.next() {
                Some(Ok(entry)) => entries.push(entry),
                Some(Err(error)) => return FolderBatch::Failed { entries, error },
                None => return FolderBatch::Complete(entries),
            }
        }
        FolderBatch::Partial {
            entries,
            rest: FolderReader(Source::Fixture(self)),
        }
    }
}
