//! Dedicated local presentation directory. Reading never creates it.
use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

pub fn directory(root: &Path, create: bool) -> io::Result<bool> {
    if !root.is_absolute() || root.file_name().is_none() {
        return Err(ErrorKind::InvalidInput.into());
    }
    if create {
        #[cfg(unix)]
        let result = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(root)
        };
        #[cfg(not(unix))]
        let result = fs::create_dir(root);
        if let Err(e) = result
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e);
        }
    }
    let metadata = match fs::symlink_metadata(root) {
        Err(e)
            if !create
                && e.kind() == ErrorKind::NotFound
                && root.parent().is_some_and(Path::is_dir) =>
        {
            return Ok(false);
        }
        result => result?,
    };
    if !metadata.is_dir() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Inherit the user's local application data ACL. Refuse junctions.
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let folder = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(root)?;
        if folder.metadata()?.mode() & 0o077 != 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        pell_file_metadata::check_private(&folder)?;
    }
    Ok(true)
}
