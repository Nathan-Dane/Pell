pub const APPEARANCE: &str = "Appearance";

pub const CONTRAST: &str = "Increased contrast";
pub const ALIASES: &[&str] = &["High contrast", "Borders", "Accessibility"];
pub const HELP: &str = "Use solid outlines and an opaque background. Pell always respects a system request for increased contrast.";
pub const FOLLOW: &str = "Follow system";
pub const ALWAYS: &str = "Always on";
pub const READ_ONLY: &str = "These settings can’t be safely changed.";
pub const UNSUPPORTED: &str = "This setting isn’t supported here.";

pub fn stepper_value(value: i32, unit: &str) -> String {
    if unit.is_empty() {
        value.to_string()
    } else {
        format!("{value} {unit}")
    }
}

pub fn select(name: &str, value: &str) -> String {
    format!("{name}, {value}")
}

pub fn reset(name: &str, value: &str) -> String {
    format!("Reset {name} to {value}")
}

pub const SEARCH: &str = "Search settings";
pub const CLEAR: &str = "Clear search";
pub const CLOSE: &str = "Close Settings";
pub const PAGE: &str = "Settings page";
pub const CHANGED_SHORT: &str = "Changed";
pub const CHANGED: &str = "Changed settings";
pub const RESULTS: &str = "Search results";
pub const NO_RESULTS: &str = "No matching settings.";
pub const DEFAULTS: &str = "All settings use their defaults.";
pub const RESET_ALL: &str = "Reset all";

pub const READING: &str = "Reading";
pub const FILES: &str = "Files";
pub const THEME: &str = "Theme";
pub const SYSTEM: &str = "System";
pub const LIGHT: &str = "Light";
pub const DARK: &str = "Dark";
pub const ACCENT: &str = "Accent colour";
pub const LAGOON: &str = "Lagoon";
pub const EMBER: &str = "Ember";
pub const ROSE: &str = "Rose";
pub const FERN: &str = "Fern";
pub const NETHER: &str = "Nether";
pub const TRANSPARENCY: &str = "Transparency";
pub const REDUCED: &str = "Reduced";
pub const TRANSPARENCY_HELP: &str =
    "Reduce transparency to make the window opaque. Increased contrast always makes it opaque.";
pub const FORCED_SOLID: &str = "Increased contrast reduces transparency.";
pub const LINE_SPACING: &str = "Line spacing";
pub const COMPACT: &str = "Compact";
pub const STANDARD: &str = "Standard";
pub const RELAXED: &str = "Relaxed";
pub const STATUS_COUNTS: &str = "Status bar counts";
pub const WORDS_AND_CHARACTERS: &str = "Words and characters";
pub const WORDS: &str = "Words";
pub const HIDDEN: &str = "Hidden";
pub const FOLDERS_FIRST: &str = "Folders first";
pub const FOLDERS_HELP: &str = "List folders before files in each folder.";
pub const OFF: &str = "Off";
pub const ON: &str = "On";
pub const PREVIEW: &str = "Preview";
pub const PREVIEW_TEXT: &str = "The sun rose over the hills.";
pub const PREVIEW_ENTRIES: [&str; 5] = ["Atlas.txt", "Drafts", "Hills.md", "Maps", "Routes.csv"];

pub fn preview_paragraph() -> String {
    format!(
        "{PREVIEW_TEXT} From the ridge we could see the last patches of mist lift from the river. We followed the old path down to the bridge and stopped to draw the bend in the road on our map."
    )
}

pub fn preview_counts(text: &str, characters: bool) -> String {
    let words = super::status::words(text.split_whitespace().count());
    if characters {
        format!(
            "{words} · {}",
            super::status::characters(text.chars().count())
        )
    } else {
        words
    }
}
pub const READ_FAILED: &str = "Couldn’t read settings. Using defaults.";
pub const READ_RETAINED: &str = "Couldn’t reload settings. Keeping your previous settings.";
pub const STARTUP_NOTICE: &str =
    "Couldn’t read settings. Using defaults. Open Settings and choose Reload.";
pub const RETAINED_NOTICE: &str =
    "Couldn’t reload settings. Keeping your previous settings. Open Settings and choose Reload.";
pub const PROTECTED_NOTICE: &str = "These settings can’t be safely changed. After repairing the file, open Settings and choose Reload.";
pub const STALE_NOTICE: &str =
    "Settings changed elsewhere. Open Settings and choose Reload before trying again.";
pub const BUSY_NOTICE: &str =
    "Settings are being saved elsewhere. Open Settings and choose Reload before trying again.";
pub const SAVE_NOTICE: &str =
    "Couldn’t save settings. Open Settings and choose Reload before trying again.";
pub const SAVE_FAILED: &str = "Couldn’t save settings. Your changes weren’t applied.";
pub const STALE: &str = "Settings changed elsewhere. Reload before trying again.";
pub const BUSY: &str = "Settings are being saved elsewhere. Reload before trying again.";
pub const RELOAD: &str = "Reload";
pub const CANCEL: &str = "Cancel";
pub const SETTINGS: &str = "Settings";
pub fn confirm_reset(count: usize) -> String {
    format!("Reset {count}?")
}

pub const SETTINGS_SHORTCUT: (&str, &str) = if cfg!(target_os = "macos") {
    ("⌘,", "Meta+,")
} else {
    ("Ctrl+,", "Control+,")
};
