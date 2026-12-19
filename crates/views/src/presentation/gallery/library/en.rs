pub const OPEN_TABS: &str = super::super::documents::OPEN_TABS;
pub const PINNED: &str = "Pinned";
pub const AVAILABLE: &str = "Available";
pub const NO_OPEN_TABS: &str = "No open tabs";
pub const NO_PINNED: &str = "No pinned files";
pub const NO_AVAILABLE: &str = "No available files";
pub const NO_MATCHES: &str = "No matching files";
pub const NO_REVIEW_RESULTS: &str = "No results for this document";
pub const OPEN: &str = "Open";
pub const SWITCH: &str = "Switch to tab";
pub const PIN: &str = "Pin";
pub const UNPIN: &str = "Unpin";
pub const FILE_OPTIONS: &str = "File options…";
pub const CLOSE: &str = "Close tab";
pub const LOADING: &str = "Opening file…";
pub const FAILED: &str = "The sample file could not be opened.";
pub const RETRY: &str = "Retry";

pub const FILTER: &str = "Filter files";
pub const FILE: &str = "File";
pub const SAMPLE_ORIGIN: &str = "Sample file";
pub const OPEN_STATE: &str = "Open tab";
pub const MODIFIED: &str = "Modified";
pub const FILES_LOADING: &str = "Loading files…";
pub const FILES_FAILED: &str = "Files could not be loaded.";
pub const SHOW_LOADING: &str = "Files loading";
pub const SHOW_FAILURE: &str = "Files failure";
pub const RECOVERY: &str = "Recovery";
pub const BACK: &str = "Back";
pub const BACK_TO_CONTROLS: &str = "Back to Controls";
pub const UNSAVED_COPY: &str = "Unsaved copy";
pub const UNDO_RECOVERED_EDIT: &str = "Undo";

pub fn file_menu_name(document: &str) -> String {
    format!("{FILE} · {document}")
}
