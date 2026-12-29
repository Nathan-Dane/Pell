//! Run these blocking operations on a background worker. Keep the exact
//! snapshot for each proposal. On Busy or Stale, explicitly read again and
//! require a fresh proposal. Never retry a change against a newer snapshot.
use super::Settings;
use pell_actions::settings;
pub use settings::{ChangeError, ReadError, RewriteRefusal, SettingsError, StoredSettings};
use std::path::Path;

pub fn read(path: &Path) -> Result<StoredSettings, ReadError> {
    settings::read(path)
}

pub fn change(
    expected: &StoredSettings,
    proposal: Settings,
) -> Result<StoredSettings, ChangeError> {
    settings::change(expected, proposal)
}

/// Recoverable publication conflicts always require an explicit reread.
pub fn failure_label(error: &ChangeError) -> &'static str {
    ProfileIssue::change(error).message()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileIssue {
    Startup,
    Retained,
    Protected,
    Stale,
    Busy,
    Save,
}

impl ProfileIssue {
    pub fn change(error: &ChangeError) -> Self {
        match error {
            ChangeError::Stale => Self::Stale,
            ChangeError::Busy => Self::Busy,
            ChangeError::Refused(_) => Self::Protected,
            ChangeError::Io(_) => Self::Save,
        }
    }

    pub fn message(self) -> &'static str {
        use super::labels;
        match self {
            Self::Startup => labels::READ_FAILED,
            Self::Retained => labels::READ_RETAINED,
            Self::Protected => labels::READ_ONLY,
            Self::Stale => labels::STALE,
            Self::Busy => labels::BUSY,
            Self::Save => labels::SAVE_FAILED,
        }
    }

    pub fn notice(self) -> &'static str {
        use super::labels;
        match self {
            Self::Startup => labels::STARTUP_NOTICE,
            Self::Retained => labels::RETAINED_NOTICE,
            Self::Protected => labels::PROTECTED_NOTICE,
            Self::Stale => labels::STALE_NOTICE,
            Self::Busy => labels::BUSY_NOTICE,
            Self::Save => labels::SAVE_NOTICE,
        }
    }
}
