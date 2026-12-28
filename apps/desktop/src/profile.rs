//! Desktop owns the per-user location. Run on the profile worker, never on
//! the input thread. A missing directory needs no creation until a change.
use pell_views::preferences::storage::{self, ReadError, StoredSettings};
use std::{env, io, path::PathBuf};

pub fn read() -> Result<StoredSettings, ReadError> {
    read_profile(directory())
}

fn directory() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = env::home_dir()?.join("Library/Application Support");
    #[cfg(windows)]
    let base = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".config")))?;
    Some(base.join("Pell"))
}

fn read_profile(directory: Option<PathBuf>) -> Result<StoredSettings, ReadError> {
    let dir = directory
        .filter(|dir| dir.is_absolute())
        .ok_or_else(|| ReadError::Unavailable(io::ErrorKind::InvalidInput.into()))?;
    // Reading defaults must not create anything. Do not follow a redirected
    // profile directory. Actions checks the file and retains its disk version.
    match dir.symlink_metadata() {
        Ok(meta) if !meta.is_dir() => {
            return Err(ReadError::Unavailable(io::ErrorKind::InvalidInput.into()));
        }
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(ReadError::Unavailable(error));
        }
        _ => {}
    }
    storage::read(&dir.join("settings.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::preferences::ThemeChoice;

    #[test]
    fn protected_and_invalid_profiles_are_not_missing_defaults() -> io::Result<()> {
        let dir = env::temp_dir()
            .canonicalize()?
            .join(format!("pell-profile-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let read = || read_profile(Some(dir.clone()));
        let path = dir.join("settings.toml");
        assert!(read().expect("missing").is_missing());
        assert!(!path.exists());
        std::fs::write(&path, "version = 1\ntheme = \"dark\"\n# preserve\n")?;
        let protected = read().expect("readable");
        assert_eq!(protected.settings().theme, ThemeChoice::Dark);
        assert!(protected.refusal().is_some());
        std::fs::write(&path, "invalid")?;
        let failed = read();
        assert!(matches!(failed, Err(ReadError::Invalid(_))));
        assert_eq!(std::fs::read_to_string(&path)?, "invalid");
        assert!(read_profile(None).is_err());
        assert!(read_profile(Some("relative".into())).is_err());
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)
    }
}
