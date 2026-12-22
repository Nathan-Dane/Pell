//! Folders reached from a picked root, one listed name at a time. Every folder
//! shares the names above it, so keeping many listings of a deep tree stores
//! each name once.
use super::{
    BrowseError, BrowseRoot, EntryKind, FolderReader, ListedEntry, RootSource, Source, relative,
};
use std::{
    ffi::{OsStr, OsString},
    iter,
    sync::Arc,
};

/// The picked folder, or one that a listing reported below it. It permits
/// listing that folder and keeps nothing open. Clones share the same names.
#[derive(Clone)]
pub struct ListedFolder(pub(super) Arc<Folder>);

pub(super) struct Folder {
    pub root: BrowseRoot,
    /// The folder that listed this one, and its original name there. The picked
    /// folder has neither.
    listed: Option<(Arc<Folder>, OsString)>,
}

impl ListedFolder {
    pub(super) fn picked(root: BrowseRoot) -> Self {
        Self(Arc::new(Folder { root, listed: None }))
    }

    pub(super) fn child(parent: &Arc<Folder>, name: OsString) -> Self {
        Self(Arc::new(Folder {
            root: parent.root.clone(),
            listed: Some((parent.clone(), name)),
        }))
    }

    /// Original names from the root down to this folder. They describe it and
    /// cannot be used to list one. The cost grows with the depth.
    pub fn components(&self) -> Vec<&OsStr> {
        self.0.names()
    }

    /// Open this folder for listing. Storage checks the root and every step
    /// again. A name that could lead anywhere but to a child is refused.
    pub fn list(&self) -> Result<FolderReader, BrowseError> {
        let names = self.components();
        let relative = relative(&names).ok_or(BrowseError::Failed)?;
        let source = match &self.0.root.0.source {
            RootSource::Native(root) => Source::Native(
                root.list(&relative)
                    .map_err(|error| BrowseError::below_root(&error))?,
            ),
            #[cfg(feature = "test-support")]
            RootSource::Fixture(folders) => {
                let names: Vec<_> = names.into_iter().map(OsStr::to_owned).collect();
                Source::Fixture(folders.list(&names)?)
            }
        };
        Ok(FolderReader {
            folder: self.0.clone(),
            source,
        })
    }

    /// Whether this folder holds only its own name and shares the rest with the
    /// folder that listed it.
    #[cfg(feature = "test-support")]
    pub fn shares(&self, parent: &Self) -> bool {
        let listed = self.0.listed.as_ref();
        listed.is_some_and(|(folder, _)| Arc::ptr_eq(folder, &parent.0))
    }
}

impl Folder {
    pub fn entry(folder: &Arc<Self>, name: OsString, kind: EntryKind) -> ListedEntry {
        ListedEntry {
            folder: folder.clone(),
            name,
            kind,
        }
    }

    pub fn names(&self) -> Vec<&OsStr> {
        let mut names: Vec<_> =
            iter::successors(Some(self), |folder| Some(&*folder.listed.as_ref()?.0))
                .filter_map(|folder| Some(folder.listed.as_ref()?.1.as_os_str()))
                .collect();
        names.reverse();
        names
    }
}

impl Drop for Folder {
    /// Release a long chain in a loop instead of one call inside another.
    fn drop(&mut self) {
        let mut next = self.listed.take();
        while let Some((folder, _)) = next {
            next = Arc::into_inner(folder).and_then(|mut folder| folder.listed.take());
        }
    }
}
