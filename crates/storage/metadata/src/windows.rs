pub mod folder;
pub mod identity;

use std::fs::File;
use std::io::{self, Read};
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
const ZONE: &str = ":Zone.Identifier:$DATA";
const ZONE_LIMIT: usize = 16 * 1024;
// Two 24-byte headers and both counted UTF-16 names fit. Overflow refuses.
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
    if streams(file)?.is_some() {
        return Err(unsupported("unexpected Windows download mark"));
    }
    Ok(())
}

fn streams(file: &File) -> io::Result<Option<usize>> {
    let handle = file.as_raw_handle();
    // SAFETY: The borrowed File keeps this handle live throughout the call.
    if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
        return Err(unsupported("expected a Windows disk file"));
    }

    let attributes = file.metadata()?;
    if !attributes.is_file() || attributes.file_attributes() & !ORDINARY_ATTRIBUTES != 0 {
        return Err(unsupported("unsupported Windows file attributes"));
    }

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

    parse_streams(&buffer.0).ok_or_else(|| unsupported("unsupported Windows file streams"))
}

// Require the unnamed stream exactly once, in either enumeration order.
fn parse_streams(mut record: &[u8]) -> Option<Option<usize>> {
    let mut default = false;
    let mut zone = None;
    for _ in 0..2 {
        let next = u32::from_le_bytes(record.get(..4)?.try_into().ok()?) as usize;
        let length = u32::from_le_bytes(record.get(4..8)?.try_into().ok()?) as usize;
        let end = 24usize.checked_add(length)?;
        let name = record.get(24..end)?;
        let matches = |s: &str| {
            name.iter()
                .copied()
                .eq(s.encode_utf16().flat_map(u16::to_le_bytes))
        };
        if !default && matches("::$DATA") {
            default = true;
        } else if zone.is_none() && matches(ZONE) {
            let size = u64::from_le_bytes(record.get(8..16)?.try_into().ok()?);
            if size > ZONE_LIMIT as u64 {
                return None;
            }
            zone = Some(size as usize);
        } else {
            return None;
        }
        if next == 0 {
            return default.then_some(zone);
        }
        if next < end || !next.is_multiple_of(8) {
            return None;
        }
        record = record.get(next..)?;
    }
    None
}

#[derive(Debug)]
pub struct DocumentMetadata {
    pub security: Vec<u8>,
    pub zone: Option<Vec<u8>>,
}

/// Capture the descriptor and optional opaque download mark of a document.
pub fn document_metadata(file: &File) -> io::Result<DocumentMetadata> {
    let zone = if let Some(size) = streams(file)? {
        let stream = zone_stream(file, false)?;
        let mut bytes = Vec::with_capacity(size + 1);
        stream.take((size + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() != size {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Some(bytes)
    } else {
        None
    };
    Ok(DocumentMetadata {
        security: security_descriptor(file.as_raw_handle())?,
        zone,
    })
}

/// Create once on the held stage. Never replace an existing stream.
pub fn create_zone(file: &File) -> io::Result<File> {
    zone_stream(file, true)
}

fn zone_stream(file: &File, create: bool) -> io::Result<File> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_CREATE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
        FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
    };
    use windows_sys::Win32::Foundation::{
        INVALID_HANDLE_VALUE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    // FILE_OBJECT.RelatedFileObject permits an alternate stream relative to
    // the open primary stream. No directory entry participates in this open.
    let base = identity::identity(file)?;
    let mut units: Vec<_> = ZONE.encode_utf16().collect();
    let length = std::mem::size_of_val(units.as_slice()) as u16;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: units.as_mut_ptr(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: file.as_raw_handle(),
        ObjectName: ptr::from_ref(&name),
        Attributes: OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = ptr::null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: file pins the primary stream. The attributes and fixed counted
    // name stay live for the synchronous call. The outputs are independent
    // writable values. No allocation size or extended attributes are supplied.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            if create {
                FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES | DELETE
            } else {
                FILE_GENERIC_READ
            },
            &attributes,
            &mut status_block,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_DELETE | if create { 0 } else { FILE_SHARE_WRITE },
            if create { FILE_CREATE } else { FILE_OPEN },
            FILE_NON_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    if status < 0 {
        // SAFETY: converts one status value without accessing any pointers.
        let code = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // SAFETY: success transferred sole ownership of a new synchronous handle.
    let stream = File::from(unsafe { OwnedHandle::from_raw_handle(handle) });
    if identity::identity(&stream)? != base
        || stream.metadata()?.file_attributes() & !ORDINARY_ATTRIBUTES != 0
    {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(stream)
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
