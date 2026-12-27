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

pub fn reset(name: &str, value: &str) -> String {
    format!("Reset {name} to {value}")
}
