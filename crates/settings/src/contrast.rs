/// The person's saved increased contrast choice.
///
/// There is deliberately no "always off" choice, so a saved value can never
/// weaken a system request for more contrast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContrastChoice {
    /// Use increased contrast exactly when the system asks for it.
    #[default]
    FollowSystem,
    /// Use increased contrast regardless of the system reading.
    AlwaysOn,
}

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

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "follow-system" => Some(Self::FollowSystem),
            "always-on" => Some(Self::AlwaysOn),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::FollowSystem => "follow-system",
            Self::AlwaysOn => "always-on",
        }
    }
}
