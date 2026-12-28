//! Desktop owns the per-user location. Run on the profile worker, never on
//! the input thread. A missing directory needs no creation until a change.
use pell_views::preferences::{
    Settings,
    storage::{self, ChangeError, ReadError, StoredSettings},
};
use std::{env, io, path::PathBuf};

pub fn styles_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    let path = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("Pell Styles"));
    #[cfg(target_os = "macos")]
    let path = std::env::home_dir().map(|p| p.join("Library/Application Support/Pell Styles"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let path = std::env::home_dir().map(|p| p.join(".pell-styles"));
    path.filter(|p| p.is_absolute())
}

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
    storage::read(&dir.join("settings.toml"))
}

pub fn change(expected: &StoredSettings, values: Settings) -> Result<StoredSettings, ChangeError> {
    if expected.is_missing() && values != Settings::default() {
        let dir = directory().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        prepare_directory(&dir)?;
    }
    storage::change(expected, values)
}

// Reuse Storage's local-path and root-to-leaf checks before *each* mkdir.
// A replacement or competing creation must never become the new expectation.
fn prepare_directory(dir: &std::path::Path) -> Result<(), ChangeError> {
    let path = dir.join("settings.toml");
    let mut missing = Vec::new();
    let validate = || -> Result<(), ChangeError> {
        match storage::read(&path) {
            Ok(current) if current.is_missing() => {}
            Ok(_) | Err(ReadError::Invalid(_)) => return Err(ChangeError::Stale),
            Err(ReadError::Unavailable(error)) => return Err(error.into()),
        }
        Ok(())
    };
    validate()?;
    for ancestor in dir.ancestors() {
        match ancestor.symlink_metadata() {
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing.push(ancestor),
            Err(error) => return Err(error.into()),
        }
    }
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    for folder in missing.into_iter().rev() {
        validate()?;
        builder.create(folder)?;
    }
    Ok(())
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

    #[cfg(unix)]
    #[test]
    fn first_save_rejects_a_replaced_ancestor_before_creating_anything() -> io::Result<()> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = env::temp_dir()
            .canonicalize()?
            .join(format!("pell-private-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let parent = root.join("config");
        let dir = parent.join("Pell");
        let missing = read_profile(Some(dir.clone())).expect("missing");
        assert!(missing.is_missing() && !parent.exists());
        symlink(&root, &parent)?;
        assert!(read_profile(Some(dir.clone())).is_err());
        assert!(prepare_directory(&dir).is_err());
        assert!(!root.join("Pell").exists());
        std::fs::remove_file(&parent)?;
        prepare_directory(&dir).expect("private directory");
        assert_eq!(dir.metadata()?.permissions().mode() & 0o077, 0);
        let values = Settings {
            theme: ThemeChoice::Dark,
            ..Settings::default()
        };
        storage::change(&missing, values).expect("checked creation");
        assert_eq!(
            read_profile(Some(dir.clone())).expect("reload").settings(),
            values
        );
        assert!(matches!(prepare_directory(&dir), Err(ChangeError::Stale)));
        std::fs::remove_dir_all(root)
    }
}
