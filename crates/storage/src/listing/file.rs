//! One file activated below a chosen root.

use super::{Root, native};
use crate::{
    handle::Handle,
    inspection::{Failure, Reader},
    save::{Version, same_destination_held},
};
use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

fn folder_handle(folder: native::Folder) -> io::Result<Handle> {
    #[cfg(windows)]
    let folder = File::from(folder);
    Handle::strict(folder)
}

/// The regular file that one activation opened. A reader stays on the held file.
/// Editing requires a separate checked binding.
///
/// Clones share the open handle, which keeps the identity from being reused.
/// Drop every clone once the file has an owner or the request is abandoned.
/// Until then Windows refuses to rename the folders above the file.
#[derive(Clone)]
pub struct ListedFile {
    path: PathBuf,
    root: Root,
    relative: PathBuf,
    parent: Arc<Handle>,
    parent_identity: native::Identity,
    file: Arc<Handle>,
    identity: native::Identity,
}

impl ListedFile {
    pub(super) fn new(
        root: Root,
        relative: &Path,
        parent: native::Folder,
        file: File,
        identity: native::Identity,
    ) -> io::Result<Self> {
        Ok(Self {
            path: root.path.join(relative),
            relative: relative.into(),
            root,
            parent_identity: native::identity(&parent)?,
            parent: Arc::new(folder_handle(parent)?),
            file: Arc::new(Handle::strict(file)?),
            identity,
        })
    }

    /// Recheck the picked root and each child before proving write access.
    pub fn bind(&self) -> io::Result<Version> {
        let above = self.relative.parent().ok_or_else(super::not_child_names)?;
        let reached = folder_handle(self.root.descend(above)?)?;
        Version::from_listed(&self.path, reached, &self.parent, &self.file)
    }

    /// Save's destination rule, resolving only the other tab's path.
    pub fn same_destination(&self, bound: &Path) -> io::Result<bool> {
        if bound == self.path {
            return Ok(true);
        }
        if same_destination_held(bound, Some(&self.file), &self.path, || {
            Ok(self.parent.as_ref())
        })? {
            return Ok(true);
        }
        // An inspection may have opened a replacement while this pin waited.
        // Follow its parent as Save does, solely to refuse a collision.
        let name = bound.file_name().ok_or_else(super::not_child_names)?;
        if !self.similar_name(name) {
            return Ok(false);
        }
        let dir = bound.parent().ok_or_else(super::not_child_names)?;
        match native::open_root(dir) {
            Ok(parent) => self.replaced_entry(parent, name),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Resolve every component from the open volume root. A temporary
    /// replacement of an ancestor cannot redirect the leaf lookup.
    pub fn same_entry(&self, bound: &Path) -> io::Result<bool> {
        let volume = bound
            .ancestors()
            .last()
            .filter(|p| p.is_absolute())
            .ok_or_else(super::not_child_names)?;
        let relative = bound
            .strip_prefix(volume)
            .map_err(|_| super::not_child_names())?;
        let root = Root::open(volume)?;
        let parent = match root.descend(relative.parent().ok_or_else(super::not_child_names)?) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(false);
            }
            other => other?,
        };
        let name = relative.file_name().ok_or_else(super::not_child_names)?;
        match native::open_file(&parent, name) {
            Ok((file, _)) => {
                if self.matches_handle(&Handle::strict(file)?)? {
                    return Ok(true);
                }
                // Literal path claims are decided by Actions before this lookup.
                if bound == self.path {
                    return Ok(false);
                }
                self.replaced_entry(parent, name)
            }
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    || (e.kind() == io::ErrorKind::Unsupported
                        && e.get_ref().is_none()
                        && e.raw_os_error().is_none()) =>
            {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    fn similar_name(&self, name: &std::ffi::OsStr) -> bool {
        self.relative.file_name().is_some_and(|leaf| {
            name.to_string_lossy().to_uppercase() == leaf.to_string_lossy().to_uppercase()
        })
    }

    // A replacement may have been opened while our reply waited. Only
    // consider a spelling collision in the very same held directory.
    fn replaced_entry(&self, parent: native::Folder, name: &std::ffi::OsStr) -> io::Result<bool> {
        let leaf = self
            .relative
            .file_name()
            .ok_or_else(super::not_child_names)?;
        if !self.similar_name(name) {
            return Ok(false);
        }
        if native::identity(&parent)? != self.parent_identity {
            // Different directories disprove a spelling collision only if
            // the selected parent still occupies its checked location. A
            // replacement can otherwise make both names point into the new
            // directory. Recheck the parent only, never the displayed leaf.
            let above = self.relative.parent().ok_or_else(super::not_child_names)?;
            let current = self.root.descend(above)?;
            if native::identity(&current)? != self.parent_identity {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            return Ok(false);
        }
        if name == leaf {
            return Ok(true);
        }
        // Two distinct names can coexist on a case-sensitive volume. Resolve
        // this rare collision from directory entries, without opening the
        // pin's label. Fail closed if a bounded pass cannot distinguish them.
        let mut names = native::read(parent, PathBuf::new())?;
        let mut listed = false;
        let mut bound = false;
        // A single display batch need not contain both entries. Bound
        // directory work independently and retain only two exact matches.
        const MAX_ALIAS_ENTRIES: usize = 65_536;
        for _ in 0..MAX_ALIAS_ENTRIES {
            let Some(entry) = names.next() else {
                return if listed && !bound {
                    Ok(true)
                } else {
                    Err(io::ErrorKind::WouldBlock.into())
                };
            };
            let entry = entry?;
            listed |= entry.name == leaf;
            bound |= entry.name == name;
            if listed && bound {
                return Ok(false);
            }
        }
        Err(io::ErrorKind::WouldBlock.into())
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
    pub(crate) fn matches_handle(&self, file: &Handle) -> std::io::Result<bool> {
        Handle::strict(self.file.as_file().try_clone()?)?.same(file)
    }

    /// Start inspecting this file, wherever it has moved. Each reader stamps the
    /// current length and time, so call this again to retry after
    /// [`Failure::Changed`]. Readers do not disturb each other's pages.
    pub fn reader(&self) -> Result<Reader, Failure> {
        Reader::from_file(self.file.as_file().try_clone()?)
    }
}
