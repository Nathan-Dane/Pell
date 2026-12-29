//! A single immutable archive of already retained versions in commit order.
//! Only disposable fixtures can issue an archive. Its live pin and expected
//! checksum survive closing and reopening a reader, not process restart.
//! CRC-32 detects accidental damage only.

use crate::{crc32, handle::Handle};
use pell_document::{EDITABLE_LIMIT, is_raw_control};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::MetadataExt;

const NAME: &str = "versions";
const TAG: &[u8; 4] = b"PH01";

pub struct Archive {
    root: File,
    pin: Handle,
    lineage: [u8; 16],
    count: usize,
    length: usize,
    checksum: u32,
    _directory: tempfile::TempDir,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VersionId {
    lineage: [u8; 16],
    index: usize,
}

pub struct Version {
    pub id: VersionId,
    pub saved_seconds: u64,
    pub text: String,
}

fn private(file: &File, directory: bool) -> io::Result<()> {
    let meta = file.metadata()?;
    let expected_kind = if directory {
        meta.is_dir()
    } else {
        meta.is_file() && meta.nlink() == 1
    };
    if !expected_kind || meta.mode() & 0o077 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    pell_file_metadata::check_private(file)
}

fn reopen(root: &File, pin: &Handle) -> io::Result<Handle> {
    private(root, true)?;
    let named = statat(root, NAME, AtFlags::SYMLINK_NOFOLLOW)?;
    let held = rustix::fs::fstat(pin.as_file())?;
    if FileType::from_raw_mode(named.st_mode) != FileType::RegularFile
        || (named.st_dev, named.st_ino) != (held.st_dev, held.st_ino)
    {
        return Err(ErrorKind::InvalidData.into());
    }
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = Handle::strict(openat(root, NAME, flags, Mode::empty())?.into())?;
    if !file.same(pin)? {
        return Err(ErrorKind::InvalidData.into());
    }
    private(file.as_file(), false)?;
    Ok(file)
}

fn take<const N: usize>(input: &mut &[u8]) -> io::Result<[u8; N]> {
    let (field, rest) = input.split_at_checked(N).ok_or(ErrorKind::InvalidData)?;
    *input = rest;
    field.try_into().map_err(|_| ErrorKind::InvalidData.into())
}

fn valid(text: &str) -> bool {
    text.len() <= EDITABLE_LIMIT && !text.chars().any(is_raw_control)
}

impl Archive {
    /// Reopen off the input thread. Verify the complete bounded buffer before
    /// exposing any record, including when only metadata was requested.
    pub fn read(&self) -> io::Result<Vec<Version>> {
        let file = reopen(&self.root, &self.pin)?;
        let mut bytes = Vec::with_capacity(self.length);
        file.as_file()
            .take(self.length as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() != self.length || crc32(&bytes) != self.checksum {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut input = bytes.as_slice();
        if &take::<4>(&mut input)? != TAG
            || take::<16>(&mut input)? != self.lineage
            || u32::from_le_bytes(take(&mut input)?) as usize != self.count
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut versions = Vec::with_capacity(self.count);
        for index in 0..self.count {
            let saved_seconds = u64::from_le_bytes(take(&mut input)?);
            let len = u32::from_le_bytes(take(&mut input)?) as usize;
            let (body, rest) = input.split_at_checked(len).ok_or(ErrorKind::InvalidData)?;
            let text = str::from_utf8(body).map_err(|_| ErrorKind::InvalidData)?;
            if !valid(text) {
                return Err(ErrorKind::InvalidData.into());
            }
            versions.push(Version {
                id: VersionId {
                    lineage: self.lineage,
                    index,
                },
                saved_seconds,
                text: text.to_owned(),
            });
            input = rest;
        }
        if !input.is_empty() {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(versions)
    }

    /// Seed an isolated inventory, without simulating saves or pruning.
    #[cfg(feature = "test-support")]
    pub fn fixture(rows: &[(u64, &str)]) -> io::Result<Self> {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        if rows.len() > super::Retention::default().per_file.get()
            || rows.iter().any(|(_, text)| !valid(text))
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        let mut lineage = [0; 16];
        getrandom::fill(&mut lineage).map_err(|_| ErrorKind::Other)?;
        let mut bytes = TAG.to_vec();
        bytes.extend(lineage);
        bytes.extend((rows.len() as u32).to_le_bytes());
        for &(time, text) in rows {
            bytes.extend(time.to_le_bytes());
            bytes.extend((text.len() as u32).to_le_bytes());
            bytes.extend(text.as_bytes());
        }
        let directory = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let root: File = rustix::fs::open(
            directory.path(),
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
        private(&root, true)?;
        let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
        let writer = Handle::strict(openat(&root, NAME, flags, Mode::RUSR | Mode::WUSR)?.into())?;
        private(writer.as_file(), false)?;
        writer.as_file().write_all(&bytes)?;
        writer.as_file().sync_all()?;
        root.sync_all()?;
        let pin = reopen(&root, &writer)?;
        drop(writer);
        let archive = Self {
            root,
            pin,
            lineage,
            count: rows.len(),
            length: bytes.len(),
            checksum: crc32(&bytes),
            _directory: directory,
        };
        archive.read()?;
        Ok(archive)
    }

    #[cfg(feature = "test-support")]
    pub fn fixture_path(&self) -> std::path::PathBuf {
        self._directory.path().join(NAME)
    }
}
