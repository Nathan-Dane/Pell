use super::ContrastChoice;

/// What the platform reports for its own increased contrast setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemContrast {
    Increased,
    Standard,
    /// The platform offers no reading, so only the saved choice can turn it on.
    Unavailable,
}

impl ContrastChoice {
    /// Whether Pell draws with increased contrast for this system reading.
    pub fn increased(self, system: SystemContrast) -> bool {
        self == Self::AlwaysOn || system == SystemContrast::Increased
    }
}
