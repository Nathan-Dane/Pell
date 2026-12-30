//! Portable presentation for the Files sidebar, without disk authority.
//! [`Browser`](crate::window::browser::Browser) owns the state behind them.
use crate::{file_type::FileType, icon::Icon};
use pell_actions::OpenId;
pub use pell_actions::browse::organize::{
    AffectedTab, BlockedId, Destination, Impact, ImpactId, ImpactList, Operation, Origin, Outcome,
    PlanId, Preview, Reason, Review, Right, TrashDecision, TrashImpact, validate_name,
};
pub use pell_actions::browse::{
    BrowseError, EntryKind, FolderPage, FolderRow, FolderToken, FolderWalk, FolderWalkError,
    ListedFile,
};

pub mod naming;

/// One entry in this window's tree. It survives sorting, collapsing and a
/// refresh that still finds the same native name and kind. Never reused, not even
/// by another window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowKey {
    pub(crate) listing: u32,
    pub(crate) entry: u32,
}

impl RowKey {
    /// A stable element identity for the kit.
    pub fn id(self) -> u64 {
        (u64::from(self.listing) << 32) | u64::from(self.entry)
    }
}

/// An entry and the folder that lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Spot {
    pub folder: RowKey,
    pub key: RowKey,
}

/// A displayed row. Callbacks keep it and the browser checks it again before
/// acting. It is refused once its location, entry or visibility is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub(crate) base: RowKey,
    pub(crate) spot: Spot,
}

impl Target {
    pub fn key(self) -> RowKey {
        self.spot.key
    }
}

/// What is known about a folder's contents. Rows that were read stay listed in
/// every state, so a stopped or failed folder can still show some of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderState {
    /// Never expanded.
    Unlisted,
    /// No complete listing yet. Rows arrive in native order.
    Loading,
    /// Listed to the end at least once and sorted.
    Ready,
    /// Cancelled before the end.
    Stopped,
    /// The last attempt failed. Rows can be partial or from an earlier listing.
    Failed(BrowseError),
}

pub struct Row<'a> {
    pub target: Target,
    /// The native name in readable, unambiguous form.
    pub label: &'a str,
    pub kind: EntryKind,
    /// Levels below the browsed location, starting at zero.
    pub depth: u16,
    /// Whether children are displayed. Absent for anything but a folder. A
    /// filter opens folders around their matches.
    pub expanded: Option<bool>,
    /// Absent for anything but a folder.
    pub state: Option<FolderState>,
    /// Entries in a completely listed folder.
    pub children: Option<usize>,
    /// The place among displayed siblings, starting at zero, and their number.
    pub place: usize,
    pub siblings: usize,
    pub focused: bool,
    pub selected: bool,
    /// The document last opened from this row. Compare it with the window's
    /// active document. Neither focus nor selection changes it.
    pub open: Option<OpenId>,
}

impl Row<'_> {
    /// An open folder looks open. One that failed says so, open or not.
    pub fn icon(&self) -> Icon {
        match self.kind {
            EntryKind::File => FileType::of(self.label).icon(),
            EntryKind::Link => Icon::Link,
            EntryKind::Unavailable => Icon::Unavailable,
            EntryKind::Folder => match (self.state, self.expanded) {
                (Some(FolderState::Failed(_)), _) => Icon::FolderWarning,
                (_, Some(true)) => Icon::FolderOpen,
                _ => Icon::Folder,
            },
        }
    }
}

/// The browsed folder, for display only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub label: String,
    pub full_path: String,
}

/// Keyboard movement through displayed rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Previous,
    Next,
    First,
    Last,
    /// Expand a closed folder, or move to its first child.
    Into,
    /// Collapse an open folder, or move to its parent.
    Out,
}

/// Presentation only. Never use a highlight as operation evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveState {
    Listed(Target),
    Collapsed(Target),
    Filtered,
    Outside,
    Missing,
}
