//! Which open items already hold a listed file. This compares held files only
//! and stays apart from [`Resolution`](super::Resolution), which works by path.
use super::DiskVersion;
use crate::{OpenId, browse::PinnedFile};
use std::io;

/// A file that an open item keeps open.
#[derive(Clone, Copy)]
pub enum HeldFile<'a> {
    Version(&'a DiskVersion),
    Pinned(&'a PinnedFile),
}

impl HeldFile<'_> {
    fn matches(self, pin: &PinnedFile) -> io::Result<bool> {
        match self {
            Self::Version(version) => version.same_listed(pin),
            Self::Pinned(held) => Ok(held.same_file(pin)),
        }
    }
}

/// What the supplied files show about a pin. No outcome permits opening an
/// editable session, names a save destination or grants a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldOwner {
    /// Every supplied file was compared and none is the pinned one. This is not
    /// admission. An item left out of the lookup may still show or claim it.
    Unmatched,
    /// Of the supplied files, only this item's matched, and every comparison
    /// succeeded.
    One(OpenId),
    /// At least two items hold the pinned file. A failed comparison elsewhere
    /// cannot change that.
    Competing,
    /// A comparison failed, so another owner may exist. This is reported even if
    /// one item matched, because that item may not be the only one.
    Unknown,
}

impl HeldOwner {
    /// Compare the pin with the files that open items hold. The order does not
    /// affect the outcome, and an item may supply several files.
    ///
    /// Names, paths and bytes are never consulted, so a renamed file still
    /// matches and an identical copy does not. An inspection opened by path has
    /// no held file to supply. The caller must account for it separately and must
    /// not read `Unmatched` as proof that it shows something else.
    ///
    /// The answer describes these files at the time of the call. Compare again
    /// if the open items change. This queries open handles and can block, so run
    /// it on a worker.
    pub fn find<'a>(
        pin: &PinnedFile,
        held: impl IntoIterator<Item = (OpenId, HeldFile<'a>)>,
    ) -> Self {
        let mut owner = None;
        let mut unresolved = false;
        for (id, file) in held {
            match file.matches(pin) {
                Ok(false) => (),
                Ok(true) if owner.is_some_and(|found| found != id) => return Self::Competing,
                Ok(true) => owner = Some(id),
                Err(_) => unresolved = true,
            }
        }
        match owner {
            _ if unresolved => Self::Unknown,
            Some(id) => Self::One(id),
            None => Self::Unmatched,
        }
    }
}
