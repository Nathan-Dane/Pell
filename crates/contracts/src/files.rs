//! Checked Files view operations. No document or path authority.
use crate::{Command, FULL, RESTORE, Window};

/// The window owns this state. Restoring uses the space available at release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SidebarMode {
    Hidden,
    Dock,
    Sheet,
    Full,
}

impl SidebarMode {
    pub fn size_action(self) -> Option<SidebarAction> {
        match self {
            Self::Hidden => None,
            Self::Dock | Self::Sheet => Some(SidebarAction::Full),
            Self::Full => Some(SidebarAction::Restore),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SidebarAction {
    Full,
    Restore,
}

impl SidebarAction {
    pub const fn command(self) -> Command<Window> {
        match self {
            Self::Full => FULL,
            Self::Restore => RESTORE,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CollapseSummary {
    /// False still means the command ran and retired outstanding walks.
    pub changed: bool,
    /// Stable row key after applying the displayed filter, never a row index.
    pub focused: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Denied,
    Stale,
    Busy,
}
