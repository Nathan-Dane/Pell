//! Checked reads and changes of the settings file. These block on disk, so run
//! them off the input thread. The caller chooses the path, in an existing
//! dedicated per-user directory on a local disk with reliable file locks.
//! Reserve `<name>.lock` there. Network and synced folders are unsupported.
//!
//! Only a missing file may be created, and creating never replaces a file that
//! appeared in the meantime. Every other change replaces exactly the version
//! that was read, after storage checks its identity, bytes and permissions.
//! Settings writers hold a persistent empty sibling file locked across
//! the final version check and rename. Another program can still change the file between
//! the final check and the rename, so this is not an atomic compare-and-swap
//! against other writers.
pub use pell_settings::{
    AccentChoice, ContrastChoice, LineSpacing, RewriteRefusal, Settings, SettingsError,
    StatusCounts, SystemContrast, ThemeChoice, TransparencyChoice,
};
use pell_settings::{MAX_BYTES, SettingsDocument};
use pell_storage::save;
use std::{
    fmt,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

/// A settings file as it was read, with the evidence a change must still match.
#[derive(Clone, Debug)]
pub struct StoredSettings {
    path: PathBuf,
    document: SettingsDocument,
    /// `None` when the file was absent.
    disk: Option<save::Version>,
}

impl StoredSettings {
    /// The effective preferences. Unknown draft recovery values mean Off.
    pub fn settings(&self) -> Settings {
        self.document.settings()
    }

    /// Why changing this file would lose content, if it would.
    pub fn refusal(&self) -> Option<&RewriteRefusal> {
        self.document.refusal()
    }

    /// Whether no file existed when this was read.
    pub fn is_missing(&self) -> bool {
        self.disk.is_none()
    }
}

/// Why the settings file could not be read. A failed read pauses draft writes
/// and gives no permission to replace the settings file.
#[derive(Debug)]
pub enum ReadError {
    /// The file could not be read as a settings candidate. This includes an
    /// invalid path, a link, a protected or read-only file, a file longer than
    /// the settings limit and text that is not UTF-8.
    Unavailable(io::Error),
    /// The text is not a settings document this build accepts.
    Invalid(SettingsError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(error) => write!(f, "settings could not be read: {error}"),
            Self::Invalid(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

/// Why a change could not be confirmed.
#[derive(Debug)]
pub enum ChangeError {
    /// Saving would drop content this build cannot write back.
    Refused(RewriteRefusal),
    /// The file appeared, changed or was replaced since it was read.
    Stale,
    /// Another writer holds the settings lock. Reread before retrying.
    Busy,
    Io(io::Error),
}

impl From<io::Error> for ChangeError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            ErrorKind::AlreadyExists => Self::Stale,
            _ => Self::Io(error),
        }
    }
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Busy => f.write_str("settings are being saved by another writer"),
            Self::Stale => f.write_str("settings changed since they were read"),
            Self::Io(error) => write!(f, "settings could not be saved: {error}"),
        }
    }
}

impl std::error::Error for ChangeError {}

/// Read the settings file at an absolute path. Only a file that does not exist
/// reads as missing. Reads at most one byte more than the settings limit.
pub fn read(path: &Path) -> Result<StoredSettings, ReadError> {
    let disk = match save::probe_within(path, MAX_BYTES) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(StoredSettings {
                path: path.into(),
                document: SettingsDocument::missing(),
                disk: None,
            });
        }
        result => result.map_err(ReadError::Unavailable)?,
    };
    let document = SettingsDocument::parse(disk.text().as_bytes()).map_err(ReadError::Invalid)?;
    Ok(StoredSettings {
        path: path.into(),
        document,
        disk: Some(disk),
    })
}

/// Adapt a fresh checked read for the draft keeper. A missing file already
/// reads successfully. Wrap even a path lookup failure with kind `NotFound`
/// because the keeper would otherwise treat it as the build default.
pub fn draft_recovery(
    read: Result<StoredSettings, ReadError>,
) -> io::Result<crate::draft::Setting> {
    Ok(read.map_err(io::Error::other)?.settings().draft_recovery)
}

/// Save `settings` over the file exactly as `expected` read it.
pub fn change(
    expected: &StoredSettings,
    settings: Settings,
) -> Result<StoredSettings, ChangeError> {
    change_with(expected, settings, save::create)
}

fn change_with(
    expected: &StoredSettings,
    settings: Settings,
    create: impl FnOnce(&Path, &str) -> io::Result<save::Version>,
) -> Result<StoredSettings, ChangeError> {
    let text = expected
        .document
        .rewrite(settings)
        .map_err(ChangeError::Refused)?;
    let document = SettingsDocument::parse(text.as_bytes())
        .map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
    if document.refusal().is_some() || document.settings() != settings {
        return Err(io::Error::from(ErrorKind::InvalidData).into());
    }
    let path = expected.path.as_path();
    let written = match &expected.disk {
        // A file deleted since the read is stale too. It is not recreated.
        Some(version) => {
            use std::fs::TryLockError;
            save::replace_settings(path, version, &text).map_err(|error| match error {
                TryLockError::WouldBlock => ChangeError::Busy,
                TryLockError::Error(error) if error.kind() == ErrorKind::NotFound => {
                    ChangeError::Stale
                }
                TryLockError::Error(error) => error.into(),
            })?
        }
        // Defaults need no file, but the file must still be absent.
        None if settings == Settings::default() => {
            return match save::probe_within(path, MAX_BYTES) {
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(expected.clone()),
                Ok(_) => Err(ChangeError::Stale),
                Err(error) => Err(error.into()),
            };
        }
        None => create(path, &text)?,
    };
    Ok(StoredSettings {
        path: expected.path.clone(),
        document,
        disk: Some(written),
    })
}

/// Return every preference to its default under the same checks as [change].
/// A document that cannot be rewritten is refused, never replaced.
pub fn reset(expected: &StoredSettings) -> Result<StoredSettings, ChangeError> {
    change(expected, Settings::default())
}

#[test]
fn unsettled_settings_apply_but_unclear_writes_fail() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().canonicalize()?.join("settings.toml");
    let missing = read(&path).expect("missing");
    let next = Settings {
        contrast: ContrastChoice::AlwaysOn,
        ..Settings::default()
    };
    let unclear = change_with(&missing, next, |_, _| {
        Err(save::SaveError::Unclear(ErrorKind::TimedOut.into()).into())
    });
    assert!(matches!(unclear, Err(ChangeError::Io(e)) if e.kind() == ErrorKind::TimedOut));
    let applied = change_with(&missing, next, |path, text| {
        save::create(path, text)?;
        save::probe(path)
    })
    .expect("verified settings");
    assert!(!applied.disk.as_ref().expect("version").is_settled());
    assert_eq!(applied.settings(), next);
    assert_eq!(
        reset(&applied).expect("reset").settings(),
        Settings::default()
    );
    Ok(())
}
