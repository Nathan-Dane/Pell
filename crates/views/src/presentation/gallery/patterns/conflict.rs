use std::{borrow::Cow, ops::Range};

use super::copy;

pub const TITLE: &str = "This file changed on disk";
pub const SUMMARY: &str = "Compare versions or save your edits as a copy.";
pub const SAVE_FAILED_TITLE: &str = "Could not save a copy";
pub const SAVE_FAILED_SUMMARY: &str = "Your unsaved edits are still here.";
pub const READ_ONLY_FOLDER: &str = "The folder is read-only.";
pub const KEEP_BOTH: &str = "Keep both";
pub const COMPARE_TITLE: &str = "Compare versions";
pub const COMPARE_SUMMARY: &str = "4 text differences";
pub const STALE_TITLE: &str = "Comparison out of date";
pub const STALE_SUMMARY: &str =
    "The file changed again on disk. Your edits are still here. Refresh to see the latest version.";
pub const REFRESH: &str = "Refresh comparison";
pub const SIMULATE_CHECKPOINT: &str = "Simulate a draft backup";
pub const SIMULATE_DISK_CHANGE: &str = "Simulate a disk change";
pub const CHECKPOINT_SUCCEEDED: &str = "Draft backed up locally";
pub const SCROLL_HINT: &str = "Scroll to see more";
pub const SCROLL_FOR_EDITS: &str = "Scroll for your edits";
pub const KEEP_ONE: &str = "Keep one…";
pub const KEEP_ONE_TITLE: &str = "Keep one version";
pub const KEEP_ONE_MESSAGE: &str = "The other version will be lost after confirmation.";
pub const USE_DISK: &str = "Use disk version…";
pub const REPLACE_DISK: &str = "Replace disk version…";
pub const DISCARD_TITLE: &str = "Discard your edits?";
pub const DISCARD_MESSAGE: &str =
    "The newer file will open. You’ll lose your unsaved changes and their undo history.";
pub const DISCARD_EDITS: &str = "Discard edits";
pub const REPLACE_TITLE: &str = "Replace the disk version?";
pub const REPLACE_MESSAGE: &str =
    "Your edits will replace the newer file. You’ll lose the disk version.";
pub const REPLACE_FILE: &str = "Replace file";
pub const COPY_TITLE: &str = "Save a copy";
pub const COPY_MESSAGE: &str = "Save your edits as a separate sample file to keep both versions.";
pub const COPY_NAME: &str = "North shore field notes — copy.md";
pub const COPY_NAME_LABEL: &str = "Copy filename";
pub const COPY_NAME_EMPTY: &str = "Enter a filename.";
pub const COPY_NAME_ERROR: &str = "Enter a different filename without path separators.";
pub const COPY_NAME_BYTES: usize = 255;
pub const SAVE: &str = "Save copy";
pub const COPIED: &str = "Both versions kept";
pub const COPIED_MESSAGE: &str = "Your edits are in a separate copy.";
pub const OPENED_DISK: &str = "Disk version opened";
pub const OPENED_DISK_MESSAGE: &str = "The unsaved edits were discarded in this example.";
pub const REPLACED_DISK: &str = "Disk version replaced";
pub const REPLACED_DISK_MESSAGE: &str = "Your edits replaced the newer file in this example.";

#[derive(Clone)]
pub struct Version {
    pub label: Cow<'static, str>,
    pub detail: &'static str,
    accessible_version: &'static str,
    pub text: &'static str,
    pub changed: &'static [Range<usize>],
}

impl Version {
    pub fn accessible_name(&self) -> String {
        format!("{}. {}. {}", self.label, self.detail, self.text)
    }

    pub fn accessible_changes(&self) -> String {
        let changed = self
            .changed
            .iter()
            .map(|range| &self.text[range.clone()])
            .collect::<Vec<_>>()
            .join(", ");
        format!("{}. Changed text: {changed}", self.accessible_version)
    }
}

// Byte ranges authored against the two short, visible-text fixtures. No document diff
// is needed for this isolated example.
const DISK_TEXT: &str = "Twelve gulls by the west pier. Meet at the boathouse at dawn.";
const EDITED_TEXT: &str =
    "Fifteen gulls by the east pier. Meet at the boathouse at noon. Bring the field guide.";

const DISK_VERSION: Version = Version {
    label: Cow::Borrowed("On disk"),
    detail: "Modified 09:40",
    accessible_version: copy::DISK,
    text: DISK_TEXT,
    changed: &[0..6, 20..24, 56..60],
};
const EDITED_VERSION: Version = Version {
    label: Cow::Borrowed("Your edits"),
    detail: "This window · Unsaved · 09:42",
    accessible_version: copy::NOTE,
    text: EDITED_TEXT,
    changed: &[0..7, 21..25, 57..61, 63..85],
};

const UPDATED_DISK_VERSION: Version = Version {
    detail: "Modified 09:44",
    accessible_version: "On disk · Modified 09:44",
    text: "Twenty gulls by the outer pier. Meet at the boathouse at dusk.",
    changed: &[0..6, 20..25, 57..61],
    ..DISK_VERSION
};

pub static VERSIONS: [Version; 2] = [DISK_VERSION, EDITED_VERSION];
pub static UPDATED_VERSIONS: [Version; 2] = [UPDATED_DISK_VERSION, EDITED_VERSION];
pub static STALE_VERSIONS: [Version; 2] = [
    Version {
        label: Cow::Borrowed("Previous disk version"),
        detail: "09:40",
        accessible_version: "Previous disk version · 09:40",
        ..DISK_VERSION
    },
    EDITED_VERSION,
];

const ORIGINAL: Version = Version {
    label: Cow::Borrowed(copy::NAME),
    detail: "On disk · 09:40",
    changed: &[],
    accessible_version: copy::DISK,
    text: DISK_TEXT,
};
pub static OPENED_DISK_VERSIONS: [Version; 1] = [ORIGINAL];
pub static UPDATED_OPENED_DISK_VERSIONS: [Version; 1] = [Version {
    detail: "On disk · 09:44",
    accessible_version: UPDATED_DISK_VERSION.accessible_version,
    text: UPDATED_DISK_VERSION.text,
    ..ORIGINAL
}];

pub fn saved_copy_versions(name: &str, disk: &Version) -> Vec<Version> {
    vec![
        disk.clone(),
        Version {
            label: Cow::Owned(name.to_owned()),
            detail: "Saved copy",
            accessible_version: "Saved copy",
            changed: &[],
            text: EDITED_TEXT,
        },
    ]
}
pub static REPLACED_DISK_VERSIONS: [Version; 1] = [Version {
    label: Cow::Borrowed(copy::NAME),
    detail: "Saved to the original file",
    accessible_version: "Saved to the original file",
    changed: &[],
    text: EDITED_TEXT,
}];
