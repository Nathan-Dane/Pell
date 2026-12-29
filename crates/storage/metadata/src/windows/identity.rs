//! The full identifier of an open file or folder.

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
};

/// Read which file or folder this handle refers to. A volume that cannot say is
/// [`io::ErrorKind::Unsupported`]. There is no fallback to the older 64-bit
/// index, which two live objects on one ReFS volume can share.
pub fn identity(file: &File) -> io::Result<FileIdentity> {
    optional_identity(file)?.ok_or_else(no_identity)
}

/// Only a refusal of this specific information class permits legacy comparison.
pub fn optional_identity(file: &File) -> io::Result<Option<FileIdentity>> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: The borrowed File keeps this handle live throughout the call. The
    // exclusively borrowed value is initialized, has the layout this class
    // writes and is writable for its full size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            ptr::from_mut(&mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return query_error(io::Error::last_os_error());
    }
    FileIdentity::new(info.VolumeSerialNumber, info.FileId.Identifier).map(Some)
}

fn query_error(error: io::Error) -> io::Result<Option<FileIdentity>> {
    match error.raw_os_error().map(|code| code as u32) {
        Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED) => Ok(None),
        _ => Err(error),
    }
}

pub fn legacy_identity(file: &File) -> io::Result<(u32, u64)> {
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The file stays open and the output is a writable native structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    legacy_key(info.dwVolumeSerialNumber, index)
}

fn legacy_key(volume: u32, index: u64) -> io::Result<(u32, u64)> {
    if matches!(index, 0 | u64::MAX) {
        return Err(no_identity());
    }
    Ok((volume, index))
}

/// A volume serial number and the full 128-bit identifier on that volume. It is
/// only reliable while a handle to the object stays open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    volume: u64,
    file: [u8; 16],
}

impl FileIdentity {
    /// Refuse the reserved values that stand for a missing identifier. Every
    /// object on such a volume would otherwise compare equal.
    fn new(volume: u64, file: [u8; 16]) -> io::Result<Self> {
        if file == [0; 16] || file == [u8::MAX; 16] {
            return Err(no_identity());
        }
        Ok(Self { volume, file })
    }
}

fn no_identity() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "this volume does not identify its files",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unsupported_queries_allow_legacy_identity() {
        for code in [
            ERROR_INVALID_FUNCTION,
            ERROR_INVALID_PARAMETER,
            ERROR_NOT_SUPPORTED,
        ] {
            assert!(matches!(
                query_error(io::Error::from_raw_os_error(code as i32)),
                Ok(None)
            ));
        }
        for error in [
            io::Error::from_raw_os_error(5),
            io::ErrorKind::Unsupported.into(),
        ] {
            assert!(query_error(error).is_err());
        }
        for index in [0, u64::MAX] {
            assert!(legacy_key(1, index).is_err());
        }
    }

    #[test]
    fn identity_uses_the_volume_and_all_128_bits() {
        let identity = |volume: u64, low: u64, high: u64| {
            let mut bytes = [0; 16];
            bytes[..8].copy_from_slice(&low.to_le_bytes());
            bytes[8..].copy_from_slice(&high.to_le_bytes());
            FileIdentity::new(volume, bytes)
        };
        let first = identity(1, 7, 0).expect("identity");
        assert_eq!(first, identity(1, 7, 0).expect("same object"));
        // ReFS can give two live objects the same low half.
        assert_ne!(first, identity(1, 7, 1).expect("other high half"));
        assert_ne!(first, identity(1, 8, 0).expect("other low half"));
        assert_ne!(first, identity((1 << 32) | 1, 7, 0).expect("other volume"));

        for missing in [0, u64::MAX] {
            let error = identity(1, missing, missing).expect_err("no identifier");
            assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        }
    }
}
