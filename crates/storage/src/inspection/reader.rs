use super::{EDITABLE_LIMIT, MAX_READ_LIMIT, MIN_READ_LIMIT, Page, boundary};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub const WINDOW: usize = 8192;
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

type Stamp = (u64, SystemTime);
type ReadAt = dyn Fn(u64, &mut [u8]) -> Result<usize, Failure> + Send + Sync;

#[derive(Clone, Debug)]
pub struct Window {
    pub offset: u64,
    pub bytes: Arc<[u8]>,
    pub more: bool,
}

#[derive(Clone, Debug)]
pub struct Opening {
    pub window: Window,
    pub len: u64,
}

struct First {
    opening: Opening,
    page_end: usize,
}

/// Clones share a held file and a single pending first page. Replacement
/// leaves us reading the original handle. Run all reads off the input thread.
#[derive(Clone)]
pub struct Reader(Arc<Held>);

struct Held {
    file: Option<Arc<File>>,
    read: Box<ReadAt>,
    current: Box<dyn Fn() -> Result<Stamp, Failure> + Send + Sync>,
    stamp: Stamp,
    first: Mutex<Option<First>>,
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
        let file = Arc::new(file);
        let held = file.clone();
        Self::with_file(
            Some(file.clone()),
            move || stamp(&held),
            move |offset, bytes| {
                let mut source = At {
                    file: &file,
                    offset,
                };
                Ok(super::read_until_eof(&mut source, bytes)?)
            },
        )
    }

    /// Both operations must refer to the same held object. Read until the
    /// buffer is full or EOF is observed, returning the number of bytes read.
    pub fn from_source(
        current: impl Fn() -> Result<Stamp, Failure> + Send + Sync + 'static,
        read: impl Fn(u64, &mut [u8]) -> Result<usize, Failure> + Send + Sync + 'static,
    ) -> Result<Self, Failure> {
        Self::with_file(None, current, read)
    }

    /// Compare the file being paged, including while a page is in flight.
    pub fn same_listed(&self, listed: &crate::listing::ListedFile) -> io::Result<bool> {
        let file = self.0.file.as_ref().ok_or(io::ErrorKind::Unsupported)?;
        listed.matches_handle(&crate::handle::Handle::strict(file.try_clone()?)?)
    }

    fn with_file(
        file: Option<Arc<File>>,
        current: impl Fn() -> Result<Stamp, Failure> + Send + Sync + 'static,
        read: impl Fn(u64, &mut [u8]) -> Result<usize, Failure> + Send + Sync + 'static,
    ) -> Result<Self, Failure> {
        let stamp = current()?;
        Ok(Self(Arc::new(Held {
            file,
            read: Box::new(read),
            current: Box::new(current),
            stamp,
            first: Mutex::new(None),
        })))
    }

    fn verify(&self) -> Result<(), Failure> {
        if (self.0.current)()? != self.0.stamp {
            return Err(Failure::Changed);
        }
        Ok(())
    }

    fn read(&self, offset: u64, limit: usize) -> Result<Vec<u8>, Failure> {
        self.verify()?;
        let Some(remaining) = self.0.stamp.0.checked_sub(offset) else {
            return Ok(Vec::new());
        };
        // A regular file can report a length of zero and still yield data.
        // Require an observed EOF before certifying even an empty result.
        let expected = remaining.min(limit as u64) as usize;
        let probe = usize::from(remaining <= limit as u64);
        let mut bytes = vec![0; expected + probe];
        let result = (self.0.read)(offset, &mut bytes);
        self.verify()?;
        match result {
            Ok(n) if n == expected => bytes.truncate(n),
            Ok(_) => return Err(Failure::Changed),
            Err(Failure::Io(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(Failure::Changed);
            }
            Err(error) => return Err(error),
        }
        Ok(bytes)
    }

    /// The entire file through the editing limit, otherwise one logical
    /// window. Only paging uses the three extra bytes from the same read.
    pub fn opening(&self) -> Result<Opening, Failure> {
        let first = self.first()?;
        let opening = first.opening.clone();
        *self.0.first.lock().expect("first page") = Some(first);
        Ok(opening)
    }

    fn first(&self) -> Result<First, Failure> {
        let len = self.0.stamp.0;
        let more = len > EDITABLE_LIMIT as u64;
        let mut bytes = self.read(0, if more { WINDOW + OVERLAP } else { len as usize })?;
        let page_end = if bytes.len() > WINDOW {
            boundary(&bytes, WINDOW)
        } else {
            bytes.len()
        };
        if more {
            bytes.truncate(WINDOW);
        }
        let window = Window {
            offset: 0,
            bytes: bytes.into(),
            more,
        };
        Ok(First {
            opening: Opening { window, len },
            page_end,
        })
    }

    /// Untrimmed bytes at an absolute offset. At or beyond EOF return an empty final window.
    pub fn window(&self, offset: u64) -> Result<Window, Failure> {
        let bytes = self.read(offset, WINDOW)?;
        let more = offset + (bytes.len() as u64) < self.0.stamp.0;
        Ok(Window {
            offset,
            bytes: bytes.into(),
            more,
        })
    }

    /// Adjacent pages overlap by three bytes before scalar boundary trimming.
    pub fn page(&mut self, index: u64) -> Result<Page, Failure> {
        let len = self.0.stamp.0;
        if index == 0 {
            let cached = self.0.first.lock().expect("first page").take();
            let first = match cached {
                Some(first) => {
                    self.verify()?;
                    first
                }
                None => self.first()?,
            };
            let window = first.opening.window;
            let mut page = Page {
                offset: 0,
                bytes: window.bytes.to_vec(),
                more: window.more,
                stamped_len: Some(len),
            };
            if page.more || (page.bytes.len() > WINDOW && page.safe_text().is_none()) {
                page.bytes.truncate(first.page_end);
                page.more = true;
            }
            return Ok(page);
        }
        let start = index
            .checked_mul((WINDOW - OVERLAP) as u64)
            .filter(|start| start.checked_add((WINDOW + OVERLAP) as u64).is_some())
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut bytes = self.read(start, WINDOW + OVERLAP)?;
        if bytes.len() <= OVERLAP {
            return Err(Failure::Changed);
        }
        let more = bytes.len() > WINDOW;
        if more {
            bytes.truncate(boundary(&bytes, WINDOW));
        }
        let skip = boundary(&bytes, OVERLAP);
        bytes.drain(..skip);
        Ok(Page {
            offset: start + skip as u64,
            bytes,
            more,
            stamped_len: Some(len),
        })
    }
}

fn stamp(file: &File) -> Result<Stamp, Failure> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Failure::Unsupported);
    }
    Ok((metadata.len(), metadata.modified()?))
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
