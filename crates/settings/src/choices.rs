use super::DeValue;

pub(super) trait Wire: Default {
    fn unknown() -> Self {
        Self::default()
    }

    fn read(value: &DeValue<'_>) -> Option<Self>;
    fn write(self, text: &mut String, key: &str);
}

impl Wire for bool {
    fn read(value: &DeValue<'_>) -> Option<Self> {
        match value {
            DeValue::Boolean(on) => Some(*on),
            _ => None,
        }
    }

    fn write(self, text: &mut String, key: &str) {
        text.push_str(&format!("{key} = {self}\n"));
    }
}

/// Only an unchosen preference follows the build default.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DraftRecovery {
    #[default]
    Default,
    On,
    Off,
}

impl DraftRecovery {
    pub fn enabled(self) -> bool {
        match self {
            Self::Default => !cfg!(debug_assertions),
            Self::On => true,
            Self::Off => false,
        }
    }
}

impl Wire for DraftRecovery {
    fn unknown() -> Self {
        Self::Off
    }

    fn read(value: &DeValue<'_>) -> Option<Self> {
        bool::read(value).map(|on| if on { Self::On } else { Self::Off })
    }

    fn write(self, text: &mut String, key: &str) {
        if self != Self::Default {
            self.enabled().write(text, key);
        }
    }
}

// One declaration supplies the variant set, stable identities and both wire
// directions. A new variant also requires a label in every exhaustive view.
macro_rules! choices {
    ($(#[$doc:meta])* $name:ident { $($(#[$attr:meta])* $variant:ident => $tag:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name {
            $($(#[$attr])* $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn id(self) -> &'static str {
                match self { $(Self::$variant => $tag),+ }
            }
        }

        impl Wire for $name {
            fn read(value: &DeValue<'_>) -> Option<Self> {
                let DeValue::String(name) = value else { return None };
                match name.as_ref() {
                    $($tag => Some(Self::$variant),)+
                    _ => None,
                }
            }

            fn write(self, text: &mut String, key: &str) {
                text.push_str(&format!("{key} = \"{}\"\n", self.id()));
            }
        }
    };
}

choices! {
    ThemeChoice {
        #[default] FollowSystem => "follow-system",
        Light => "light",
        Dark => "dark",
    }
}

choices! {
    AccentChoice {
        #[default] Lagoon => "lagoon",
        Ember => "ember",
        Rose => "rose",
        Fern => "fern",
        Nether => "nether",
    }
}

choices! {
    /// A saved preference can never weaken a system contrast request.
    ContrastChoice {
        /// Use increased contrast exactly when the system asks for it.
        #[default] FollowSystem => "follow-system",
        /// Use increased contrast regardless of the system reading.
        AlwaysOn => "always-on",
    }
}

choices! {
    TransparencyChoice {
        #[default] FollowSystem => "follow-system",
        AlwaysSolid => "always-solid",
    }
}

choices! {
    LineSpacing {
        Compact => "compact",
        #[default] Standard => "standard",
        Relaxed => "relaxed",
    }
}

choices! {
    StatusCounts {
        #[default] WordsAndCharacters => "words-and-characters",
        Words => "words",
        Hidden => "hidden",
    }
}

impl TransparencyChoice {
    /// Accessibility requests override the saved value for this drawing only.
    pub fn solid(self, system_reduced: bool, increased_contrast: bool) -> bool {
        self == Self::AlwaysSolid || system_reduced || increased_contrast
    }
}
