use super::DeValue;

pub(super) trait Wire: Sized {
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
