use super::{ContrastChoice, DeValue, RewriteRefusal};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    FollowSystem,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransparencyChoice {
    #[default]
    FollowSystem,
    AlwaysSolid,
}

impl TransparencyChoice {
    /// Accessibility requests override the saved value for this drawing only.
    pub fn solid(self, system_reduced: bool, increased_contrast: bool) -> bool {
        self == Self::AlwaysSolid || system_reduced || increased_contrast
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineSpacing {
    Compact,
    #[default]
    Standard,
    Relaxed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StatusCounts {
    #[default]
    WordsAndCharacters,
    Words,
    Hidden,
}

pub(super) const THEMES: &[(ThemeChoice, &str)] = &[
    (ThemeChoice::FollowSystem, "follow-system"),
    (ThemeChoice::Light, "light"),
    (ThemeChoice::Dark, "dark"),
];
pub(super) const CONTRASTS: &[(ContrastChoice, &str)] = &[
    (ContrastChoice::FollowSystem, "follow-system"),
    (ContrastChoice::AlwaysOn, "always-on"),
];
pub(super) const TRANSPARENCIES: &[(TransparencyChoice, &str)] = &[
    (TransparencyChoice::FollowSystem, "follow-system"),
    (TransparencyChoice::AlwaysSolid, "always-solid"),
];
pub(super) const SPACINGS: &[(LineSpacing, &str)] = &[
    (LineSpacing::Compact, "compact"),
    (LineSpacing::Standard, "standard"),
    (LineSpacing::Relaxed, "relaxed"),
];
pub(super) const COUNTS: &[(StatusCounts, &str)] = &[
    (StatusCounts::WordsAndCharacters, "words-and-characters"),
    (StatusCounts::Words, "words"),
    (StatusCounts::Hidden, "hidden"),
];

pub(super) fn decode<T: Copy>(
    value: &DeValue<'_>,
    output: &mut T,
    choices: &[(T, &str)],
    key: &'static str,
) -> Option<RewriteRefusal> {
    if let DeValue::String(name) = value
        && let Some((choice, _)) = choices.iter().find(|(_, id)| *id == name.as_ref())
    {
        *output = *choice;
        None
    } else {
        Some(RewriteRefusal::UnknownValue(key))
    }
}

pub(super) fn encode<T: Default + Eq>(
    text: &mut String,
    key: &str,
    value: T,
    choices: &[(T, &str)],
) {
    if value != T::default() {
        let (_, name) = choices
            .iter()
            .find(|(choice, _)| *choice == value)
            .expect("every choice has a stored name");
        text.push_str(&format!("{key} = \"{name}\"\n"));
    }
}
