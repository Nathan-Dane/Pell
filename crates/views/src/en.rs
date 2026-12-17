pub const NOTE: &str = "Note";
pub const SOURCE: &str = "Source";
pub const VIEW_SOURCE: &str = "View Source";
pub const VIEW_NOTE: &str = "View Note";
pub const EDITOR: &str = "Sample source editor";
pub const UNDO: &str = "Undo";
pub const REDO: &str = "Redo";
pub const SAMPLE: &str = "Sample note";
pub const SAMPLE_NOTICE: &str = "Changes stay in memory";
pub const CONFLICT: &str = "The document changed. Please try again.";
pub const TOO_LONG: &str = "This edit would exceed the sample size limit.";
pub const COPY_FAILED: &str = "Could not confirm the copy. The text is unchanged.";
pub const PASTE_FAILED: &str = "Could not paste. Copy plain text and try again.";
pub const PARTIAL_CHARACTER: &str = "Move the cursor or selection to a whole character boundary.";
pub const SOURCE_ONLY: &str = "Note is unavailable until the sample text is restored.";
pub const TITLE: &str = "Pell";
pub const UNAVAILABLE: &str = "Unavailable";
pub const DISCARD_CHANGES: &str = "Discard unsaved changes?";
pub const CLOSE_WARNING: &str = "Closing this window will permanently discard your changes.";
pub const CANCEL: &str = "Cancel";
pub const DISCARD: &str = "Discard";

pub const READ_ONLY: &str = "Source · Read only";
pub const EDIT_COPY: &str = "Edit a temporary copy";
pub const COPY_NOTICE: &str = "Memory only · No save or recovery";
pub const COPY_TITLE: &str = "Source · Temporary copy";
pub const COPY_EDITOR: &str = "Temporary copy source editor";
pub const COPY_LIMIT: &str = "This edit would exceed 8,192 UTF-8 bytes.";
pub const COPY_CLIPBOARD: &str = "Clipboard unavailable for temporary copies.";
pub const LOADING: &str = "Loading…";
pub const EMPTY: &str = "Empty file";
pub const UNSUPPORTED: &str = "Only regular files can be inspected.";
pub const READ_ERROR: &str = "Could not read the file.";
pub const CHANGED: &str = "File changed. Reopen it to continue.";
pub const PREVIOUS: &str = "Previous";
pub const NEXT: &str = "Next";
pub const RAW: &str = "Raw bytes (hex)";
pub const TEXT: &str = "Text";
pub const MIXED: &str = "Source with raw bytes";

pub fn range(start: u64, end: u64, hint: Option<&str>) -> String {
    match hint {
        Some(id) => format!(
            "Byte offsets {start}–{end} · {} by extension only",
            id.to_ascii_uppercase()
        ),
        None => format!("Byte offsets {start}–{end}"),
    }
}

pub const MINIMIZE: &str = "Minimize window";
pub const MAXIMIZE: &str = "Maximize window";
pub const RESTORE: &str = "Restore window";
pub const CLOSE_WINDOW: &str = "Close window";

pub const NEW: &str = "New note";
pub const UNTITLED: &str = "Untitled";
pub const MODIFIED: &str = "Untitled · Modified";
pub const DRAFT_EDITOR: &str = "Untitled note editor";
pub const DRAFT_STATUS: &str = "8,192 byte limit";
pub const DRAFT_CLIPBOARD: &str = "Clipboard unavailable for untitled notes.";
pub const NEW_WARNING: &str = "Creating a new note will permanently discard your changes.";
