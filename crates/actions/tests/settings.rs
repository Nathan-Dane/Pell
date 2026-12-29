use pell_actions::draft::Setting;
use pell_actions::settings::{
    self, ChangeError, ContrastChoice, ReadError, RewriteRefusal, Settings, SettingsError,
};
use pell_settings::MAX_BYTES;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Barrier,
        atomic::{AtomicU32, Ordering},
    },
    thread,
};

const ALWAYS_ON: Settings = Settings {
    contrast: ContrastChoice::AlwaysOn,
    theme: pell_settings::ThemeChoice::FollowSystem,
    accent: pell_settings::AccentChoice::Lagoon,
    transparency: pell_settings::TransparencyChoice::FollowSystem,
    line_spacing: pell_settings::LineSpacing::Standard,
    status_counts: pell_settings::StatusCounts::WordsAndCharacters,
    folders_first: false,
    draft_recovery: Setting::Default,
};
const ALWAYS_ON_TEXT: &str = "version = 1\ncontrast = \"always-on\"\n";

/// A fresh folder that removes itself. Nothing here touches real settings.
struct Folder(PathBuf);

impl Folder {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "pell-settings-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().canonicalize()?.join(name);
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn file(&self) -> PathBuf {
        self.0.join("settings.toml")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unavailable(path: &Path) -> io::ErrorKind {
    match settings::read(path) {
        Err(ReadError::Unavailable(error)) => error.kind(),
        other => panic!("expected an unavailable file, got {other:?}"),
    }
}

#[test]
fn missing_file_reads_as_defaults_and_is_created_once() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    let missing = settings::read(&path).expect("missing reads");
    assert!(missing.is_missing());
    assert_eq!(missing.settings(), Settings::default());

    // Reset and default changes need no file.
    assert!(settings::reset(&missing).expect("reset").is_missing());
    assert!(!path.exists());
    assert_eq!(fs::read_dir(&folder.0)?.count(), 0);

    let saved = settings::change(&missing, ALWAYS_ON).expect("create");
    assert!(!saved.is_missing());
    assert_eq!(fs::read_dir(&folder.0)?.count(), 1);
    assert_eq!(saved.settings(), ALWAYS_ON);
    assert_eq!(fs::read_to_string(&path)?, ALWAYS_ON_TEXT);
    assert_eq!(settings::read(&path).expect("reread").settings(), ALWAYS_ON);

    // The missing read is now stale, even for defaults.
    for change in [
        settings::change(&missing, ALWAYS_ON),
        settings::reset(&missing),
    ] {
        assert!(matches!(change, Err(ChangeError::Stale)));
    }
    assert_eq!(fs::read_to_string(&path)?, ALWAYS_ON_TEXT);
    Ok(())
}

#[test]
fn change_and_reset_replace_the_version_that_was_read() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    fs::write(&path, "version = 1\n")?;
    let read = settings::read(&path).expect("read");
    let changed = settings::change(&read, ALWAYS_ON).expect("change");
    assert_eq!(fs::read_to_string(&path)?, ALWAYS_ON_TEXT);
    let unchanged = settings::change(&changed, ALWAYS_ON).expect("unchanged");
    let reset = settings::reset(&unchanged).expect("reset");
    assert_eq!(reset.settings(), Settings::default());
    assert_eq!(fs::read_to_string(&path)?, "version = 1\n");
    assert!(matches!(
        settings::change(&changed, Settings::default()),
        Err(ChangeError::Stale)
    ));
    Ok(())
}

#[test]
fn overlapping_changes_publish_exactly_one() -> io::Result<()> {
    for existing in [true, false] {
        let folder = Folder::new()?;
        let path = folder.file();
        if existing {
            fs::write(&path, "version = 1\n")?;
        }
        let read = settings::read(&path).expect("read");
        let start = Barrier::new(2);
        let results: Vec<_> = thread::scope(|scope| {
            let workers: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        settings::change(&read, ALWAYS_ON)
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("worker"))
                .collect()
        });
        let saved = results.iter().filter(|result| result.is_ok()).count();
        let stale = results
            .iter()
            .filter(|result| matches!(result, Err(ChangeError::Stale)))
            .count();
        assert_eq!((saved, stale), (1, 1), "existing {existing}");
        assert_eq!(fs::read_to_string(&path)?, ALWAYS_ON_TEXT);
        assert_eq!(
            fs::read_dir(&folder.0)?.count(),
            1 + usize::from(existing),
            "no staged leftovers"
        );
    }
    Ok(())
}

#[test]
fn documents_that_cannot_be_rewritten_stay_untouched() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    for (text, refusal) in [
        ("version = 1 # mine\n", RewriteRefusal::Comments),
        ("version = 2\n", RewriteRefusal::NewerVersion(2)),
        (
            "version=1\naccent='future'\n",
            RewriteRefusal::UnknownValue("accent"),
        ),
        (
            "version=1\ndraft_recovery='unknown'\n",
            RewriteRefusal::UnknownValue("draft_recovery"),
        ),
        (
            "version = 1\nfont = \"x\"\n",
            RewriteRefusal::UnknownKey("font".into()),
        ),
        (
            "version = 1\ncontrast = \"loud\"\n",
            RewriteRefusal::UnknownValue("contrast"),
        ),
    ] {
        fs::write(&path, text)?;
        let read = settings::read(&path).expect("readable");
        assert_eq!(read.refusal(), Some(&refusal));
        for change in [settings::change(&read, ALWAYS_ON), settings::reset(&read)] {
            assert!(
                matches!(&change, Err(ChangeError::Refused(found)) if *found == refusal),
                "{text:?}: {change:?}"
            );
        }
        assert_eq!(fs::read_to_string(&path)?, text);
        assert_eq!(fs::read_dir(&folder.0)?.count(), 1);
    }
    Ok(())
}

#[test]
fn unreadable_documents_are_never_treated_as_missing() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    for (bytes, error) in [
        (&b"version = \n"[..], None),
        (b"version=1\ndraft_recovery=\n", None),
        (
            b"version=1\ndraft_recovery=true\ndraft_recovery=false\n",
            None,
        ),
        (
            b"contrast = \"always-on\"\n",
            Some(SettingsError::MissingVersion),
        ),
        (b"version = 0\n", Some(SettingsError::InvalidVersion)),
    ] {
        fs::write(&path, bytes)?;
        match settings::read(&path) {
            Err(ReadError::Invalid(found)) => {
                if let Some(error) = error {
                    assert_eq!(found, error);
                }
            }
            other => panic!("{bytes:?}: {other:?}"),
        }
        assert_eq!(fs::read(&path)?, bytes);
    }
    for bytes in [&b"version = 1\n\xff\n"[..], b"version = 1\n\0\n"] {
        fs::write(&path, bytes)?;
        assert_eq!(unavailable(&path), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&path)?, bytes);
    }

    // A missing read cannot create over a file that appeared and is malformed.
    fs::remove_file(&path)?;
    let missing = settings::read(&path).expect("missing");
    fs::write(&path, "version = \n")?;
    for change in [
        settings::change(&missing, ALWAYS_ON),
        settings::reset(&missing),
    ] {
        assert!(matches!(change, Err(ChangeError::Stale)), "{change:?}");
    }
    assert_eq!(fs::read_to_string(&path)?, "version = \n");
    Ok(())
}

#[test]
fn reads_stop_at_the_settings_limit() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    let header = "version = 1\n";
    let full = format!("{header}{}", "\n".repeat(MAX_BYTES - header.len()));
    fs::write(&path, &full)?;
    let read = settings::read(&path).expect("exactly at the limit");
    assert_eq!(read.settings(), Settings::default());

    let over = format!("{full}\n");
    fs::write(&path, &over)?;
    assert_eq!(unavailable(&path), io::ErrorKind::InvalidData);
    assert!(matches!(
        settings::change(&read, ALWAYS_ON),
        Err(ChangeError::Stale)
    ));
    assert_eq!(fs::read_to_string(&path)?, over);
    Ok(())
}

#[test]
fn external_changes_and_replacements_are_stale() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    fs::write(&path, "version = 1\n")?;
    let read = settings::read(&path).expect("read");

    fs::write(&path, "version = 1\n\n")?;
    assert!(matches!(
        settings::change(&read, ALWAYS_ON),
        Err(ChangeError::Stale)
    ));
    assert_eq!(fs::read_to_string(&path)?, "version = 1\n\n");

    // Same bytes in a different file.
    let read = settings::read(&path).expect("read");
    let other = folder.0.join("other.toml");
    fs::write(&other, "version = 1\n\n")?;
    fs::rename(&other, &path)?;
    assert!(matches!(settings::reset(&read), Err(ChangeError::Stale)));
    assert_eq!(fs::read_to_string(&path)?, "version = 1\n\n");

    fs::remove_file(&path)?;
    assert!(matches!(
        settings::change(&read, ALWAYS_ON),
        Err(ChangeError::Stale)
    ));
    assert!(!path.exists());
    Ok(())
}

#[test]
fn invalid_paths_are_refused() {
    for path in ["settings.toml", "/tmp/../settings.toml", "/"] {
        assert_eq!(
            unavailable(Path::new(path)),
            io::ErrorKind::InvalidInput,
            "{path}"
        );
    }
}

#[test]
fn a_missing_folder_reads_as_missing_but_is_never_created() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.0.join("absent").join("settings.toml");
    let missing = settings::read(&path).expect("missing");
    assert!(missing.is_missing());
    assert!(matches!(
        settings::change(&missing, ALWAYS_ON),
        Err(ChangeError::Io(error)) if error.kind() == io::ErrorKind::NotFound
    ));
    assert!(!folder.0.join("absent").exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_and_protected_targets_are_refused_untouched() -> io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let folder = Folder::new()?;
    let path = folder.file();
    let real = folder.0.join("real.toml");
    fs::write(&real, "version = 1\n")?;

    // A link, including a dangling one, is neither readable nor missing.
    symlink(&real, &path)?;
    assert_eq!(unavailable(&path), io::ErrorKind::Unsupported);
    fs::remove_file(&path)?;
    symlink(folder.0.join("nowhere.toml"), &path)?;
    assert_eq!(unavailable(&path), io::ErrorKind::Unsupported);
    fs::remove_file(&path)?;

    // A linked folder.
    let linked = folder.0.join("linked");
    symlink(&folder.0, &linked)?;
    assert_eq!(
        unavailable(&linked.join("real.toml")),
        io::ErrorKind::Unsupported
    );

    // A second name for the same file.
    fs::hard_link(&real, &path)?;
    assert_eq!(unavailable(&path), io::ErrorKind::Unsupported);
    fs::remove_file(&path)?;

    // A read-only file.
    fs::write(&path, "version = 1\n")?;
    let read = settings::read(&path).expect("writable");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444))?;
    assert_eq!(unavailable(&path), io::ErrorKind::PermissionDenied);
    assert!(settings::change(&read, ALWAYS_ON).is_err());
    assert_eq!(fs::read_to_string(&path)?, "version = 1\n");
    assert_eq!(fs::read_to_string(&real)?, "version = 1\n");
    Ok(())
}

#[test]
fn contention_only_blocks_real_replacements() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    fs::write(&path, ALWAYS_ON_TEXT)?;
    let read = settings::read(&path).expect("read");
    let sibling = folder.0.join("settings.toml.lock");
    let lock = fs::File::create_new(&sibling)?;
    lock.try_lock()?;
    settings::change(&read, ALWAYS_ON).expect("unchanged");
    assert!(matches!(settings::reset(&read), Err(ChangeError::Busy)));
    assert_eq!(fs::read_to_string(&path)?, ALWAYS_ON_TEXT);
    lock.unlock()?;
    let fresh = settings::read(&path).expect("reread after contention");
    settings::reset(&fresh).expect("released");
    assert_eq!(fs::metadata(sibling)?.len(), 0);
    assert!(matches!(
        ChangeError::from(io::Error::from(io::ErrorKind::WouldBlock)),
        ChangeError::Io(_)
    ));
    Ok(())
}

#[test]
fn foreign_lock_contents_are_preserved() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    fs::write(&path, ALWAYS_ON_TEXT)?;
    let read = settings::read(&path).expect("read");
    let sibling = folder.0.join("settings.toml.lock");
    fs::write(&sibling, "unrelated")?;
    assert!(
        matches!(settings::reset(&read), Err(ChangeError::Io(error)) if error.kind() == io::ErrorKind::Unsupported)
    );
    assert_eq!(fs::read_to_string(sibling)?, "unrelated");
    assert_eq!(fs::read_to_string(path)?, ALWAYS_ON_TEXT);
    Ok(())
}

#[test]
fn checked_changes_preserve_siblings_and_require_a_new_read_after_conflict() -> io::Result<()> {
    use settings::{AccentChoice, LineSpacing, StatusCounts, ThemeChoice, TransparencyChoice};
    let folder = Folder::new()?;
    let path = folder.file();
    let initial = settings::read(&path).expect("missing");
    let values = Settings {
        theme: ThemeChoice::Dark,
        line_spacing: LineSpacing::Relaxed,
        status_counts: StatusCounts::Words,
        transparency: TransparencyChoice::AlwaysSolid,
        folders_first: true,
        draft_recovery: Setting::Off,
        ..ALWAYS_ON
    };
    let written = settings::change(&initial, values).expect("create");
    let expected = settings::read(&path).expect("read");
    assert_eq!(expected.settings(), values);
    let accented = Settings {
        accent: AccentChoice::Nether,
        ..values
    };
    let written = settings::change(&written, accented).expect("change accent");
    assert_eq!(settings::read(&path).expect("restart").settings(), accented);
    let next = Settings {
        theme: ThemeChoice::Light,
        ..accented
    };
    settings::change(&written, next).expect("replace");
    assert!(matches!(
        settings::change(&expected, Settings::default()),
        Err(ChangeError::Stale)
    ));
    assert_eq!(settings::read(&path).expect("reread").settings(), next);
    let protected = "version = 1\ntheme = 'dark'\nstatus_counts = 'all'\n";
    fs::write(&path, protected)?;
    let read = settings::read(&path).expect("protected");
    assert_eq!(read.settings().theme, ThemeChoice::Dark);
    assert!(matches!(
        settings::change(&read, next),
        Err(ChangeError::Refused(RewriteRefusal::UnknownValue(
            "status_counts"
        )))
    ));
    assert_eq!(fs::read_to_string(path)?, protected);
    Ok(())
}

#[test]
fn recovery_survives_unrelated_changes_and_failed_writes() -> io::Result<()> {
    let folder = Folder::new()?;
    let path = folder.file();
    let missing = settings::read(&path).expect("missing");
    assert_eq!(missing.settings().draft_recovery, Setting::Default);
    let off = Settings {
        draft_recovery: Setting::Off,
        ..Settings::default()
    };
    let saved = settings::change(&missing, off).expect("opt out");
    let next = Settings {
        folders_first: true,
        ..saved.settings()
    };
    settings::change(&saved, next).expect("change sibling");
    let bytes = fs::read(&path)?;
    assert!(matches!(settings::reset(&saved), Err(ChangeError::Stale)));
    assert_eq!(fs::read(&path)?, bytes);

    let current = settings::read(&path).expect("reread");
    assert_eq!(current.settings(), next);
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(folder.0.join("settings.toml.lock"))?;
    lock.try_lock()?;
    let on = Settings {
        draft_recovery: Setting::On,
        ..next
    };
    assert!(matches!(
        settings::change(&current, on),
        Err(ChangeError::Busy)
    ));
    assert_eq!(fs::read(&path)?, bytes);
    lock.unlock()?;

    let fresh = settings::read(&path).expect("after failed save");
    assert_eq!(fresh.settings().draft_recovery, Setting::Off);
    let reset = settings::reset(&fresh).expect("reset stored settings");
    assert_eq!(reset.settings().draft_recovery, Setting::Default);
    assert_eq!(fs::read_to_string(path)?, "version = 1\n");
    Ok(())
}
