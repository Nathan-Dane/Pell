pub const APPEARANCE: &str = "Appearance";
pub const ACCESSIBILITY: &str = "Accessibility";
pub const CONTRAST: &str = "Increased contrast";
pub const ALIASES: &[&str] = &["High contrast", "Borders", "Transparency"];
pub const HELP: &str = "Use solid outlines and an opaque background. Pell always respects a system request for increased contrast.";
pub const FOLLOW: &str = "Follow system";
pub const ALWAYS: &str = "Always on";
pub const READ_ONLY: &str = "These settings can’t be safely changed.";
pub const UNSUPPORTED: &str = "This setting isn’t supported here.";

pub fn select(name: &str, value: &str) -> String {
    format!("{name}, {value}")
}

pub fn help(name: &str) -> String {
    format!("Help for {name}")
}

pub fn reset(name: &str, value: &str) -> String {
    format!("Reset {name} to {value}")
}

pub const SEARCH: &str = "Search settings";
pub const CLEAR: &str = "Clear search";
pub const CLOSE: &str = "Close Settings";
pub const PAGE: &str = "Settings page";
pub const CHANGED: &str = "Changed settings";
pub const RESULTS: &str = "Search results";
pub const NO_RESULTS: &str = "No matching settings.";
pub const DEFAULTS: &str = "All settings use their defaults.";
pub const RESET_ALL: &str = "Reset all";
