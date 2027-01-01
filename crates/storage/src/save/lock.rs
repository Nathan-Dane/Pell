use super::{Handle, check_file, check_parent};
use std::fs::{File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) struct Document {
    _held: Handle,
}

#[cfg(windows)]
impl Document {
    pub(super) fn acquire(original: Handle, expected: &super::Version) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_DELETE: u32 = 1 | 4;

        // Our own writable capture would prevent denying write sharing.
        // The final full check catches edits made across this reopen.
        drop(original);
        let path = &expected.path;
        #[cfg(test)]
        if let Some(change) = super::tests::BEFORE_HOLD.take() {
            change(path)?;
        }
        check_parent(super::parent_path(path)?, &expected.parent)?;
        super::regular(&std::fs::symlink_metadata(path)?).map_err(super::changed_kind)?;
        // OpenOptions creates a non-inheritable handle. Share delete so
        // our own rename can replace the original while we still hold it.
        let file = super::no_follow_options()
            .write(true)
            .share_mode(SHARE_READ_DELETE)
            .open(path)?;
        let held = Handle::from_file(file)?;
        if !held.same(&expected.file)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        Ok(Self { _held: held })
    }
}

/// Keep the writable capture alive until the replacement has settled.
#[cfg(not(windows))]
pub(super) struct Document(Handle);

#[cfg(not(windows))]
impl Document {
    pub(super) fn acquire(original: Handle) -> io::Result<Option<Self>> {
        let volume = document_volume(original.as_file());
        Self::acquire_with(original, volume, File::try_lock)
    }

    fn acquire_with(
        original: Handle,
        volume: io::Result<bool>,
        try_lock: impl FnOnce(&File) -> Result<(), TryLockError>,
    ) -> io::Result<Option<Self>> {
        if !matches!(volume, Ok(true)) {
            return Ok(None);
        }
        match try_lock(original.as_file()) {
            Ok(()) => Ok(Some(Self(original))),
            Err(TryLockError::WouldBlock) => Err(ErrorKind::ResourceBusy.into()),
            Err(TryLockError::Error(error)) if error.kind() == ErrorKind::Unsupported => Ok(None),
            #[cfg(unix)]
            Err(TryLockError::Error(error))
                if error.raw_os_error().is_some_and(|code| {
                    [libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS].contains(&code)
                }) =>
            {
                Ok(None)
            }
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

#[cfg(not(windows))]
impl Drop for Document {
    fn drop(&mut self) {
        let _ = self.0.as_file().unlock();
    }
}

#[cfg(target_os = "macos")]
pub(super) fn document_volume(file: &File) -> io::Result<bool> {
    Ok(rustix::fs::fstatfs(file)?.f_flags & libc::MNT_LOCAL as u32 != 0)
}

#[cfg(target_os = "linux")]
pub(super) fn document_volume(file: &File) -> io::Result<bool> {
    // ext2, ext3 and ext4 share a magic number. libc omits XFS on musl.
    const XFS: u32 = 0x5846_5342;
    let kind = rustix::fs::fstatfs(file)?.f_type as u32;
    Ok([
        libc::EXT4_SUPER_MAGIC as u32,
        XFS,
        libc::BTRFS_SUPER_MAGIC as u32,
        libc::F2FS_SUPER_MAGIC as u32,
        libc::TMPFS_MAGIC as u32,
    ]
    .contains(&kind))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn document_volume(_: &File) -> io::Result<bool> {
    Ok(false)
}

#[cfg(not(windows))]
#[test]
fn document_lock_fallback_and_refusal() -> io::Result<()> {
    let original = || Handle::from_file(tempfile::tempfile()?);
    for volume in [Ok(false), Err(ErrorKind::PermissionDenied.into())] {
        assert!(
            Document::acquire_with(original()?, volume, |_| panic!("unexpected lock"))?.is_none()
        );
    }
    let fail =
        |error| Document::acquire_with(original()?, Ok(true), |_| Err(TryLockError::Error(error)));
    assert!(fail(ErrorKind::Unsupported.into())?.is_none());
    #[cfg(unix)]
    assert!(fail(io::Error::from_raw_os_error(libc::EOPNOTSUPP))?.is_none());
    let refused = fail(io::Error::new(ErrorKind::PermissionDenied, "lock denied"));
    let Err(error) = refused else {
        panic!("lock error ignored")
    };
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    assert_eq!(error.to_string(), "lock denied");
    Ok(())
}

/// Never unlink this file. A new inode would admit a second writer.
pub(super) struct Sibling {
    path: PathBuf,
    file: File,
}

impl Sibling {
    pub(super) fn acquire(path: &Path, dir: &Path, parent: &Handle) -> Result<Self, TryLockError> {
        use TryLockError::Error;
        check_parent(dir, parent).map_err(Error)?;
        let mut name = path.as_os_str().to_owned();
        name.push(".lock");
        let path = PathBuf::from(name);
        let file = open(&path, parent, || Ok(())).map_err(Error)?;
        validate(&file).map_err(Error)?;
        file.try_lock()?;
        let held = Self { path, file };
        held.check(dir, parent).map_err(Error)?;
        Ok(held)
    }

    pub(super) fn check(&self, dir: &Path, parent: &Handle) -> io::Result<()> {
        check_parent(dir, parent)?;
        validate(&self.file)?;
        if !same_lock(&self.file, &self.path, parent)? {
            return Err(ErrorKind::Unsupported.into());
        }
        check_parent(dir, parent)
    }
}

impl Drop for Sibling {
    fn drop(&mut self) {
        // Close also releases the lock. Unlock explicitly before closing.
        let _ = self.file.unlock();
    }
}

fn validate(file: &File) -> io::Result<()> {
    if check_file(file)?.len() != 0 {
        return Err(ErrorKind::Unsupported.into());
    }
    #[cfg(windows)]
    pell_file_metadata::metadata(file)?;
    Ok(())
}

// Actions treats NotFound as deletion of the settings file. Losing the
// sibling after observing it instead invalidates the locking protocol.
fn sibling_error(error: io::Error) -> io::Error {
    match error.kind() {
        ErrorKind::NotFound => ErrorKind::Unsupported.into(),
        _ => error,
    }
}

#[cfg(unix)]
fn open(
    path: &Path,
    parent: &Handle,
    before_reopen: impl FnOnce() -> io::Result<()>,
) -> io::Result<File> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
    use rustix::io::Errno;
    let dir = parent.as_file();
    // NFS may emulate flock with process-owned record locks. A second
    // descriptor closing in this process could silently release one.
    #[cfg(target_os = "linux")]
    if rustix::fs::fstatfs(dir)?.f_type == rustix::fs::NFS_SUPER_MAGIC {
        return Err(ErrorKind::Unsupported.into());
    }
    #[cfg(target_os = "macos")]
    if rustix::fs::fstatfs(dir)?.f_flags & libc::MNT_LOCAL as u32 == 0 {
        return Err(ErrorKind::Unsupported.into());
    }
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    let flags =
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    // Inspect before opening to avoid devices. Retry just once if another
    // writer won exclusive creation, checking its entry the same way.
    for attempt in 0..2 {
        match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => {
                if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
                    || stat.st_nlink != 1
                    || stat.st_size != 0
                {
                    return Err(ErrorKind::Unsupported.into());
                }
                before_reopen()?;
                return openat(dir, name, flags, Mode::empty())
                    .map(File::from)
                    .map_err(|error| sibling_error(error.into()));
            }
            Err(Errno::NOENT) if attempt == 0 => {
                match openat(
                    dir,
                    name,
                    flags | OFlags::CREATE | OFlags::EXCL,
                    Mode::RUSR | Mode::WUSR,
                ) {
                    Err(Errno::EXIST) => continue,
                    result => return Ok(result?.into()),
                }
            }
            Err(Errno::NOENT) => break,
            Err(error) => return Err(error.into()),
        }
    }
    Err(ErrorKind::Unsupported.into())
}

#[cfg(unix)]
fn same_lock(file: &File, path: &Path, parent: &Handle) -> io::Result<bool> {
    use rustix::fs::{AtFlags, fstat, statat};
    let held = fstat(file)?;
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    let current = match statat(parent.as_file(), name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(rustix::io::Errno::NOENT) => return Ok(false),
        result => result?,
    };
    Ok((held.st_dev, held.st_ino) == (current.st_dev, current.st_ino))
}

#[cfg(windows)]
fn open(
    path: &Path,
    parent: &Handle,
    before_reopen: impl FnOnce() -> io::Result<()>,
) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // Allow competing writers to reach LockFileEx but deny delete/rename.
    const SHARE_READ_WRITE: u32 = 3;
    let mut options = super::no_follow_options();
    options.write(true).share_mode(SHARE_READ_WRITE);
    match options.create_new(true).open(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            check_parent(super::parent_path(path)?, parent)?;
            before_reopen()?;
            super::regular(&std::fs::symlink_metadata(path).map_err(sibling_error)?)?;
            options.create_new(false).open(path).map_err(sibling_error)
        }
        result => result,
    }
}

#[cfg(windows)]
fn same_lock(file: &File, path: &Path, _: &Handle) -> io::Result<bool> {
    let current = super::open_regular(path, false).map_err(sibling_error)?;
    Handle::strict(file.try_clone()?)?.same(&Handle::strict(current)?)
}

#[cfg(test)]
mod tests;
