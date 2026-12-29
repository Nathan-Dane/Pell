//! Preference schemas, shortcut bindings and migrations.
//!
//! Settings are stored as a sparse, versioned TOML document holding only
//! values a person deliberately chose. A missing value inherits the built-in
//! default. This crate reads and writes text only. Callers own file access.

mod choices;
mod contrast;
use choices::Wire;
pub use choices::{
    AccentChoice, ContrastChoice, DraftRecovery, LineSpacing, StatusCounts, ThemeChoice,
    TransparencyChoice,
};

use std::fmt;
use std::ops::Range;

use toml::de::{DeTable, DeValue};

pub use contrast::SystemContrast;

/// The schema version this build reads and writes.
pub const VERSION: u64 = 1;

/// Largest settings document accepted. The limit is checked before parsing,
/// because the parser holds the whole document in memory.
pub const MAX_BYTES: usize = 64 * 1024;

const VERSION_KEY: &str = "version";

// Keep the wire order and key names independent of presentation and copy.
// The public keys mirror the fields so consumers need no second string table.
macro_rules! schema {
    ($($field:ident: $ty:ty => $key:literal),+ $(,)?) => {
        /// Every preference this build understands. Defaults are not written.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct Settings {
            $(pub $field: $ty),+
        }

        pub struct Keys {
            $(pub $field: &'static str),+
        }

        impl Settings {
            pub const KEYS: Keys = Keys { $($field: $key),+ };

            fn decode(&mut self, key: &str, value: &DeValue<'_>) -> Result<(), RewriteRefusal> {
                match key {
                    $($key => {
                        let Some(decoded) = <$ty>::read(value) else {
                            self.$field = <$ty>::unknown();
                            return Err(RewriteRefusal::UnknownValue($key));
                        };
                        self.$field = decoded;
                    },)+
                    other => return Err(RewriteRefusal::UnknownKey(other.to_owned())),
                }
                Ok(())
            }

            fn encode(self, text: &mut String) {
                let defaults = Self::default();
                $(if self.$field != defaults.$field {
                    self.$field.write(text, $key);
                })+
            }
        }
    };
}

schema! {
    theme: ThemeChoice => "theme",
    accent: AccentChoice => "accent",
    contrast: ContrastChoice => "contrast",
    transparency: TransparencyChoice => "transparency",
    line_spacing: LineSpacing => "line_spacing",
    status_counts: StatusCounts => "status_counts",
    folders_first: bool => "folders_first",
    draft_recovery: DraftRecovery => "draft_recovery",
}

/// A settings document that was read successfully, with what this build may
/// safely do when saving over it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsDocument {
    settings: Settings,
    refusal: Option<RewriteRefusal>,
}

impl SettingsDocument {
    /// The state when no settings file exists: built-in defaults, safe to write.
    ///
    /// Never use this to replace a file that [`SettingsDocument::parse`]
    /// refused, because that would discard content this build cannot read.
    pub fn missing() -> Self {
        Self {
            settings: Settings::default(),
            refusal: None,
        }
    }

    /// Reads a settings file.
    ///
    /// Malformed, duplicate-key, oversized or unversioned documents are
    /// refused as a whole. Within an accepted document, an unknown value acts
    /// as its default except for draft recovery, which turns off. Unknown keys
    /// are ignored. Unknown keys or values, a newer schema or comments
    /// prevent rewriting the document.
    pub fn parse(bytes: &[u8]) -> Result<Self, SettingsError> {
        if bytes.len() > MAX_BYTES {
            return Err(SettingsError::TooLarge { len: bytes.len() });
        }
        let text = std::str::from_utf8(bytes).map_err(|_| SettingsError::NotUtf8)?;
        let table = DeTable::parse(text)
            .map_err(|error| SettingsError::Malformed {
                message: error.message().to_owned(),
                span: error.span(),
            })?
            .into_inner();

        let version = match table.get(VERSION_KEY).map(|value| value.get_ref()) {
            None => return Err(SettingsError::MissingVersion),
            Some(DeValue::Integer(integer)) => {
                u64::from_str_radix(integer.as_str(), integer.radix())
                    .ok()
                    .filter(|version| *version > 0)
                    .ok_or(SettingsError::InvalidVersion)?
            }
            Some(_) => return Err(SettingsError::InvalidVersion),
        };

        let mut document = Self::missing();
        if version > VERSION {
            document.refuse(RewriteRefusal::NewerVersion(version));
        }
        for (key, value) in &table {
            let key = &**key.get_ref();
            if key != VERSION_KEY
                && let Err(reason) = document.settings.decode(key, value.get_ref())
            {
                document.refuse(reason);
            }
        }
        // No accepted key, number, boolean or choice name can contain '#'.
        // Revisit this check before accepting free text.
        if text.contains('#') {
            document.refuse(RewriteRefusal::Comments);
        }
        Ok(document)
    }

    /// The effective preferences. Unknown draft recovery values read as Off.
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Why saving over this document would lose content, if it would.
    pub fn refusal(&self) -> Option<&RewriteRefusal> {
        self.refusal.as_ref()
    }

    /// Encodes `settings` to replace this document, writing only values that
    /// differ from the defaults. Refuses when the document holds content this
    /// build would drop.
    pub fn rewrite(&self, settings: Settings) -> Result<String, RewriteRefusal> {
        if let Some(refusal) = &self.refusal {
            return Err(refusal.clone());
        }
        let mut text = format!("{VERSION_KEY} = {VERSION}\n");
        settings.encode(&mut text);
        Ok(text)
    }

    // The first refusal is kept. A newer schema is reported first because it
    // explains any unknown keys, and comments last because they are only
    // detected reliably in an otherwise rewritable document.
    fn refuse(&mut self, refusal: RewriteRefusal) {
        self.refusal.get_or_insert(refusal);
    }
}

/// Why a settings file could not be read. Callers must pause draft
/// writes and must not overwrite the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsError {
    TooLarge {
        len: usize,
    },
    NotUtf8,
    /// Invalid TOML, including duplicate keys.
    Malformed {
        message: String,
        span: Option<Range<usize>>,
    },
    MissingVersion,
    /// The version is not a positive integer.
    InvalidVersion,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { len } => {
                write!(
                    f,
                    "settings are {len} bytes, more than the {MAX_BYTES} byte limit"
                )
            }
            Self::NotUtf8 => f.write_str("settings are not UTF-8 text"),
            Self::Malformed { message, .. } => write!(f, "settings are not valid TOML: {message}"),
            Self::MissingVersion => f.write_str("settings have no version"),
            Self::InvalidVersion => f.write_str("settings version is not a positive integer"),
        }
    }
}

impl std::error::Error for SettingsError {}

/// Content an accepted document holds that this build cannot write back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RewriteRefusal {
    NewerVersion(u64),
    UnknownKey(String),
    UnknownValue(&'static str),
    /// The document holds comments, which rewriting would drop.
    Comments,
}

impl fmt::Display for RewriteRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NewerVersion(version) => {
                write!(f, "settings were saved by a newer Pell, version {version}")
            }
            Self::UnknownKey(key) => write!(f, "settings contain an unknown setting {key:?}"),
            Self::UnknownValue(key) => write!(f, "settings contain an unknown value for {key:?}"),
            Self::Comments => f.write_str("settings contain comments that saving would remove"),
        }
    }
}

impl std::error::Error for RewriteRefusal {}
