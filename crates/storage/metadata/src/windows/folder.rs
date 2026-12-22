//! Read-only folder handles. Children are opened from the parent handle rather
//! than a path, so a replaced component cannot redirect them.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::iter;
use std::mem::offset_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
    ERROR_NOT_SUPPORTED, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FULL_DIR_INFO, FILE_ID_INFO, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo, FileIdInfo,
    GetFileInformationByHandleEx, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

const ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
// Never stop other programs from renaming or deleting the folder.
const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

const BUFFER_LEN: usize = 16 * 1024;
// The kernel writes FILE_FULL_DIR_INFO records, which need 8-byte alignment.
#[repr(C, align(8))]
struct Buffer([u8; BUFFER_LEN]);

const _: () = assert!(align_of::<Buffer>() >= align_of::<FILE_FULL_DIR_INFO>());

/// An open folder. It is always a synchronous handle, so a native call has
/// finished with its buffers when it returns.
pub struct Folder(File);

impl Folder {
    /// Open the folder at `path`, following links.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(ACCESS)
            .share_mode(SHARE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self(file))
    }

    /// Open one direct child folder by its original name, refusing any reparse
    /// point such as a symbolic link or junction.
    pub fn open_child(&self, name: &OsStr) -> io::Result<Self> {
        let mut units = child_name(name)?;
        let length = u16::try_from(units.len() * size_of::<u16>())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let object_name = UNICODE_STRING {
            Length: length,
            MaximumLength: length,
            Buffer: units.as_mut_ptr(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: self.0.as_raw_handle(),
            ObjectName: ptr::from_ref(&object_name),
            // No flags, so the handle is not inheritable. The security
            // pointers stay null.
            ..Default::default()
        };
        let mut handle = ptr::null_mut();
        let mut status_block = IO_STATUS_BLOCK::default();
        // SAFETY: `self` keeps the parent handle live. The attributes, counted
        // name and its buffer outlive this call, which only reads them. The
        // handle and status block are separate writable values. The null
        // allocation size and extended attributes are optional, with length 0.
        // The synchronous option prevents writes after the call returns.
        let status = unsafe {
            NtCreateFile(
                &mut handle,
                ACCESS,
                &attributes,
                &mut status_block,
                ptr::null(),
                FILE_ATTRIBUTE_NORMAL,
                SHARE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                ptr::null(),
                0,
            )
        };
        if status < 0 {
            // SAFETY: This maps one status value and takes no pointers.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        // SAFETY: The call succeeded, so it returned a new handle that nothing
        // else owns or closes.
        let file = File::from(unsafe { OwnedHandle::from_raw_handle(handle) });
        // The check uses the opened object, so a later swap cannot affect it.
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self(file))
    }

    /// Read which folder this handle refers to. A volume that cannot say is
    /// [`io::ErrorKind::Unsupported`]. There is no fallback to the older 64-bit
    /// index, which two live folders on one ReFS volume can share.
    pub fn identity(&self) -> io::Result<FolderIdentity> {
        let mut info = FILE_ID_INFO::default();
        // SAFETY: `self` keeps the synchronous handle live. The exclusively
        // borrowed value is initialized, has the layout this class writes and
        // is writable for its full size.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                self.0.as_raw_handle(),
                FileIdInfo,
                ptr::from_mut(&mut info).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error().map(|code| code as u32) {
                // How volumes without this query refuse it.
                Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED) => {
                    Err(no_identity())
                }
                _ => Err(error),
            };
        }
        FolderIdentity::new(&info)
    }

    /// Read the direct children in native order, one bounded buffer at a time.
    /// Reading ends after the first error.
    pub fn entries(self) -> impl Iterator<Item = io::Result<FolderEntry>> + Send {
        let mut buffer = Box::new(Buffer([0; BUFFER_LEN]));
        let mut position = Position::Start;
        iter::from_fn(move || {
            loop {
                let offset = match position {
                    Position::Done => return None,
                    Position::At(offset) => offset,
                    Position::Start | Position::Refill => {
                        let first = matches!(position, Position::Start);
                        match self.fill(&mut buffer, first) {
                            Ok(true) => 0,
                            Ok(false) => {
                                position = Position::Done;
                                return None;
                            }
                            Err(error) => {
                                position = Position::Done;
                                return Some(Err(error));
                            }
                        }
                    }
                };
                let Some((entry, next)) = parse(&buffer.0, offset) else {
                    position = Position::Done;
                    return Some(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid Windows folder entry",
                    )));
                };
                position = next.map_or(Position::Refill, Position::At);
                if entry.name != "." && entry.name != ".." {
                    return Some(Ok(entry));
                }
            }
        })
    }

    /// Read the next records, or return false at the end of the folder.
    fn fill(&self, buffer: &mut Buffer, first: bool) -> io::Result<bool> {
        // The call does not report a length. Clear old records so that parsing
        // can never pick them up again.
        buffer.0.fill(0);
        // SAFETY: `self` keeps the synchronous handle live. The exclusively
        // borrowed buffer is initialized, aligned for FILE_FULL_DIR_INFO and
        // writable for the supplied byte count.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                self.0.as_raw_handle(),
                FileFullDirectoryInfo,
                buffer.0.as_mut_ptr().cast(),
                BUFFER_LEN as u32,
            )
        };
        if ok != 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_NO_MORE_FILES) => Ok(false),
            // Some volumes report an empty root folder this way.
            Some(ERROR_FILE_NOT_FOUND) if first => Ok(false),
            _ => Err(error),
        }
    }
}

/// A volume serial number and the full 128-bit file identifier on that volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderIdentity {
    volume: u64,
    file: [u8; 16],
}

impl FolderIdentity {
    /// Refuse the reserved values that stand for a missing identifier. Every
    /// folder on such a volume would otherwise compare equal.
    fn new(info: &FILE_ID_INFO) -> io::Result<Self> {
        let file = info.FileId.Identifier;
        if file == [0; 16] || file == [u8::MAX; 16] {
            return Err(no_identity());
        }
        Ok(Self {
            volume: info.VolumeSerialNumber,
            file,
        })
    }
}

fn no_identity() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "this volume does not identify its folders",
    )
}

/// One direct child as the folder reported it.
#[derive(Debug, PartialEq, Eq)]
pub struct FolderEntry {
    /// The original UTF-16 name, including any unpaired surrogates.
    pub name: OsString,
    pub attributes: u32,
}

#[derive(Clone, Copy)]
enum Position {
    Start,
    Refill,
    At(usize),
    Done,
}

/// Accept one component. A separator would let the system walk further, and a
/// colon would name a stream.
fn child_name(name: &OsStr) -> io::Result<Vec<u16>> {
    let units: Vec<u16> = name.encode_wide().collect();
    let forbidden = [0, u16::from(b'/'), u16::from(b'\\'), u16::from(b':')];
    if units.is_empty()
        || name == "."
        || name == ".."
        || units.iter().any(|unit| forbidden.contains(unit))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected one child name",
        ));
    }
    Ok(units)
}

/// Read one record and the offset of the next. Every range is checked, and
/// bytes are copied out because some drivers do not align later records.
fn parse(buffer: &[u8], offset: usize) -> Option<(FolderEntry, Option<usize>)> {
    const NAME: usize = offset_of!(FILE_FULL_DIR_INFO, FileName);
    let record = buffer.get(offset..)?;
    let field = |at: usize| -> Option<u32> {
        let bytes = record.get(at..at + size_of::<u32>())?;
        Some(u32::from_ne_bytes(bytes.try_into().ok()?))
    };
    let next = field(offset_of!(FILE_FULL_DIR_INFO, NextEntryOffset))? as usize;
    let attributes = field(offset_of!(FILE_FULL_DIR_INFO, FileAttributes))?;
    let length = field(offset_of!(FILE_FULL_DIR_INFO, FileNameLength))? as usize;

    let end = NAME.checked_add(length)?;
    let name = record.get(NAME..end)?;
    if name.is_empty() || !name.len().is_multiple_of(2) {
        return None;
    }
    let next = match next {
        0 => None,
        // Moving past this record guarantees that parsing makes progress.
        next if next >= end && next < record.len() => Some(offset + next),
        _ => return None,
    };
    let units: Vec<u16> = name
        .chunks_exact(2)
        .map(|unit| u16::from_ne_bytes([unit[0], unit[1]]))
        .collect();
    let name = OsString::from_wide(&units);
    Some((FolderEntry { name, attributes }, next))
}

#[cfg(test)]
mod tests;
