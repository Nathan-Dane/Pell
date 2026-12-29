#[cfg(unix)]
use super::Sibling;
use crate::save::{
    Coordination, SaveText, create, probe, replace, replace_settings, replace_with_writer,
    write_stage,
};
use std::fs::{self, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

fn held_lock(path: &Path) -> io::Result<super::Handle> {
    super::Handle::strict(fs::File::open(path)?)
}

#[test]
fn only_changed_settings_take_a_persistent_lock() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let sibling = dir.join("prefs.lock");
    let first = create(&path, "first")?;
    let second = replace(&path, &first, "second")?;
    replace_settings(&path, &second, "second")?;
    assert!(
        matches!(replace_settings(&path, &first, "third"), Err(TryLockError::Error(e)) if e.kind() == ErrorKind::AlreadyExists)
    );
    assert!(!sibling.try_exists()?);
    let third = replace_settings(&path, &second, "third")?;
    let original = held_lock(&sibling)?;
    replace_settings(&path, &third, "fourth")?;
    assert!(original.same(&held_lock(&sibling)?)?);
    assert_eq!(fs::metadata(sibling)?.len(), 0);
    assert_eq!(fs::read_dir(dir)?.count(), 2);
    Ok(())
}

#[test]
fn sibling_disappearing_before_reopen_is_unsupported() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let before = create(&path, "first")?;
    let sibling = dir.join("prefs.lock");
    fs::File::create_new(&sibling)?;
    let error = super::open(&sibling, &before.parent, || fs::remove_file(&sibling))
        .expect_err("the observed lock disappeared");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(!sibling.try_exists()?);
    assert_eq!(fs::read_to_string(path)?, "first");
    Ok(())
}

#[test]
fn foreign_entries_are_never_replaced() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let sibling = dir.join("prefs.lock");
    let before = create(&path, "first")?;
    let refuse = || {
        assert!(matches!(
            replace_settings(&path, &before, "second"),
            Err(TryLockError::Error(_))
        ));
    };
    fs::create_dir(&sibling)?;
    refuse();
    fs::remove_dir(&sibling)?;
    let target = dir.join("empty");
    fs::write(&target, "")?;
    fs::hard_link(&target, &sibling)?;
    refuse();
    assert!(held_lock(&target)?.same(&held_lock(&sibling)?)?);
    #[cfg(unix)]
    {
        fs::remove_file(&sibling)?;
        std::os::unix::fs::symlink(&target, &sibling)?;
        refuse();
        fs::remove_file(&target)?;
        refuse();
        assert_eq!(fs::read_link(&sibling)?, target);
        assert!(!target.try_exists()?);
    }
    assert_eq!(fs::read_to_string(path)?, "first");
    Ok(())
}

#[cfg(unix)]
#[test]
fn created_and_reopened_descriptors_close_on_exec() -> io::Result<()> {
    use rustix::io::{FdFlags, fcntl_getfd};
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let before = create(&path, "first")?;
    for _ in 0..2 {
        let held = Sibling::acquire(&path, &dir, &before.parent)?;
        assert!(fcntl_getfd(&held.file)?.contains(FdFlags::CLOEXEC));
    }
    Ok(())
}

#[test]
fn guard_against_sibling_changes_before_publication() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let before = create(&path, "first")?;
    let sibling = dir.join("prefs.lock");
    let result = replace_with_writer(
        &path,
        &before,
        SaveText::Flat("second"),
        Coordination::Settings,
        write_stage,
        |_| {
            #[cfg(unix)]
            {
                fs::remove_file(&sibling)?;
                fs::write(&sibling, "")?;
            }
            #[cfg(windows)]
            {
                assert!(fs::remove_file(&sibling).is_err());
                assert!(fs::rename(&sibling, dir.join("moved")).is_err());
            }
            Ok(())
        },
    );
    #[cfg(unix)]
    {
        assert!(
            matches!(result, Err(TryLockError::Error(e)) if e.kind() == ErrorKind::Unsupported)
        );
        assert_eq!(fs::read_to_string(path)?, "first");
    }
    #[cfg(windows)]
    assert_eq!(result?.text(), "second");
    assert_eq!(fs::read_dir(dir)?.count(), 2);
    Ok(())
}

const CHILD_DIR: &str = "PELL_SETTINGS_LOCK_TEST_DIR";

fn until(mut ready: impl FnMut() -> io::Result<bool>) -> io::Result<()> {
    let start = Instant::now();
    while !ready()? {
        if start.elapsed() >= Duration::from_secs(30) {
            return Err(ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
#[ignore = "spawned by the process tests with a temporary directory"]
fn holder() -> io::Result<()> {
    let dir = PathBuf::from(std::env::var_os(CHILD_DIR).expect("fixture"));
    let path = dir.join("prefs");
    let version = probe(&path)?;
    replace_with_writer(
        &path,
        &version,
        SaveText::Flat("child"),
        Coordination::Settings,
        write_stage,
        |_| {
            fs::File::create_new(dir.join("held"))?;
            until(|| dir.join("release").try_exists())
        },
    )?;
    Ok(())
}

struct Holder(Child);

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Holder {
    fn start(dir: &Path) -> io::Result<Self> {
        let mut child = Self(
            Command::new(std::env::current_exe()?)
                .args(["--ignored", "--exact", "save::lock::tests::holder"])
                .env(CHILD_DIR, dir)
                .spawn()?,
        );
        until(|| {
            if let Some(status) = child.0.try_wait()? {
                return Err(io::Error::other(format!("holder exited early: {status}")));
            }
            dir.join("held").try_exists()
        })?;
        Ok(child)
    }

    fn finish(&mut self, killed: bool) -> io::Result<()> {
        until(|| match self.0.try_wait()? {
            Some(status) if status.success() == killed => Err(io::Error::other(format!(
                "unexpected holder exit: {status}"
            ))),
            status => Ok(status.is_some()),
        })
    }
}

#[test]
fn another_process_is_busy_then_stale() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let before = create(&path, "first")?;
    let mut child = Holder::start(&dir)?;
    let count = fs::read_dir(&dir)?.count();
    assert!(matches!(
        replace_settings(&path, &before, "parent"),
        Err(TryLockError::WouldBlock)
    ));
    assert_eq!(fs::read_dir(&dir)?.count(), count);
    assert_eq!(fs::read_to_string(&path)?, "first");
    fs::File::create_new(dir.join("release"))?;
    child.finish(false)?;
    assert!(
        matches!(replace_settings(&path, &before, "parent"), Err(TryLockError::Error(e)) if e.kind() == ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read_to_string(&path)?, "child");
    replace_settings(&path, &probe(&path)?, "parent")?;
    Ok(())
}

#[test]
fn killed_process_releases_lock_without_publishing() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let path = dir.join("prefs");
    let before = create(&path, "first")?;
    let mut child = Holder::start(&dir)?;
    let sibling = dir.join("prefs.lock");
    let held = held_lock(&sibling)?;
    child.0.kill()?;
    child.finish(true)?;
    assert_eq!(fs::read_to_string(&path)?, "first");
    // Windows may release byte-range locks after process termination.
    until(|| match replace_settings(&path, &before, "parent") {
        Ok(_) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(error)) => Err(error),
    })?;
    assert!(held.same(&held_lock(&sibling)?)?);
    assert_eq!(fs::read_to_string(path)?, "parent");
    Ok(())
}
