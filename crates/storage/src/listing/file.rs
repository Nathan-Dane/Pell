//! One file activated below a chosen root.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::native;
use crate::inspection::{Failure, Reader};

/// The regular file that one activation opened. It permits reading that file and
/// nothing else, and proves nothing about its bytes.
///
/// Clones share the open handle, which keeps the identity from being reused.
/// Drop every clone once the file has an owner or the request is abandoned.
/// Until then Windows refuses to rename the folders above the file.
#[derive(Clone)]
pub struct ListedFile {
    path: PathBuf,
    file: Arc<File>,
    identity: native::Identity,
}

impl ListedFile {
    pub(super) fn new(path: PathBuf, file: File, identity: native::Identity) -> Self {
        Self {
            path,
            file: Arc::new(file),
            identity,
        }
    }

    /// The root's location joined with the original names, for display only. It
    /// may lead elsewhere by now, so never open it in place of [`Self::reader`].
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether two activations opened the same file, by any name. This only
    /// routes to an owner and never grants a write.
    pub fn same_file(&self, other: &Self) -> bool {
        self.identity == other.identity
    }

    /// Query the held file directly, including all 128 identifier bits on Windows.
    pub(crate) fn matches_handle(&self, file: &File) -> std::io::Result<bool> {
        #[cfg(unix)]
        let identity = native::identity(file)?;
        #[cfg(windows)]
        let identity = pell_file_metadata::identity(file)?;
        Ok(self.identity == identity)
    }

    /// Start inspecting this file, wherever it has moved. Each reader stamps the
    /// current length and time, so call this again to retry after
    /// [`Failure::Changed`]. Readers do not disturb each other's pages.
    pub fn reader(&self) -> Result<Reader, Failure> {
        Reader::from_file(self.file.try_clone()?)
    }
}
