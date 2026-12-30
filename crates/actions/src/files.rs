//! Background file work. Callers authorize a destination before dispatch.
//! Native handles and version checks stay inside this boundary.
use crate::{OpenId, TextSnapshot, browse::PinnedFile};
use pell_storage::save;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

mod owners;
pub use owners::{HeldFile, HeldOwner};
// Checked worker path kept private until a host can reserve every affected tab.
#[allow(dead_code)]
mod relocate;
mod source;
#[cfg(feature = "test-support")]
pub use source::Script;
pub use source::{
    ByteSource, FileGeneration, HeldWindows, Opening, TextCheck, Unsafe, UnsafeKind, Window,
};
mod pages;
pub use pages::{PageReader, ReadError, SourcePage, SourceSpan};
mod resolve;
pub use resolve::{Intent, OpenTarget, Resolution, ResolveError};
#[cfg(feature = "test-support")]
mod fixture;
#[cfg(feature = "test-support")]
pub use fixture::Fixture;

/// A failed write retains whether publication may have begun.
#[derive(Debug)]
pub struct SaveError(save::SaveError);

impl SaveError {
    pub fn refused(error: io::Error) -> Self {
        Self(save::SaveError::Refused(error))
    }

    pub fn unclear(error: io::Error) -> Self {
        Self(save::SaveError::Unclear(error))
    }

    pub fn kind(&self) -> io::ErrorKind {
        self.0.kind()
    }

    pub fn may_have_published(&self) -> bool {
        self.0.may_have_published()
    }
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self(error.into())
    }
}

impl From<SaveError> for io::Error {
    fn from(error: SaveError) -> Self {
        error.0.into()
    }
}

pub fn suggest_copy(path: &Path) -> Option<(PathBuf, Option<String>)> {
    save::suggest_copy(path)
}

/// A clone shares the exact capture, including its held file identity.
#[derive(Clone)]
pub struct DiskVersion(Arc<Evidence>);

enum Evidence {
    Native(save::Version),
    #[cfg(feature = "test-support")]
    Fixture(Arc<str>, u64, bool),
}

impl DiskVersion {
    /// Bind an editable version only through the pin's checked descent.
    pub fn bind(pin: &PinnedFile) -> io::Result<Self> {
        pin.listed().bind().map(Self::native)
    }

    fn native(version: save::Version) -> Self {
        Self(Arc::new(Evidence::Native(version)))
    }
    fn version(&self) -> io::Result<&save::Version> {
        match &*self.0 {
            Evidence::Native(version) => Ok(version),
            #[cfg(feature = "test-support")]
            Evidence::Fixture(..) => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
    pub fn text(&self) -> &str {
        match &*self.0 {
            Evidence::Native(version) => version.text(),
            #[cfg(feature = "test-support")]
            Evidence::Fixture(text, ..) => text,
        }
    }

    /// True only when this save verified the bytes and its syncs succeeded.
    /// On Windows this confirms a file flush, without a power-loss guarantee.
    pub fn is_settled(&self) -> bool {
        match &*self.0 {
            Evidence::Native(version) => version.is_settled(),
            #[cfg(feature = "test-support")]
            Evidence::Fixture(_, _, settled) => *settled,
        }
    }
    fn same_held(&self, other: &Self) -> io::Result<bool> {
        #[cfg(feature = "test-support")]
        if self.generation().is_some() && other.generation().is_some() {
            // Fixture generations are local to a path. The backend decides
            // aliases in Resolution. Only a shared capture proves more here.
            return Ok(self.same_capture(other));
        }
        self.version()?.same_held(other.version()?)
    }

    pub fn same_capture(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    /// Compare the held files, by any name. An error leaves the match unknown,
    /// and scripted evidence always gives one. A match never permits a write.
    fn same_listed(&self, pin: &PinnedFile) -> io::Result<bool> {
        self.version()?.same_listed(pin.listed())
    }
}

#[cfg(feature = "test-support")]
impl DiskVersion {
    pub fn fixture(text: impl Into<Arc<str>>, generation: u64) -> Self {
        Self(Arc::new(Evidence::Fixture(text.into(), generation, false)))
    }
    pub fn settled_fixture(text: impl Into<Arc<str>>, generation: u64) -> Self {
        Self(Arc::new(Evidence::Fixture(text.into(), generation, true)))
    }
    pub fn generation(&self) -> Option<&u64> {
        match &*self.0 {
            Evidence::Fixture(_, id, _) => Some(id),
            Evidence::Native(_) => None,
        }
    }
}

/// What a read showed about a held version. It never grants a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The same file has the same bytes, access and supported metadata.
    Same,
    /// Another item is in its place, or the bytes differ.
    Changed,
    Missing,
    /// The read proved none of these.
    Unknown,
}

impl Standing {
    fn native(found: save::Standing) -> Self {
        match found {
            save::Standing::Same => Self::Same,
            save::Standing::Changed => Self::Changed,
            save::Standing::Missing => Self::Missing,
            save::Standing::Unknown => Self::Unknown,
        }
    }
}

/// Production has a single backend. Only test builds can inject a fake disk.
#[derive(Clone, Copy)]
pub enum CheckedFiles {
    Native,
    #[cfg(feature = "test-support")]
    Fixture(Fixture),
    #[cfg(feature = "test-support")]
    CreateOnly(fn(&Path, &str) -> io::Result<()>),
}

type CreateOnly = fn(&Path, &str) -> io::Result<()>;
impl CheckedFiles {
    /// An unversioned fixture can create a copy but never bind it.
    pub fn create_only(self) -> Option<CreateOnly> {
        match self {
            #[cfg(feature = "test-support")]
            Self::CreateOnly(create) => Some(create),
            _ => None,
        }
    }

    pub fn probe(self, path: &Path) -> io::Result<DiskVersion> {
        match self {
            Self::Native => save::probe(path).map(DiskVersion::native),
            #[cfg(feature = "test-support")]
            Self::Fixture(f) => (f.probe)(path),
            #[cfg(feature = "test-support")]
            Self::CreateOnly(_) => Err(io::ErrorKind::Unsupported.into()),
        }
    }

    /// Compare a held version with its path, without asking for write access or
    /// waiting for a save. Run on a worker. The answer never authorizes a write.
    pub fn recheck(self, path: &Path, held: &DiskVersion) -> Standing {
        match self {
            Self::Native => held.version().map_or(Standing::Unknown, |held| {
                Standing::native(save::recheck(path, held))
            }),
            #[cfg(feature = "test-support")]
            Self::Fixture(f) => f.recheck(path, held),
            #[cfg(feature = "test-support")]
            Self::CreateOnly(_) => Standing::Unknown,
        }
    }

    pub fn same_destination(self, bound: &Path, path: &Path) -> io::Result<bool> {
        match self {
            Self::Native => save::same_destination(bound, path),
            #[cfg(feature = "test-support")]
            Self::Fixture(f) => (f.same_destination)(bound, path),
            #[cfg(feature = "test-support")]
            Self::CreateOnly(_) => Ok(bound == path),
        }
    }

    /// Whether a new destination can be compared at all, apart from any tab.
    fn check_target(self, path: &Path) -> Result<(), SaveError> {
        match self {
            Self::Native => save::check_target(path).map_err(SaveError::refused),
            #[cfg(feature = "test-support")]
            Self::Fixture(_) | Self::CreateOnly(_) => Ok(()),
        }
    }

    fn same_object(self, version: &DiskVersion, path: &Path) -> io::Result<bool> {
        match self {
            Self::Native => version.version()?.same_object(path),
            #[cfg(feature = "test-support")]
            Self::Fixture(f) => (f.same_object)(version, path),
            #[cfg(feature = "test-support")]
            Self::CreateOnly(_) => Ok(false),
        }
    }

    /// Whether an Open of this path reads the held object, even through links.
    /// This only finds the item that has it. A write uses [`Self::same_object`].
    fn same_read(self, version: &DiskVersion, path: &Path) -> io::Result<bool> {
        match self {
            Self::Native => version.version()?.same_read(path),
            #[cfg(feature = "test-support")]
            Self::Fixture(_) | Self::CreateOnly(_) => self.same_object(version, path),
        }
    }

    pub fn publish<'a>(
        self,
        path: &'a Path,
        expected: Option<&'a DiskVersion>,
        parts: (&'a str, &'a TextSnapshot),
    ) -> Publication<'a> {
        Publication {
            backend: self,
            path,
            expected,
            parts,
        }
    }
}

/// A missing expectation means exclusive creation. Replacement always
/// checks the held version, even if the new content is byte-identical.
pub struct Publication<'a> {
    backend: CheckedFiles,
    path: &'a Path,
    expected: Option<&'a DiskVersion>,
    parts: (&'a str, &'a TextSnapshot),
}

impl Publication<'_> {
    pub fn execute(self) -> Result<DiskVersion, SaveError> {
        let Self {
            backend,
            path,
            expected,
            parts,
        } = self;
        match backend {
            CheckedFiles::Native => match expected {
                Some(version) => save::replace_snapshot(path, version.version()?, parts.0, parts.1),
                None => save::create_snapshot(path, parts.0, parts.1),
            }
            .map(DiskVersion::native)
            .map_err(SaveError),
            #[cfg(feature = "test-support")]
            CheckedFiles::Fixture(f) => match expected {
                Some(version) => (f.replace)(path, version, parts),
                None => (f.create)(path, parts),
            }
            .map_err(Into::into),
            #[cfg(feature = "test-support")]
            CheckedFiles::CreateOnly(_) => Err(io::Error::from(io::ErrorKind::Unsupported).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "test-support")]
    #[test]
    fn only_a_settled_fixture_confirms_a_save() {
        let ordinary = DiskVersion::fixture("body", 1);
        let saved = DiskVersion::settled_fixture("body", 1);
        assert!(!ordinary.is_settled());
        assert!(saved.clone().is_settled());
        assert_eq!(ordinary.generation(), saved.generation());
        assert!(!ordinary.same_capture(&saved));
    }

    #[cfg(feature = "test-support")]
    #[test]
    fn simulated_evidence_cannot_authorize_native_replacement() {
        let version = DiskVersion::fixture("body", 1);
        let document = pell_document::Document::new("edited");
        let result = CheckedFiles::Native
            .publish(Path::new(""), Some(&version), ("", document.content()))
            .execute();
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput));
    }

    #[cfg(windows)]
    #[test]
    fn save_as_reports_a_sharing_violation_on_the_chosen_target() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("chosen");
        let _held = std::fs::File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)?;
        let result = Resolution::new(&path, &[], Intent::Write { bound: None })
            .execute(CheckedFiles::Native);
        assert!(matches!(
            result,
            Err(ResolveError::Target(io::ErrorKind::ResourceBusy))
        ));
        Ok(())
    }

    #[test]
    fn native_capture_shares_bytes_but_reopening_is_distinct() -> io::Result<()> {
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-capture-{}", std::process::id()));
        let original = "\u{feff}港\r\n🌱\re\u{301}\n";
        {
            let document = pell_document::Document::new(original);
            let saved = CheckedFiles::Native
                .publish(&path, None, ("", document.content()))
                .execute()?;
            assert_eq!(saved.is_settled(), saved.version()?.is_settled());
            let disk = CheckedFiles::Native.probe(&path)?;
            assert!(!disk.is_settled());
            assert_eq!(disk.text(), original);
            assert!(std::ptr::eq(disk.text(), disk.version()?.text()));
            assert!(disk.same_capture(&disk.clone()));
            assert!(!disk.same_capture(&CheckedFiles::Native.probe(&path)?));
        }
        std::fs::remove_file(path)
    }
}
