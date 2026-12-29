use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

// Normal inode layout flags from Linux's uapi/linux/fs.h.
#[cfg(target_os = "linux")]
const FS_HUGE_FILE_FL: u32 = 0x0004_0000;
#[cfg(target_os = "linux")]
const FS_EXTENT_FL: u32 = 0x0008_0000;
#[cfg(target_os = "linux")]
const FS_INLINE_DATA_FL: u32 = 0x1000_0000;
#[cfg(target_os = "linux")]
const ORDINARY_FLAGS: u32 = FS_HUGE_FILE_FL | FS_EXTENT_FL | FS_INLINE_DATA_FL;
#[cfg(target_os = "macos")]
const ORDINARY_FLAGS: u32 = libc::UF_TRACKED;

/// Check that a regular file has only ordinary inode flags and, on macOS, no
/// extended ACL. Filesystem query errors prevent admission.
pub fn check_unix(file: &File) -> io::Result<()> {
    check_flags(read_flags(file)?)?;
    #[cfg(target_os = "macos")]
    require_no_acl(file)?;
    Ok(())
}

/// Check that the effective user owns `file`, a file or folder, and on macOS
/// that it has no extended ACL. Filesystem query errors prevent admission.
pub fn check_private(file: &File) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid has no preconditions and always succeeds.
    if file.metadata()?.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "owned by another user",
        ));
    }
    #[cfg(target_os = "macos")]
    require_no_acl(file)?;
    Ok(())
}

fn check_flags(flags: u32) -> io::Result<()> {
    if flags & !ORDINARY_FLAGS != 0 {
        return Err(unsupported("unsupported Unix file flags"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn read_flags(file: &File) -> io::Result<u32> {
    if !file.metadata()?.is_file() {
        return Err(unsupported("expected a regular file"));
    }
    let mut flags: libc::c_uint = 0;
    // SAFETY: File keeps this regular file descriptor open. FS_IOC_GETFLAGS
    // writes an unsigned int despite the long encoded in its request number.
    let result = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            libc::FS_IOC_GETFLAGS,
            std::ptr::from_mut(&mut flags),
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags)
}

#[cfg(target_os = "macos")]
fn read_flags(file: &File) -> io::Result<u32> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: File keeps the descriptor open, and stat is writable storage for fstat.
    if unsafe { libc::fstat(file.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful fstat call initialized stat.
    let stat = unsafe { stat.assume_init() };
    if stat.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(unsupported("expected a regular file"));
    }
    Ok(stat.st_flags)
}

#[cfg(target_os = "macos")]
pub fn preserve_flags(file: &File, flags: u32) -> io::Result<()> {
    check_flags(flags)?;
    let previous = read_flags(file)?;
    check_flags(previous)?;
    if previous == flags {
        return Ok(());
    }
    // SAFETY: File owns the live descriptor. Only the supported flags above
    // are passed to fchflags, on the newly created staging file.
    if unsafe { libc::fchflags(file.as_raw_fd(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if read_flags(file)? != flags {
        return Err(unsupported("file flags changed"));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn require_no_acl(file: &File) -> io::Result<()> {
    // Darwin's sys/acl.h declares these functions. acl_get_fd queries the
    // extended ACL on macOS, and libc does not expose these bindings.
    unsafe extern "C" {
        fn acl_get_fd(fd: libc::c_int) -> *mut libc::c_void;
        fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
    }

    // SAFETY: File keeps the descriptor open throughout the query.
    let acl = unsafe { acl_get_fd(file.as_raw_fd()) };
    if acl.is_null() {
        // Darwin's acl_get_fd_np uses fstatx_np and filesec_get_property.
        // The latter returns ENOENT when FILESEC_ACL is absent.
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err(error)
        };
    }
    // SAFETY: This is the non-null ACL just returned by acl_get_fd, freed once.
    unsafe { acl_free(acl) };
    Err(unsupported("unsupported macOS extended ACL"))
}

/// Refuse any ACL entry that could be inherited by a new regular file.
/// A directory-only rule (including the standard deny-delete rule on macOS
/// home folders) does not by itself change a clone's permissions.
#[cfg(target_os = "macos")]
pub fn check_file_inheritance(parent: &File) -> io::Result<()> {
    use libc::{c_int, c_uint, c_void};
    use std::ptr;

    // Darwin sys/acl.h. All entry and flag descriptors borrow the owned list.
    const FIRST: c_int = 0;
    const NEXT: c_int = -1;
    const FILE_INHERIT: c_uint = 1 << 5;
    const MAX_ENTRIES: usize = 128;
    unsafe extern "C" {
        fn acl_get_fd(fd: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, index: c_int, out: *mut *mut c_void) -> c_int;
        fn acl_get_flagset_np(entry: *mut c_void, out: *mut *mut c_void) -> c_int;
        fn acl_get_flag_np(flags: *mut c_void, flag: c_uint) -> c_int;
        fn acl_free(acl: *mut c_void) -> c_int;
    }
    struct List(*mut c_void);
    impl Drop for List {
        fn drop(&mut self) {
            // SAFETY: sole owner of the list returned by acl_get_fd.
            unsafe { acl_free(self.0) };
        }
    }

    if !parent.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    // SAFETY: parent remains open for the entire query.
    let raw = unsafe { acl_get_fd(parent.as_raw_fd()) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err(error)
        };
    }
    let list = List(raw);
    for index in 0..=MAX_ENTRIES {
        let selector = if index == 0 { FIRST } else { NEXT };
        let mut entry = ptr::null_mut();
        // SAFETY: the unmodified snapshot owns its cursor and all entries.
        // The output pointer is writable, and used only on success.
        if unsafe { acl_get_entry(list.0, selector, &mut entry) } != 0 {
            let error = io::Error::last_os_error();
            // Darwin acl_get_entry(3) signals exhaustion with EINVAL after
            // the last successful retrieval. A failed first lookup is unknown.
            if selector == NEXT && error.raw_os_error() == Some(libc::EINVAL) {
                return Ok(());
            }
            return Err(error);
        }
        if entry.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut flags = ptr::null_mut();
        // SAFETY: entry borrows list and the output is a writable pointer.
        if unsafe { acl_get_flagset_np(entry, &mut flags) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if flags.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: flags borrows the live entry. FILE_INHERIT is a Darwin entry flag.
        match unsafe { acl_get_flag_np(flags, FILE_INHERIT) } {
            0 => (),
            -1 => return Err(io::Error::last_os_error()),
            _ => return Err(unsupported("file-inheritable macOS access list")),
        }
    }
    Err(unsupported("unexpected macOS access list length"))
}

fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_allows_layout_flags_and_refuses_nodump() {
        const FS_NODUMP_FL: u32 = 0x0000_0040;
        assert!(check_flags(FS_EXTENT_FL | FS_HUGE_FILE_FL | FS_INLINE_DATA_FL).is_ok());
        assert!(matches!(
            check_flags(FS_EXTENT_FL | FS_NODUMP_FL),
            Err(error) if error.kind() == io::ErrorKind::Unsupported
        ));
    }

    #[test]
    fn private_requires_the_effective_owner() -> io::Result<()> {
        // This process built and owns its own test binary.
        check_private(&File::open(std::env::current_exe()?)?)?;
        // SAFETY: geteuid has no preconditions and always succeeds.
        let user = unsafe { libc::geteuid() };
        // The root folder belongs to root, unless the tests run as root.
        if user != 0 {
            let error = check_private(&File::open("/")?).expect_err("another owner");
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_allows_tracked_and_refuses_hidden() {
        assert!(check_flags(libc::UF_TRACKED).is_ok());
        assert!(matches!(
            check_flags(libc::UF_TRACKED | libc::UF_HIDDEN),
            Err(error) if error.kind() == io::ErrorKind::Unsupported
        ));
    }
}
