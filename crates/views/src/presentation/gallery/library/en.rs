pub const OPEN: &str = "Open";
pub const SWITCH: &str = "Switch to tab";
pub const PIN: &str = "Pin in window";
pub const UNPIN: &str = "Unpin";
pub const FILE_OPTIONS: &str = "File options…";
pub const CLOSE: &str = "Close tab";
pub const LOADING: &str = "Opening file…";
pub const FAILED: &str = "The sample file could not be opened.";
pub const RETRY: &str = "Retry";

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
