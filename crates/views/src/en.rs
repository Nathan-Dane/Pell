pub mod preferences;
pub mod styles;

pub const TABLE: &str = "Table";
pub const VIEW_TABLE: &str = "View Table";
pub const ORDER_CLEARED: &str = "Sort and filter cleared to reveal the selected record";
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
pub const EDIT_BUSY: &str = "Edit not applied. Try again shortly.";
pub const EDIT_UNAVAILABLE: &str = "Edit unavailable. Your text is unchanged.";
pub const TOO_LONG: &str = "This edit would exceed the sample size limit.";
pub const COPY_FAILED: &str = "Could not confirm the copy. The text is unchanged.";
pub const PASTE_FAILED: &str = "Could not paste. Copy plain text and try again.";
pub const PARTIAL_CHARACTER: &str = "Move the cursor or selection to a whole character boundary.";
pub const SOURCE_ONLY: &str = "Note is unavailable until the sample text is restored.";
pub const TITLE: &str = "Pell";
pub const UNAVAILABLE: &str = "Unavailable";
pub const SAVE_BEFORE_CLOSE: &str = "Save before closing?";
pub const SAVE_BEFORE_NEW: &str = "Save before starting a new note?";
pub const SAVE_BEFORE_OPEN: &str = "Save before opening another file?";
pub const CLOSE_DOCUMENT: &str = "Close this document?";
pub const START_NEW: &str = "Start a new note?";
pub const OPEN_ANOTHER: &str = "Open another file?";
pub const CLOSE_ANYWAY: &str = "Close anyway";
pub const KEEP_RECOVERY: &str = "Close anyway keeps a recovery copy of this text. Discard doesn't.";
pub const CHOOSE_RECOVERY: &str = "Choose Save As to keep a copy, Close anyway to keep a recovery copy, or Discard to keep neither.";
pub const DISCARD_DOCUMENT: &str = "Discard closes this document without keeping a recovery copy. It won't delete the files listed here.";
pub const DISCARD_UNSAVED_CHANGES: &str = "Discard unsaved changes?";
pub const CLOSE_WARNING: &str = "Discarding edits permanently loses your unsaved changes.";
pub const FINAL_DISCARD_WARNING: &str = "This cannot be undone.";
pub const LEAVE_SAVE_WARNING: &str = "Discarded edits cannot be recovered.";
pub const UNSAVED_EDITS: &str = file::UNSAVED_EDITS;
pub const TEMPORARY_COPY: &str = "Temporary copy · Unsaved edits";
pub const SCROLL_LEAVE_DETAILS: &str = "Scroll file details · Page Up / Page Down";
pub const CANCEL: &str = "Cancel";
pub const DISCARD: &str = "Discard";

pub const CHOOSE_SAVE: &str = "Choose Save to keep your edits, or Discard to lose them.";
pub const CHOOSE_SAVE_AS: &str = "Choose Save As to keep your edits, or Discard to lose them.";
pub const CHOOSE_COPY: &str = "Choose Save As to keep a copy, or Discard to continue without one.";
pub const CHOOSE_DISCARD: &str = "Choose Discard to continue, or Cancel to go back.";

pub fn close_announcement(title: &str, name: &str, choice: &str) -> String {
    format!("{title} {name}. {choice}")
}

pub const READ_ONLY: &str = "Read-only";
pub const EDIT_COPY: &str = "Edit a copy";
pub const INSPECTION_COPY: &str = "Edits apply to a separate copy.";
pub const INSPECTION_PAGED: &str = "Read-only pages";
pub const INSPECTION_AMBIGUOUS: &str = "Showing Source because the delimiter is unclear.";
pub const INSPECTION_RAW: &str = "Source contains raw bytes.";
pub const INSPECTION_RESTRICTED: &str = "Source cannot be edited as text.";
pub const INSPECTION_REASON: &str = "Inspecting the original source.";
pub const COPY_NOTICE: &str = "Save As to keep a copy · No recovery";
pub const COPY_TITLE: &str = "Source · Temporary copy";
pub const COPY_EDITOR: &str = "Temporary copy source editor";
pub const UNSUPPORTED_CONTROL: &str =
    "Nothing inserted. The text contains an unsupported control character.";
pub const COPY_LIMIT: &str = "This edit would exceed 131,072 UTF-8 bytes.";
pub const CLIPBOARD_BUSY: &str = "Clipboard busy. Try again.";
pub const CLIPBOARD_UNAVAILABLE: &str = "Clipboard unavailable on this system.";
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

pub fn inspection_title(name: &str) -> String {
    format!("{name} · {READ_ONLY} — Pell")
}

pub fn range(start: u64, end: u64, hint: Option<&str>) -> String {
    match hint {
        Some(id) => format!("Byte offsets {start}–{end} · {}", facts::extension_only(id)),
        None => format!("Byte offsets {start}–{end}"),
    }
}

pub const NEW: &str = "New or open a note";
pub const SAVED_NOTICE: &str = "No recovery";
pub const SAVED_EDITOR: &str = "Note editor";
pub const UNTITLED_NAME: &str = "Untitled";
pub const UNTITLED: &str = "Untitled — Pell";
pub const MODIFIED: &str = "Untitled · Modified — Pell";
pub const DRAFT_EDITOR: &str = "Untitled note editor";
pub const NEAR_LIMIT: &str = "Near 131,072 byte limit";
pub const COPY_NEAR_LIMIT: &str = "Temporary copy · Near 131,072 byte limit";
pub const COPY_NAME: &str = "Copy";
pub fn file_title(name: &str, modified: bool) -> String {
    if modified {
        format!("{name} · {} — Pell", file::MODIFIED)
    } else {
        format!("{name} — Pell")
    }
}

pub(super) mod status {
    pub const DOCUMENT: &str = "Document";
    pub const SELECTION: &str = "Selection";
    pub const FILE: &str = super::file::TITLE;
    pub const WORDS: &str = "Words";
    pub const CHARACTERS: &str = "Characters";
    pub const READING: &str = "Reading time";

    pub fn reading(minutes: usize, rate: usize) -> String {
        let minutes = super::facts::grouped(minutes as u64);
        format!("About {minutes} min at {rate} wpm")
    }

    pub fn details(summary: &str) -> String {
        named(super::file::DOCUMENT_DETAILS, summary)
    }

    pub fn table(location: Option<&str>, size: &str) -> String {
        match location {
            Some(location) => format!("{location} · {size}"),
            None => size.to_owned(),
        }
    }

    pub fn words(count: usize) -> String {
        let unit = if count == 1 { "word" } else { "words" };
        format!("{count} {unit}")
    }

    pub fn characters(count: usize) -> String {
        let unit = if count == 1 {
            "character"
        } else {
            "characters"
        };
        format!("{count} {unit}")
    }

    pub fn counts(words: usize, characters: usize) -> String {
        format!("{}, {}", self::words(words), self::characters(characters))
    }

    pub fn named(name: &str, summary: &str) -> String {
        format!("{name}: {summary}")
    }
}

pub(super) mod facts {
    pub const FORMAT: &str = "Format";
    pub const UNKNOWN_TYPE: &str = "Unknown file type";
    pub const ENCODING: &str = "Encoding";
    pub const SIZE: &str = "Size";
    pub const LIMIT: &str = "Edit limit";
    pub const WRITING: &str = "Writing";

    pub const UTF8: &str = "UTF-8";
    pub const UTF8_BOM: &str = "UTF-8 with BOM";
    pub const UNKNOWN: &str = "Not determined";
    pub const CHECKED_SAVE: &str = "Save checks for changes on disk first.";
    pub const SAVE_AS: &str = "Use Save As to create a file.";
    pub const SOURCE: &str = "Read-only.";
    pub const SOURCE_COPY: &str = "The original is read-only. Edits need a separate copy.";
    pub const SOURCE_NOT_WRITABLE: &str =
        "Read-only. This file is not writable now. Edits need a separate copy.";
    pub const SOURCE_UNSUPPORTED: &str = "Read-only. The path may use a link, or the file may have extra hard links or metadata that Pell cannot keep. Edits need a separate copy.";
    pub const SOURCE_LOCATION: &str =
        "Read-only. Pell cannot save to this kind of path. Edits need a separate copy.";
    pub const SOURCE_CHANGED: &str = "Read-only. The file changed or moved while it was opening. Close this tab and open it again, or edit a copy of the text shown.";
    pub const SOURCE_UNCHECKED: &str =
        "Read-only. Pell could not check this file for saving. Edits need a separate copy.";
    pub const SOURCE_RAW: &str = "Read-only. This page contains raw bytes.";
    pub const SOURCE_INCOMPLETE: &str =
        "Read-only. Editing needs complete, supported text within the limit.";

    pub fn content(reasons: crate::surface::ContentReasons, raw_page: bool) -> String {
        use crate::surface::Raw;
        use pell_actions::files::UnsafeKind;
        let mut text = match reasons.raw {
            Some(Raw::Bytes) if raw_page => SOURCE_RAW,
            Some(Raw::Bytes) => "Read-only. The file contains raw bytes.",
            Some(Raw::Unsafe(UnsafeKind::Utf16)) => {
                "Read-only. The file starts with a UTF-16 mark."
            }
            Some(Raw::Unsafe(UnsafeKind::Utf32)) => {
                "Read-only. The file starts with a UTF-32 mark."
            }
            Some(Raw::Unsafe(UnsafeKind::InvalidUtf8)) => {
                "Read-only. The file contains invalid UTF-8."
            }
            Some(Raw::Unsafe(UnsafeKind::Nul)) => "Read-only. The file contains a NUL byte.",
            Some(Raw::Unsafe(UnsafeKind::Control)) => {
                "Read-only. The file contains an unsupported control character."
            }
            None => SOURCE,
        }
        .to_owned();
        if reasons.oversized {
            text.push_str(" The file exceeds the edit limit.");
        }
        text
    }

    pub fn grouped(value: u64) -> String {
        let digits = value.to_string();
        let mut text = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                text.push(',');
            }
            text.push(digit);
        }
        text
    }

    fn bytes(count: u64) -> String {
        let unit = if count == 1 { "byte" } else { "bytes" };
        format!("{} {unit}", grouped(count))
    }

    pub fn size(count: u64, modified: bool) -> String {
        if modified {
            format!("{} with unsaved edits", bytes(count))
        } else {
            bytes(count)
        }
    }

    pub fn more_than(count: u64) -> String {
        format!("More than {}", bytes(count))
    }

    pub fn limit(count: u64) -> String {
        format!("{} including any BOM", bytes(count))
    }

    pub fn extension_only(id: &str) -> String {
        format!("{} by extension only", id.to_ascii_uppercase())
    }

    pub fn table_format(id: &str) -> String {
        format!("{} table", id.to_ascii_uppercase())
    }

    pub fn text_format(hint: Option<&str>) -> String {
        const TEXT: &str = "Plain text";
        match hint {
            Some(id) => format!("{TEXT} · {}", extension_only(id)),
            None => TEXT.into(),
        }
    }
}

pub mod file {
    pub const TITLE: &str = "File";
    pub fn button_name(name: &str) -> String {
        format!("{TITLE}: {name}")
    }
    pub const START: &str = super::NEW;
    pub const START_WITH_SAVE: &str = "New, Open, or Save As";
    pub const MODIFIED: &str = "Modified";
    pub const CLEAN: &str = "Saved";
    pub const UNSAVED_EDITS: &str = "Unsaved edits";
    pub const DRAFT: &str = "Unsaved draft";
    pub const NO_DESTINATION: &str = "No saved destination";
    pub const DESTINATION: &str = "Saved destination";
    pub const SOURCE_PATH: &str = "Source path";
    pub const DETAILS: &str = "File details";
    pub const DOCUMENT_DETAILS: &str = "Document details";
    pub const STATUS: &str = "Status";
    pub const BACK: &str = "Back";
    /// The title of a window without a document.
    pub const EMPTY_WINDOW: &str = super::TITLE;
    pub const RESOURCES_FAILED: &str = "Pell couldn’t prepare the editor. Try starting Pell again.";
    pub const WINDOW_FAILED: &str = "Pell couldn’t open its window. Try starting Pell again.";
    pub const NEW: &str = NEW_NOTE;
    pub const OPEN: &str = "Open…";
    pub const OPEN_TABS: &str = "Open tabs";
    pub const FILES: &str = "Files";
    pub const RECENT: &str = "Recent";
    pub const CLOSE_TAB: &str = "Close tab";
    pub const CLOSE_TAB_KEY: &str = if cfg!(target_os = "macos") {
        "⌘W"
    } else {
        "Ctrl+W"
    };
    pub fn tab_name(title: &str, modified: bool) -> String {
        if modified {
            format!("{title} · {MODIFIED}")
        } else {
            title.to_owned()
        }
    }
    pub const NEW_NOTE: &str = "New note";
    pub const START_WRITING: &str = "Start writing…";
    pub const RECOVER_DRAFTS: &str = "Unsaved tabs";
    pub const DOCUMENT_OVERVIEW: &str = "Document overview";
    pub const MORE: &str = "More";
    pub const ALL_ACTIONS: &str = "All actions";
    pub const FINDING_HEADINGS: &str = "Finding headings…";
    pub const NO_SOURCE: &str = "No source text in this view";
    pub const HEADINGS_BUSY: &str = "Could not list headings. Try again shortly.";
    pub const TRY_AGAIN: &str = "Try again";
    pub fn listed_headings(count: usize, more: bool) -> String {
        let number = super::facts::grouped(count as u64);
        match count {
            0 => "No headings".to_owned(),
            _ if more => format!("First {number} headings"),
            1 => format!("{number} heading"),
            _ => format!("{number} headings"),
        }
    }
    pub fn heading_level(depth: usize) -> String {
        format!("Level {depth}")
    }
    pub const NO_RECENT: &str = "No recent files";
    pub const NO_DRAFTS: &str = "No unsaved tabs";
    pub fn more_tabs(hidden: usize) -> String {
        let unit = if hidden == 1 { "tab" } else { "tabs" };
        format!("{hidden} more {unit}")
    }
    pub fn moved_tab(name: &str, position: usize, count: usize) -> String {
        format!("{name} moved to tab {position} of {count}")
    }
    pub const FILTER_TABS: &str = "Filter tabs by name or folder";
    pub const NO_MATCHING_TABS: &str = "No matching tabs";
    /// This filters names in the list. It does not search file contents.
    pub const FILTER_FILES: &str = "Filter by name or folder";
    pub const NO_MATCHING_FILES: &str = "No matching files";
    pub const FILES_WIDTH: &str = "Files sidebar width";
    /// This matches the names loaded so far, not file contents.
    pub const SEARCH_FILES: &str = "Search files";
    pub const CLEAR_SEARCH: &str = "Clear search";
    pub const SORT: &str = "Sort and browse";
    pub fn sort_in(location: &str) -> String {
        format!("{SORT} · {location}")
    }
    pub const FULL_SIDEBAR: &str = "Full sidebar";
    pub const RESTORE_SIDEBAR: &str = "Restore sidebar";
    pub const SORT_BY: &str = "Sort by";
    pub const REFRESH: &str = "Refresh";
    pub const COLLAPSE_ALL: &str = "Collapse all";
    pub const SORT_NAME: &str = "Name";
    pub const BROWSE_FOLDERS: &str = "Browse folders…";
    /// Names the menu that lists the folders. It opens nothing itself.
    pub const BROWSE_TITLE: &str = "Browse folders";
    pub const OPEN_FOLDER: &str = "Open folder…";
    pub const BROWSE_LOCATIONS: &str = "Browse locations";
    pub const PREVIOUS_LOCATION: &str = "Previous location";
    pub const BROWSE_FOLDER: &str = "Browse folder";
    pub const FOLDER_OPTIONS: &str = "Folder options";
    pub const FILE_OPTIONS: &str = "File options";
    pub const LINK_OPTIONS: &str = "Link options";
    pub const COPY_PATH: &str = "Copy path";
    pub const COPY_RELATIVE_PATH: &str = "Copy relative path";
    #[cfg(target_os = "macos")]
    pub const REVEAL_PATH: &str = "Reveal in Finder";
    #[cfg(windows)]
    pub const REVEAL_PATH: &str = "Reveal in File Explorer";
    #[cfg(not(any(target_os = "macos", windows)))]
    pub const REVEAL_PATH: &str = "Reveal in file manager";
    pub const PATH_COPIED: &str = "Path copied";
    pub const RELATIVE_PATH_COPIED: &str = "Relative path copied";
    pub const PATH_COPY_FAILED: &str = "Pell could not copy the path. Try again.";
    pub const PATH_NOT_TEXT: &str = "This name cannot be copied as text.";
    pub fn reveal_missing(name: &str, location: &str) -> String {
        format!("{name} is no longer in {location}. Refresh Files.")
    }
    pub fn reveal_failed(name: &str) -> String {
        format!("Pell could not reveal {name}.")
    }
    pub const CURRENT_FILE: &str = "Current file";
    pub const HOLDS_CURRENT_FILE: &str = "Contains the current file";
    pub const SHOW_IN_FILES: &str = "Show in Files";
    pub fn show_filtered(name: &str) -> String {
        format!("The search hides {name}")
    }
    pub fn show_outside(name: &str, location: &str) -> String {
        format!("{name} is outside {location}")
    }
    pub fn browse_named(location: &str) -> String {
        format!("Browse {location}")
    }
    pub fn show_missing(name: &str, location: &str) -> String {
        format!("{name} is not listed in {location} now.")
    }
    pub fn show_failed(location: &str) -> String {
        format!("Pell cannot list {location} now.")
    }
    pub const LOADING_FOLDER: &str = "Loading…";
    pub const EMPTY_FOLDER: &str = "Empty folder";
    pub const NO_MATCHES: &str = "No matches";
    pub const FOLDER_LINK: &str = "Link";
    pub const ENTRY_UNAVAILABLE: &str = "Unavailable item";
    pub const FOLDER_MISSING: &str = "Folder not found";
    pub const FOLDER_DENIED: &str = "Folder access denied";
    pub const FOLDER_OFFLINE: &str = "Folder is offline";
    pub const FOLDER_REPLACED: &str = "Folder changed · Choose it again";
    pub const NOT_FOLDER: &str = "This is not a folder";
    pub const FOLDER_UNSUPPORTED: &str = "This drive cannot be browsed";
    pub const FOLDER_FAILED: &str = "Could not read this folder";
    pub const PICKER_FAILED: &str = "Could not open the folder picker";
    pub fn row_description(detail: Option<&str>, current: Option<&str>) -> Option<String> {
        match (detail, current) {
            (Some(detail), Some(current)) => Some(format!("{detail}. {current}")),
            _ => detail.or(current).map(str::to_owned),
        }
    }
    pub fn listed_items(count: usize) -> String {
        let unit = if count == 1 { "item" } else { "items" };
        format!("{count} {unit} listed")
    }
    pub fn listed_files(count: usize) -> String {
        let unit = if count == 1 { "file" } else { "files" };
        format!("{count} {unit} listed")
    }
    pub fn listed_tabs(count: usize) -> String {
        let unit = if count == 1 { "tab" } else { "tabs" };
        format!("{count} {unit} listed")
    }
    /// Shown under a long path hint with the keys that reach its other pages.
    pub fn hint_page(page: usize, pages: usize) -> String {
        let keys = if page == 1 {
            "Page Down"
        } else if page == pages {
            "Page Up"
        } else {
            "Page Up or Page Down"
        };
        format!("{page} of {pages} · {keys}")
    }
    /// Separates tabs whose names and locations are identical.
    pub fn tab_position(position: usize) -> String {
        format!("tab {position}")
    }
    pub const SAVE_CURRENT: &str = "Save";
    pub const SAVE: &str = "Save As…";
    pub const RELEASE_KEYS: &str = "Release all keys, then choose Continue.";
    pub const CONTINUE: &str = "Continue";
    pub const OPENING: &str = "Opening…";
    pub const SAVING: &str = "Saving…";
    pub const ERROR: &str = "Could not open this file. Check access and try again.";
    pub const AMBIGUOUS: &str = "This file matches multiple tabs. Choose a tab in Open tabs.";
    pub const FILES_BUSY: &str = "Files are opening. Try again shortly.";
    pub const SAVE_BUSY: &str = "Save busy. Try again shortly.";
    pub const SAVE_UNAVAILABLE: &str = "Save unavailable. Your edits are still open.";
    pub fn save_reason(name: &str, reason: &str) -> String {
        format!("{name} · {reason}")
    }
    pub fn notice_with_earlier(name: &str, earlier: &str) -> String {
        format!("{name} (earlier saves to check · {earlier})")
    }
    pub fn earlier_save(reason: &str, name: &str) -> String {
        format!("{reason} Earlier saves to check before closing · {name}")
    }
    pub const CLOSE_COMPOSING: &str = "Finish entering the current text, then close again.";
    pub const CLOSE_STOPPED: &str =
        "Closing stopped because you kept working. Close again when you're ready.";
    pub const SAVING_RECOVERY: &str = "Saving a recovery copy…";
    pub const REMOVAL_UNKNOWN: &str = "Pell couldn't confirm that the recovery copy was removed.";
    pub const RECOVERY_UNCONFIRMED: &str =
        "Nothing was closed. Pell couldn't confirm the recovery copy.";
    pub const CHECKING_FILES: &str = "Checking open files…";
    pub const CLOSE_CHANGED: &str =
        "This note changed while you were closing. Close again to check it.";
    pub const CHECK_SAVE: &str = "Check before closing";
    pub const CLOSE_FILE_CHANGED: &str = "The original file changed or was replaced.";
    pub const CLOSE_UNCHECKED: &str = "Pell couldn't check the original file.";
    pub const ORIGINAL_UNAVAILABLE: &str = "The original file is unavailable.";
    pub const UNCLEAR_DOCUMENT: &str = "Pell couldn't confirm whether your changes were saved.";
    pub const UNSETTLED_WRITE: &str =
        "Pell wrote the file but couldn't confirm it was safely stored.";
    pub const UNSETTLED_CHECK: &str =
        "Pell verified the file but couldn't confirm it was safely stored.";
    pub const SAVE_CURRENT_TEXT: &str = "Save again to confirm the current text.";
    pub const SAVED_CHECK: &str = "Saved. Check the earlier files before closing.";
    pub const LEAVE_SAVE_AS: &str = "Save\u{a0}As…";
    pub const SAVED_UNCLEAR: &str =
        "Saved. Pell cannot confirm an earlier save. Check the file before you close.";
    pub const NO_SPACE: &str =
        "Not enough space here. Your edits are still open. Use Save\u{a0}As.";
    pub const DENIED: &str = "Pell cannot write here. Your edits are still open. Use Save\u{a0}As.";
    pub const IN_USE: &str = "This file is in use. Try again or use Save\u{a0}As.";
    pub const UNSAFE_REPLACE: &str = "Pell cannot safely replace this file. Use Save\u{a0}As.";
    pub const UNCLEAR_SAVE: &str =
        "Pell cannot confirm this save. Check the file before you close.";
    pub const UNCLEAR_SPACE: &str =
        "Not enough space here. Pell cannot confirm this save. Check the file before you close.";
    pub const UNCLEAR_DENIED: &str =
        "Pell cannot write here. Pell cannot confirm this save. Check the file before you close.";
    pub const UNCLEAR_IN_USE: &str =
        "This file is in use. Pell cannot confirm this save. Check the file before you close.";
    pub const UNCLEAR_REPLACE: &str = "Pell cannot safely replace this file. Pell cannot confirm this save. Check the file before you close.";
    pub const UNCLEAR_COLLISION: &str = "This name is taken. Choose another name. Pell cannot confirm this save. Check the file before you close.";
    pub const WRITE: &str = "Could not save. Choose a different location and try again.";
    pub const EXISTS: &str = "A file already exists here. Choose another name or location.";
    pub const CONFLICT: &str =
        "The destination changed on disk. Compare the files or choose another location.";
    pub const CONFLICT_SAME_TEXT: &str = "Both versions have the same text, but the file changed on disk since Pell last checked it. Choose another location to save.";
    pub const MISSING: &str =
        "This file was moved or deleted. Save\u{a0}As can create it again or use another name.";
    pub const UNREADABLE: &str =
        "The file already here cannot be compared as text. Choose another name or location.";
    pub const OWN_MOVED: &str =
        "This is the file this tab opened, now renamed. Choose another name or location.";
    pub const OPEN_ELSEWHERE: &str =
        "This file is open in another tab. Choose another name or location.";
    pub const GONE: &str = "No longer in this folder";
    pub const EARLIER_VERSION: &str = "An earlier version is open · Close that tab first";
    pub const OPEN_UNVERIFIED: &str = "Could not check open tabs · Try again";
    pub const UNVERIFIED: &str =
        "Could not check this file against your open tabs. Choose a new name or try again.";
    pub const UNSUPPORTED_TARGET: &str =
        "Pell cannot check or replace this item, such as a link or folder. Choose another name.";
    pub const DISK_CHANGED: &str = "Changed on disk";
    pub const DISK_MISSING: &str = "Missing on disk";
    pub const COMPARE: &str = "Compare";
    pub const DISK_VERSION: &str = "On disk";
    pub const PROPOSED_VERSION: &str = "Your edits";
    pub const CHANGED_TEXT: &str = "Changed text";
    pub const ONLY_HIDDEN: &str = "Only line breaks or hidden characters differ.";
    pub const ALSO_HIDDEN: &str = "Line breaks or hidden characters also differ.";
    pub fn spaces(count: usize) -> String {
        let unit = if count == 1 { "space" } else { "spaces" };
        format!("{count} {unit}")
    }
    pub fn tabs(count: usize) -> String {
        let unit = if count == 1 { "tab" } else { "tabs" };
        format!("{count} {unit}")
    }
    /// Spaces other than the ordinary one, such as a no-break space.
    pub fn special_spaces(count: usize) -> String {
        let unit = if count == 1 {
            "special space"
        } else {
            "special spaces"
        };
        format!("{count} {unit}")
    }
    pub const DISK_UNAVAILABLE: &str = "The disk version is unavailable.";
    pub const NOT_ON_DISK: &str = "No file is at this location.";
    pub const REPLACE_TITLE: &str = "Replace this file?";
    pub const REPLACE_MESSAGE: &str = "Review the disk version and your edits.";
    pub const REPLACE_SAME_TEXT: &str = "This file already has the same text as your draft.";
    pub const REPLACE_FILE: &str = "Replace File";
    pub const INVALID: &str = "Remove unsupported control characters before saving.";
    pub const STALE: &str = "The document changed. Check the destination before trying again.";
    pub const REPLACE: &str = super::CLOSE_WARNING;
    pub const HINT: &str = "Save As creates a file or asks before replacing an existing file.";
    pub fn failed_names(names: &[String], omitted: usize) -> String {
        let listed = names.join(", ");
        if omitted == 0 {
            listed
        } else {
            format!("{listed} and {omitted} more")
        }
    }

    pub const OPEN_MULTIPLE_FAILED: &str = "Could not open these files";
    pub const OPEN_FAILED_AND_REFUSED: &str = "Open failed · Other requests were refused";
    pub const OPEN_REFUSED: &str =
        "Some files could not be opened · Choose local files in smaller groups";
    pub const OPEN_FAILED: &str = "Open failed · Check access";
    pub const SAVE_FAILED: &str = "Save failed · Try another location";
    pub const NAME_TAKEN: &str = "Name taken · Choose a new name";
    pub const UNSUPPORTED_CHARACTERS: &str = "Unsupported control characters";
    pub const DOCUMENT_CHANGED: &str = "Document changed · Check destination";
    pub const OPEN_AGAIN: &str = "Document changed · Open the file again";
    pub const FILE_MISSING: &str = "File moved or deleted · Use Save\u{a0}As";
    pub const CANNOT_COMPARE: &str = "Cannot compare that file · Choose a new name";
    pub const OWN_FILE: &str = "This tab's own file · Choose a new name";
    pub const OTHER_TAB: &str = "Open in another tab · Choose a new name";
    pub const CANNOT_REPLACE: &str = "Cannot save over that item · Choose a new name";
    pub const TABS_UNCHECKED: &str = "Could not check open tabs · Choose a new name";
    pub const KEYS: [&[&str]; 4] = if cfg!(target_os = "macos") {
        [&["⌘N"], &["⌘O"], &["⌘S"], &["⇧⌘S"]]
    } else {
        [&["Ctrl+N"], &["Ctrl+O"], &["Ctrl+S"], &["Ctrl+Shift+S"]]
    };
}

pub fn table_cell(
    record: usize,
    column: &str,
    kind: crate::surface::table::CellKind,
) -> impl std::fmt::Display + '_ {
    use crate::surface::table::CellKind;
    let state = match kind {
        CellKind::Value => "",
        CellKind::Empty => ", empty",
        CellKind::Missing => ", missing",
        CellKind::Malformed => ", malformed",
        CellKind::Multiline => ", multiple lines",
    };
    std::fmt::from_fn(move |f| write!(f, "Record {record}, column {column}{state}"))
}

pub fn table_name(
    records: usize,
    columns: usize,
    state: crate::surface::table::TableState,
) -> String {
    use crate::surface::table::{Limit, Stop, TableState};
    let record_unit = if records == 1 { "record" } else { "records" };
    let column_unit = if columns == 1 { "column" } else { "columns" };
    let counts = format!("{records} {record_unit}, {columns} {column_unit}");
    let status = match state {
        TableState::Complete => return format!("Table, {counts}"),
        TableState::Loading => "Loading".into(),
        TableState::Partial => "Reading paused".into(),
        TableState::Stopped(reason) => match reason {
            Stop::Unsafe { at } => format!("Unsafe bytes at offset {at}"),
            Stop::Unclosed { line } => format!("Unclosed quote on line {line}"),
            Stop::Limit(Limit::Fields { .. }) => "Field limit reached".into(),
            Stop::Limit(Limit::Offset { .. }) => "Byte offset limit reached".into(),
            Stop::ReadFailed { at } => format!("Could not read at offset {at}"),
            Stop::Changed => "File changed".into(),
        },
    };
    format!("Table, at least {counts}. {status}")
}

pub(crate) mod table_tools {
    use crate::surface::table::Direction;

    pub const GROUP: &str = "Table tools";
    pub const PIN: &str = "Pin first columns";
    pub const COLUMNS: &str = "Columns to pin";
    pub const NONE: &str = "None";
    pub const SORT_BY: &str = "Sort by column";
    pub const FILTER_BY: &str = "Filter by column";
    pub const ORDER: &str = "Order";
    pub const ORDERS: [&str; 3] = ["File order", "Ascending", "Descending"];
    pub const CONTAINS: &str = "Contains";
    pub const HINT: &str = "Contains…";
    pub const ADD_ROW: &str = "Add row";
    pub const ADD_COLUMN: &str = "Add column";
    pub const EDIT_CELL: &str = "Edit cell";
    pub mod structure;
    pub const CLEAR: &str = "Clear";

    pub fn first(count: usize) -> String {
        if count == 0 {
            NONE.into()
        } else {
            format!("First {count}")
        }
    }

    pub fn pin_note(names: &[String], count: usize) -> String {
        if count == 0 {
            return "Pinned columns stay in view as you scroll sideways.".into();
        }
        let mut text = names.join(", ");
        if count > names.len() {
            text.push_str(&format!(" and {} more", count - names.len()));
        }
        let verb = if count == 1 { "stays" } else { "stay" };
        format!("{text} {verb} in view as you scroll.")
    }

    pub fn found(rows: usize, total: usize, filtered: bool) -> String {
        if filtered {
            format!("{rows} of {total} rows")
        } else {
            format!("{total} rows")
        }
    }
    pub const HEADER: &str = "First row as header";
    pub const COMPACT: &str = "Compact spacing";
    pub const SORT: &str = "Sort";
    pub const FILTER: &str = "Filter";
    pub const NO_ROWS: &str = "No rows";

    pub fn pins(count: usize) -> String {
        match count {
            0 => PIN.into(),
            1 => "Pinned first column".into(),
            _ => format!("Pinned first {count} columns"),
        }
    }

    pub fn column(number: usize) -> String {
        format!("Column {number}")
    }

    pub fn sorted(column: &str, direction: Direction) -> String {
        match direction {
            Direction::Ascending => format!("Sorted by {column}, ascending"),
            Direction::Descending => format!("Sorted by {column}, descending"),
        }
    }

    pub fn filtered(column: &str) -> String {
        format!("Filtered by {column}")
    }

    pub fn location(record: usize, column: usize, header: bool) -> String {
        if header && record == 0 {
            format!("Header · Col {column}")
        } else {
            format!("Row {record} · Col {column}")
        }
    }

    pub fn cells(count: usize) -> String {
        format!("{count} cells")
    }

    pub fn size(rows: usize, columns: usize) -> String {
        format!("{rows} × {columns}")
    }
}
