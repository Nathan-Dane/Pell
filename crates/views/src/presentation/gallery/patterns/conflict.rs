use std::ops::Range;

use super::copy;

pub const TITLE: &str = "This file changed on disk";
pub const COMPARE_TITLE: &str = "Compare versions";
pub const COMPARE_SUMMARY: &str = "4 text differences";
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
pub const SAVE: &str = "Save copy";
pub const COPIED: &str = "Both versions kept";
pub const COPIED_MESSAGE: &str = "Your edits were saved as a separate copy in this example.";
pub const OPENED_DISK: &str = "Disk version opened";
pub const OPENED_DISK_MESSAGE: &str = "The unsaved edits were discarded in this example.";
pub const REPLACED_DISK: &str = "Disk version replaced";
pub const REPLACED_DISK_MESSAGE: &str = "Your edits replaced the newer file in this example.";

pub struct Version {
    pub label: &'static str,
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
const DISK_VERSION: Version = Version {
    label: "On disk",
    detail: "Newer file · 09:40",
    accessible_version: copy::DISK,
    text: "Twelve gulls by the west pier. Meet at the boathouse at dawn.",
    changed: &[0..6, 20..24, 56..60],
};
const EDITED_VERSION: Version = Version {
    label: "Your edits",
    detail: "This window · Unsaved · 09:42",
    accessible_version: copy::NOTE,
    text: "Fifteen gulls by the east pier. Meet at the boathouse at noon. Bring the field guide.",
    changed: &[0..7, 21..25, 57..61, 63..85],
};

pub static VERSIONS: [Version; 2] = [DISK_VERSION, EDITED_VERSION];

const ORIGINAL: Version = Version {
    label: copy::NAME,
    detail: "On disk · 09:40",
    changed: &[],
    ..DISK_VERSION
};
pub static OPENED_DISK_VERSIONS: [Version; 1] = [ORIGINAL];
pub static SAVED_COPY_VERSIONS: [Version; 2] = [
    ORIGINAL,
    Version {
        label: COPY_NAME,
        detail: "Saved copy",
        accessible_version: "Saved copy",
        changed: &[],
        ..EDITED_VERSION
    },
];
pub static REPLACED_DISK_VERSIONS: [Version; 1] = [Version {
    label: copy::NAME,
    detail: "Saved to the original file",
    accessible_version: "Saved to the original file",
    changed: &[],
    ..EDITED_VERSION
}];
