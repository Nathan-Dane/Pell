//! In-memory backend for deterministic file lifecycle tests.
use super::*;
#[derive(Clone, Copy)]
pub struct Fixture {
    /// Determine whether another spelling identifies the bound destination.
    pub same_destination: fn(&Path, &Path) -> io::Result<bool>,
    /// Compare a selected path with the object held at the last verified read or save.
    pub same_object: fn(&DiskVersion, &Path) -> io::Result<bool>,
    pub probe: fn(&Path) -> io::Result<DiskVersion>,
    /// Write the immutable prefix followed by the captured document chunks.
    pub create: fn(&Path, (&str, &TextSnapshot)) -> io::Result<DiskVersion>,
    pub replace: fn(&Path, &DiskVersion, (&str, &TextSnapshot)) -> io::Result<DiskVersion>,
}

impl Fixture {
    /// The simulated file is the generation at its path.
    pub(super) fn recheck(&self, path: &Path, held: &DiskVersion) -> Standing {
        match (self.probe)(path) {
            Ok(found) if found.generation() == held.generation() && found.text() == held.text() => {
                Standing::Same
            }
            Ok(_) => Standing::Changed,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Standing::Missing,
            Err(_) => Standing::Unknown,
        }
    }
}
