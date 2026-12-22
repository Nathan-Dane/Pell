//! Folders a window can browse without another answer from the picker.
use crate::presentation::sidebar::{Location, RowKey};

/// One such folder. Its text is for display only and may equal another place's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub target: PlaceTarget,
    pub location: Location,
    /// Whether the window is browsing it now.
    pub current: bool,
}

/// Which place to visit. It is refused once the window has moved on, and by any
/// other window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceTarget {
    /// The location that offered it.
    pub(super) base: RowKey,
    pub(super) folder: PlaceFolder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PlaceFolder {
    Picked,
    Current,
}
