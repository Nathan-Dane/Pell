//! Folder handles. Child folders and files are opened from the parent
//! handle rather than a path, so a replaced component cannot redirect them.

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
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, FileRenameInformation, NtCreateFile,
    NtSetInformationFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
    RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileFullDirectoryInfo, FileStandardInfo, GetDriveTypeW,
    GetFileInformationByHandleEx, GetFinalPathNameByHandleW, SYNCHRONIZE, VOLUME_NAME_GUID,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use super::identity::{FileIdentity, identity};

const ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
// Never stop other programs from renaming or deleting what is open.
const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

type Creation<T> = io::Result<io::Result<(T, Option<io::Error>)>>;

const BUFFER_LEN: usize = 16 * 1024;
// The kernel writes FILE_FULL_DIR_INFO records, which need 8-byte alignment.
#[repr(C, align(8))]
struct Buffer([u8; BUFFER_LEN]);

const _: () = assert!(align_of::<Buffer>() >= align_of::<FILE_FULL_DIR_INFO>());

/// An open folder. It is always a synchronous handle, so a native call has
/// finished with its buffers when it returns.
pub struct Folder {
    file: File,
    strict: bool,
}

/// Only a synchronous open may supply the handle to NtSetInformationFile.
/// Keep it alive through observation, including when the call reports failure.
pub struct MoveFile(File);

impl MoveFile {
    pub fn rename(
        &self,
        target: &Folder,
        name: &OsStr,
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<io::Result<()>> {
        let units = creation_name(target.strict, name)?;
        if !target.same_file_volume(&self.0)? || !Folder::single_link(&self.0)? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        target.rename_once(&self.0, units, authorize)
    }
}

impl From<Folder> for File {
    fn from(folder: Folder) -> Self {
        folder.file
    }
}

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
        Ok(Self {
            file,
            strict: false,
        })
    }

    /// Walk a local drive path from its volume root, opening only one component
    /// per handle. A normal browsing handle cannot become a creation parent.
    pub fn open_strict(path: &Path) -> io::Result<Self> {
        let (drive, names) = strict_path(path)?;
        let root: Vec<_> = drive.encode_utf16().chain([0]).collect();
        // DRIVE_FIXED is in the separate WindowsProgramming feature.
        const DRIVE_FIXED: u32 = 3;
        // SAFETY: root is a nul-terminated drive root, live for this call.
        if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let file = OpenOptions::new()
            .access_mode(ACCESS)
            .share_mode(SHARE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(drive)?;
        let metadata = file.metadata()?;
        if !metadata.is_dir()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || !volume(&file)?.1
        {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let mut folder = Self { file, strict: true };
        for name in names {
            folder = folder.open_child(OsStr::new(name))?;
        }
        folder.identity()?;
        Ok(folder)
    }

    /// Duplicate a pin. The handles share the enumeration position.
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            file: self.file.try_clone()?,
            strict: self.strict,
        })
    }

    pub fn same_volume(&self, other: &Self) -> io::Result<bool> {
        self.same_file_volume(&other.file)
    }

    pub fn same_file_volume(&self, file: &File) -> io::Result<bool> {
        Ok(volume(&self.file)?.0 == volume(file)?.0)
    }

    /// Require a live regular file with exactly one directory entry.
    pub fn single_link(file: &File) -> io::Result<bool> {
        let mut info = FILE_STANDARD_INFO::default();
        // SAFETY: file stays open and info is writable for the requested class.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStandardInfo,
                ptr::from_mut(&mut info).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(single_link(&info))
    }

    /// Open one direct child folder by its original name, refusing any reparse
    /// point such as a symbolic link or junction.
    pub fn open_child(&self, name: &OsStr) -> io::Result<Self> {
        let (file, _) =
            self.open_relative(child_name(name)?, ACCESS, FILE_DIRECTORY_FILE, FILE_OPEN)?;
        // The check uses the opened object, so a later swap cannot affect it.
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        if self.strict && !self.same_file_volume(&file)? {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(Self {
            file,
            strict: self.strict,
        })
    }

    /// Open one direct child for reading by its original name. A folder or any
    /// reparse point is [`io::ErrorKind::Unsupported`].
    pub fn open_file(&self, name: &OsStr) -> io::Result<File> {
        let (file, _) = self.open_relative(child_name(name)?, FILE_GENERIC_READ, 0, FILE_OPEN)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(file)
    }

    /// Create an empty file once. Outer errors precede the syscall. An inner
    /// error means creation was attempted and must not be retried. Success
    /// retains the new handle even when its verification reports a warning.
    pub fn create_file(&self, name: &OsStr) -> Creation<File> {
        create_once(self.strict, name, |units| {
            let (file, information) = self.open_relative(
                units,
                FILE_GENERIC_READ,
                FILE_NON_DIRECTORY_FILE,
                FILE_CREATE,
            )?;
            Ok(postcheck(file, |file| {
                self.check_created(file, false, information)
            }))
        })
    }

    pub fn check_creation_name(&self, name: &OsStr) -> io::Result<()> {
        creation_name(self.strict, name).map(drop)
    }

    /// Keep the sole writer until publication or disposition by handle.
    pub fn create_stage(&self, name: &OsStr) -> Creation<File> {
        create_once(self.strict, name, |units| {
            let (file, information) = self.open_shared(
                units,
                FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE,
                FILE_NON_DIRECTORY_FILE,
                FILE_CREATE,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
            )?;
            Ok(postcheck(file, |file| {
                self.check_created(file, false, information)
            }))
        })
    }

    /// Exclude writers, including Save's original and published stage handles.
    pub fn open_for_move(&self, name: &OsStr, expected: &File) -> io::Result<MoveFile> {
        let file = self.open_for_rename(name, expected, FILE_SHARE_READ | FILE_SHARE_DELETE)?;
        Ok(MoveFile(file))
    }

    fn open_for_rename(&self, name: &OsStr, expected: &File, share: u32) -> io::Result<File> {
        let (file, _) = self.open_shared(
            creation_name(self.strict, name)?,
            DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_NON_DIRECTORY_FILE,
            FILE_OPEN,
            share,
        )?;
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || !self.same_file_volume(&file)?
            || !Self::single_link(&file)?
            || identity(&file)? != identity(expected)?
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    /// Outer errors precede dispatch. The inner result is from the only
    /// rename attempt. Never release the original writer to obtain DELETE.
    pub fn publish_stage(
        &self,
        stage: &File,
        old: &OsStr,
        new: &OsStr,
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<io::Result<()>> {
        let units = creation_name(self.strict, new)?;
        let file = self.open_for_rename(old, stage, SHARE)?;
        self.rename_once(&file, units, authorize)
    }

    fn rename_once(
        &self,
        file: &File,
        units: Vec<u16>,
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<io::Result<()>> {
        // Extend the inline array at its actual offset, before tail padding.
        // The zero union disables replacement. Count bytes without a terminator.
        const NAME: usize = offset_of!(FILE_RENAME_INFORMATION, FileName);
        #[repr(C, align(8))]
        struct Rename([u8; NAME + 255 * size_of::<u16>()]);
        const _: () = assert!(align_of::<Rename>() >= align_of::<FILE_RENAME_INFORMATION>());
        let mut info = Rename([0; NAME + 255 * size_of::<u16>()]);
        let bytes = std::mem::size_of_val(units.as_slice());
        let length = (NAME + bytes).max(size_of::<FILE_RENAME_INFORMATION>()) as u32;
        let header = info.0.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        let mut status_block = IO_STATUS_BLOCK::default();
        let handle = file.as_raw_handle();
        // SAFETY: The zeroed, aligned storage covers the native header and
        // the validated name of at most 255 units in a separate allocation.
        unsafe {
            (*header).RootDirectory = self.file.as_raw_handle();
            (*header).FileNameLength = bytes as u32;
            ptr::copy_nonoverlapping(
                units.as_ptr(),
                info.0.as_mut_ptr().add(NAME).cast(),
                units.len(),
            );
        }
        authorize()?;
        // SAFETY: Both handles, the initialized input of length bytes and
        // the separate writable status block live through synchronous completion.
        let status = unsafe {
            NtSetInformationFile(
                handle,
                &mut status_block,
                info.0.as_ptr().cast(),
                length,
                FileRenameInformation,
            )
        };
        if status < 0 {
            // SAFETY: This maps one status value and takes no pointers.
            let code = unsafe { RtlNtStatusToDosError(status) };
            Ok(Err(io::Error::from_raw_os_error(code as i32)))
        } else {
            Ok(Ok(()))
        }
    }

    /// Create one directory with the same error boundary as [Self::create_file].
    pub fn create_child(&self, name: &OsStr) -> Creation<Self> {
        create_once(self.strict, name, |units| {
            let (file, information) =
                self.open_relative(units, ACCESS, FILE_DIRECTORY_FILE, FILE_CREATE)?;
            let (file, warning) =
                postcheck(file, |file| self.check_created(file, true, information));
            Ok((
                Self {
                    file,
                    strict: warning.is_none(),
                },
                warning,
            ))
        })
    }

    fn open_relative(
        &self,
        units: Vec<u16>,
        access: u32,
        options: u32,
        disposition: u32,
    ) -> io::Result<(File, usize)> {
        self.open_shared(units, access, options, disposition, SHARE)
    }

    fn open_shared(
        &self,
        mut units: Vec<u16>,
        access: u32,
        options: u32,
        disposition: u32,
        share: u32,
    ) -> io::Result<(File, usize)> {
        let create = disposition == FILE_CREATE;
        let length = u16::try_from(units.len() * size_of::<u16>())
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let object_name = UNICODE_STRING {
            Length: length,
            MaximumLength: length,
            Buffer: units.as_mut_ptr(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: self.file.as_raw_handle(),
            ObjectName: ptr::from_ref(&object_name),
            // Request Windows case matching on create. Reads retain native spelling.
            Attributes: if create {
                OBJ_DONT_REPARSE | OBJ_CASE_INSENSITIVE
            } else if self.strict {
                OBJ_DONT_REPARSE
            } else {
                0
            },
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
                access,
                &attributes,
                &mut status_block,
                ptr::null(),
                FILE_ATTRIBUTE_NORMAL,
                share,
                disposition,
                options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                ptr::null(),
                0,
            )
        };
        if status < 0 {
            // SAFETY: This maps one status value and takes no pointers.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        if handle.is_null() || handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: The call succeeded, so it returned a new handle that nothing
        // else owns or closes.
        let file = File::from(unsafe { OwnedHandle::from_raw_handle(handle) });
        Ok((file, status_block.Information))
    }

    fn check_created(&self, file: &File, directory: bool, information: usize) -> io::Result<()> {
        const FILE_CREATED: usize = 2;
        let metadata = file.metadata()?;
        if information != FILE_CREATED
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || metadata.is_dir() != directory
            || (!directory
                && (!metadata.is_file() || metadata.len() != 0 || !Self::single_link(file)?))
            || !self.same_file_volume(file)?
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        identity(file)?;
        Ok(())
    }

    /// Read which folder this handle refers to, as [`identity`] does.
    pub fn identity(&self) -> io::Result<FileIdentity> {
        identity(&self.file)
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
                self.file.as_raw_handle(),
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

fn postcheck<T>(held: T, check: impl FnOnce(&T) -> io::Result<()>) -> (T, Option<io::Error>) {
    let warning = check(&held).err();
    (held, warning)
}

fn create_once<T>(
    strict: bool,
    name: &OsStr,
    attempt: impl FnOnce(Vec<u16>) -> io::Result<T>,
) -> io::Result<io::Result<T>> {
    Ok(attempt(creation_name(strict, name)?))
}

fn creation_name(strict: bool, name: &OsStr) -> io::Result<Vec<u16>> {
    if !strict {
        return Err(io::ErrorKind::Unsupported.into());
    }
    // At most 255 UTF-16 units, so the counted name always fits UNICODE_STRING.
    strict_name(name.to_str().ok_or(io::ErrorKind::InvalidInput)?)?;
    child_name(name)
}

fn single_link(info: &FILE_STANDARD_INFO) -> bool {
    !info.Directory && !info.DeletePending && info.NumberOfLinks == 1
}

// Inspect the raw spelling before Path can normalize dot components or separators.
fn strict_path(path: &Path) -> io::Result<(&str, impl Iterator<Item = &str>)> {
    let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let (drive, tail) = path
        .split_at_checked(3)
        .ok_or(io::ErrorKind::InvalidInput)?;
    if !drive.as_bytes()[0].is_ascii_alphabetic() || !drive.ends_with(r":\") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let names = tail.split_terminator('\\');
    for name in names.clone() {
        strict_name(name)?;
    }
    Ok((drive, names))
}

fn strict_name(name: &str) -> io::Result<()> {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.encode_utf16().count() > 255
        || name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

// A normalized volume GUID path excludes network shares. Require the drive
// handle itself to name the volume root, excluding drives mapped to subfolders.
const VOLUME_LEN: usize = 49;
fn volume(file: &File) -> io::Result<([u16; VOLUME_LEN], bool)> {
    let mut name = vec![0u16; 32768];
    // SAFETY: file stays open and name is writable for this many UTF-16 units.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            VOLUME_NAME_GUID,
        )
    } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= name.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    volume_prefix(&name[..len])
}

fn volume_prefix(name: &[u16]) -> io::Result<([u16; VOLUME_LEN], bool)> {
    let (prefix, rest) = name
        .split_first_chunk::<VOLUME_LEN>()
        .ok_or(io::ErrorKind::Unsupported)?;
    if !prefix[..11]
        .iter()
        .copied()
        .eq(r"\\?\Volume{".encode_utf16())
        || !prefix[47..].iter().copied().eq(r"}\".encode_utf16())
    {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok((*prefix, rest.is_empty()))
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
    let (name, remainder) = record.get(NAME..end)?.as_chunks::<2>();
    if name.is_empty() || !remainder.is_empty() {
        return None;
    }
    let next = match next {
        0 => None,
        // Moving past this record guarantees that parsing makes progress.
        next if next >= end && next < record.len() => Some(offset + next),
        _ => return None,
    };
    let units: Vec<u16> = name.iter().copied().map(u16::from_ne_bytes).collect();
    let name = OsString::from_wide(&units);
    Some((FolderEntry { name, attributes }, next))
}

#[cfg(test)]
mod tests;
