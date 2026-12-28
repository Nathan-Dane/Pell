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
    use super::labels;
    match error {
        ChangeError::Stale => labels::STALE,
        ChangeError::Busy => labels::BUSY,
        ChangeError::Refused(_) => labels::READ_ONLY,
        ChangeError::Io(_) => labels::SAVE_FAILED,
    }
}
