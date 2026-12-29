pub mod folder;
pub mod identity;

use std::fs::File;
use std::io;
use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, HANDLE};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity,
    LABEL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, SECURITY_DESCRIPTOR_RELATIVE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_NORMAL, FILE_TYPE_DISK, FileStreamInfo,
    GetFileInformationByHandleEx, GetFileType,
};

const ORDINARY_ATTRIBUTES: u32 = FILE_ATTRIBUTE_ARCHIVE | FILE_ATTRIBUTE_NORMAL;
const DEFAULT_STREAM: &[u8] = b":\0:\0$\0D\0A\0T\0A\0";
// This fits the 24-byte header and the unnamed stream. An overflow is a refusal.
#[repr(C, align(8))]
struct StreamBuffer([u8; 128]);

// Bound the descriptor query, including the DACL and mandatory integrity label.
#[repr(C, align(4))]
struct DescriptorBuffer([u8; 68 * 1024]);

/// Read the owner, group, DACL with protection flags, and mandatory integrity
/// label from an ordinary disk file with only the default data stream.
///
/// The returned self-relative descriptor can be compared byte for byte with a
/// sibling's descriptor. The handle must have been opened with READ_CONTROL.
pub fn metadata(file: &File) -> io::Result<Vec<u8>> {
    check_default_stream(file)?;
    security_descriptor(file.as_raw_handle())
}

/// Require ordinary disk file attributes and only the default data stream
/// without depending on access to the security descriptor.
pub fn check_default_stream(file: &File) -> io::Result<()> {
    let handle = file.as_raw_handle();
    // SAFETY: The borrowed File keeps this handle live throughout the call.
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
        return Err(unsupported("expected a Windows disk file"));
    }

    let attributes = file.metadata()?;
    if !attributes.is_file() || attributes.file_attributes() & !ORDINARY_ATTRIBUTES != 0 {
        return Err(unsupported("unsupported Windows file attributes"));
    }

    require_default_stream(handle)
}

fn require_default_stream(handle: HANDLE) -> io::Result<()> {
    let mut buffer = StreamBuffer([0; 128]);
    // SAFETY: The caller holds the borrowed File. The initialized buffer is
    // aligned for FILE_STREAM_INFO and writable for the supplied byte count.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStreamInfo,
            buffer.0.as_mut_ptr().cast(),
            buffer.0.len() as u32,
        )
    };
    if ok == 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_MORE_DATA | ERROR_INSUFFICIENT_BUFFER) => {
                Err(unsupported("unsupported Windows file streams"))
            }
            _ => Err(error),
        };
    }

    // A single record ends the list, and its name is a counted UTF-16 string.
    let end_of_list = buffer.0[..4] == 0_u32.to_le_bytes();
    let expected_length = buffer.0[4..8] == (DEFAULT_STREAM.len() as u32).to_le_bytes();
    let expected_name = &buffer.0[24..24 + DEFAULT_STREAM.len()] == DEFAULT_STREAM;
    if !end_of_list || !expected_length || !expected_name {
        return Err(unsupported("unsupported Windows file streams"));
    }
    Ok(())
}

fn security_descriptor(handle: HANDLE) -> io::Result<Vec<u8>> {
    let mut buffer = DescriptorBuffer([0; 68 * 1024]);
    let mut length = 0;
    // SAFETY: The caller holds the borrowed File. The initialized descriptor
    // buffer is DWORD-aligned and writable for the supplied byte count, and
    // length is a separate writable DWORD.
    let ok = unsafe {
        GetKernelObjectSecurity(
            handle,
            OWNER_SECURITY_INFORMATION
                | GROUP_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | LABEL_SECURITY_INFORMATION,
            buffer.0.as_mut_ptr().cast(),
            buffer.0.len() as u32,
            ptr::from_mut(&mut length),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let length = length as usize;
    if !(size_of::<SECURITY_DESCRIPTOR_RELATIVE>()..=buffer.0.len()).contains(&length) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid Windows security descriptor length",
        ));
    }
    Ok(buffer.0[..length].to_vec())
}

fn unsupported(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// Open a normal sibling with the right to dispose of this exact object.
pub fn create_stage(path: &std::path::Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::{DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ},
    };
    File::options()
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .write(true)
        .create_new(true)
        .open(path)
}

/// Return the normalized name of the held object, even if it was moved.
pub fn stage_name(file: &File) -> io::Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut name = vec![0u16; 32768];
    // SAFETY: The file stays open and the capacity is in writable UTF-16 units.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            0,
        )
    };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize >= name.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(std::ffi::OsString::from_wide(&name[..len as usize]).into())
}

/// Mark only the held stage for deletion when the last handle closes.
pub fn delete_stage(file: &File) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: The open handle and initialized input remain live throughout the call.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            ptr::from_ref(&disposition).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
