//! Original names from the picked root down to a folder. Children share their
//! parent's names, so a deep tree can queue every folder without copying them.
use std::{ffi::OsString, iter, sync::Arc};

/// The root itself has no level.
#[derive(Clone, Default)]
pub(super) struct FolderPath(Option<Arc<Level>>);

struct Level {
    parent: Option<Arc<Level>>,
    name: OsString,
}

impl FolderPath {
    pub fn child(&self, name: OsString) -> Self {
        Self(Some(Arc::new(Level {
            parent: self.0.clone(),
            name,
        })))
    }

    /// Copy the names in order. The cost grows with the depth, so call this for
    /// one folder at a time and on a worker where possible.
    pub fn components(&self) -> Vec<OsString> {
        let mut names: Vec<_> = iter::successors(self.0.as_deref(), |l| l.parent.as_deref())
            .map(|level| level.name.clone())
            .collect();
        names.reverse();
        names
    }

    #[cfg(test)]
    pub fn shares(&self, parent: &Self) -> bool {
        match (self.0.as_ref().map(|level| &level.parent), &parent.0) {
            (Some(Some(own)), Some(parent)) => Arc::ptr_eq(own, parent),
            (Some(None), None) => true,
            _ => false,
        }
    }
}

impl Drop for Level {
    /// Release a long chain in a loop instead of one call inside another.
    fn drop(&mut self) {
        let mut next = self.parent.take();
        while let Some(level) = next {
            next = Arc::into_inner(level).and_then(|mut level| level.parent.take());
        }
    }
}
