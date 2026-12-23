use super::{Arc, ReadError, inspection};
use std::sync::Mutex;
use std::time::SystemTime;

type Supply = dyn Fn(u64, usize) -> Result<Vec<u8>, ReadError> + Send + Sync;

/// Records physical requests before invoking the callback, which may block
/// or fail independently for each offset. A short reply signals EOF.
#[derive(Clone)]
pub struct Script {
    len: u64,
    requests: Arc<Mutex<Vec<(u64, usize)>>>,
    supply: Arc<Supply>,
}

impl Script {
    pub fn new(
        len: u64,
        supply: impl Fn(u64, usize) -> Result<Vec<u8>, ReadError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            len,
            requests: Arc::default(),
            supply: Arc::new(supply),
        }
    }

    pub fn requests(&self) -> Vec<(u64, usize)> {
        self.requests.lock().expect("read requests").clone()
    }
    pub(in crate::files) fn open(&self) -> Result<inspection::Reader, inspection::Failure> {
        let script = self.clone();
        let len = self.len;
        inspection::Reader::from_source(
            move || Ok((len, SystemTime::UNIX_EPOCH)),
            move |offset, bytes| script.read_at(offset, bytes),
        )
    }

    fn read_at(&self, offset: u64, bytes: &mut [u8]) -> Result<usize, inspection::Failure> {
        use inspection::Failure;
        self.requests
            .lock()
            .expect("read requests")
            .push((offset, bytes.len()));
        let supplied = (self.supply)(offset, bytes.len()).map_err(|error| match error {
            ReadError::Changed => Failure::Changed,
            ReadError::Unsupported => Failure::Unsupported,
            ReadError::Failed => Failure::Io(std::io::Error::other("scripted failure")),
        })?;
        if supplied.len() > bytes.len() {
            return Err(Failure::Changed);
        }
        bytes[..supplied.len()].copy_from_slice(&supplied);
        Ok(supplied.len())
    }
}
