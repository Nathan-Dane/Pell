use super::{EDITABLE_LIMIT, MAX_READ_LIMIT, MIN_READ_LIMIT, Page, boundary, read_from};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

const WINDOW: usize = 8192;
const OVERLAP: usize = 3;
const _: () = assert!(WINDOW >= MIN_READ_LIMIT && WINDOW <= MAX_READ_LIMIT && WINDOW > OVERLAP);

#[derive(Debug)]
pub enum Failure {
    Unsupported,
    Changed,
    Io(std::io::Error),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// An open file for a user-selected path or a listed file. Run open and page off
/// the input thread. Replacement leaves us reading the original handle. Length and
/// modification time detect common in-place changes, not a frozen snapshot.
pub struct Reader {
    file: File,
    stamp: (u64, SystemTime),
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self, Failure> {
        // Avoid opening obvious devices and blocking on a named pipe. Check
        // again on the handle because the path can change during open.
        if !fs::metadata(path)?.is_file() {
            return Err(Failure::Unsupported);
        }
        Self::open_after_preflight(path)
    }

    fn open_after_preflight(path: &Path) -> Result<Self, Failure> {
        let mut options = File::options();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // A FIFO or terminal can replace the regular file before open.
            // Don't wait for a writer or acquire a controlling terminal.
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        Self::from_file(options.open(path)?)
    }

    /// The handle can share its cursor, which paging neither uses nor trusts.
    pub(crate) fn from_file(file: File) -> Result<Self, Failure> {
        let stamp = stamp(&file)?;
        Ok(Self { file, stamp })
    }

    /// Zero-based pages. Adjacent windows overlap by three bytes, so each
    /// can independently recover the same scalar boundary in either direction.
    /// A complete first page can hold up to the edit limit for safe UTF-8.
    pub fn page(&mut self, index: u64) -> Result<Page, Failure> {
        let start = index
            .checked_mul((WINDOW - OVERLAP) as u64)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        if stamp(&self.file)? != self.stamp {
            return Err(Failure::Changed);
        }
        let mut page = self.read(index, start)?;
        if stamp(&self.file)? != self.stamp {
            return Err(Failure::Changed);
        }
        if index != 0 {
            if page.bytes.len() <= OVERLAP {
                return Err(Failure::Changed);
            }
            let skip = boundary(&page.bytes, OVERLAP);
            page.bytes.drain(..skip);
            page.offset += skip as u64;
        }
        page.stamped_len = Some(self.stamp.0);
        Ok(page)
    }

    fn read(&mut self, index: u64, start: u64) -> Result<Page, Failure> {
        let len = self.stamp.0;
        let mut source = At {
            file: &self.file,
            offset: 0,
        };
        if index == 0 && len > WINDOW as u64 && len <= EDITABLE_LIMIT as u64 {
            let complete = read_from(&mut source, 0, len as usize)?;
            if !complete.more
                && complete.bytes.len() as u64 == len
                && complete.safe_text().is_some()
            {
                return Ok(complete);
            }
        }
        Ok(read_from(&mut source, start, WINDOW)?)
    }
}

/// Reads at its own offset instead of the cursor that cloned handles share.
struct At<'a> {
    file: &'a File,
    offset: u64,
}

impl Read for At<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let count = std::os::unix::fs::FileExt::read_at(self.file, buf, self.offset)?;
        #[cfg(windows)]
        let count = std::os::windows::fs::FileExt::seek_read(self.file, buf, self.offset)?;
        self.offset += count as u64;
        Ok(count)
    }
}

impl Seek for At<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let SeekFrom::Start(offset) = from else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        self.offset = offset;
        Ok(offset)
    }
}

fn stamp(file: &File) -> Result<(u64, SystemTime), Failure> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Failure::Unsupported);
    }
    Ok((metadata.len(), metadata.modified()?))
}

#[cfg(all(test, unix))]
#[test]
fn fifo_after_preflight_is_rejected_without_a_writer() -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    let path = std::env::temp_dir().join(format!("pell-fifo-{}", std::process::id()));
    assert!(Command::new("mkfifo").arg(&path).status()?.success());

    // Start exactly after the path check, with the replacement already in place.
    let (send, receive) = mpsc::channel();
    let fifo = path.clone();
    std::thread::spawn(move || {
        let _ = send.send(Reader::open_after_preflight(&fifo));
    });
    let result = receive.recv_timeout(Duration::from_secs(5));
    if result.is_err() {
        // Release a regressed blocking open without ever blocking the test.
        let _ = File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path);
    }
    fs::remove_file(path)?;
    assert!(matches!(result, Ok(Err(Failure::Unsupported))));
    Ok(())
}
