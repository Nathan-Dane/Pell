//! Checked disk versions for bounded UTF-8 notes.
use crate::handle::Handle;
use crate::inspection::{EDITABLE_LIMIT, is_raw_control};
use pell_document::TextSnapshot;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::ffi::CString;
use std::fmt;
use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

mod listed;
mod lock;
mod relocate;
pub use relocate::{Relocation, relocate};
mod standing;
pub use standing::{Standing, recheck};

// Serialize publishers in this process, including create-only Save As.
static SAVES: Mutex<()> = Mutex::new(());

fn identity(path: &Path) -> io::Result<Option<Handle>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Ok(meta) if !meta.is_file() || is_link(&meta) => {
            return Err(ErrorKind::Unsupported.into());
        }
        result => result?,
    };
    Handle::from_file(no_follow_options().open(path)?).map(Some)
}

/// Refuse a chosen destination that is a link or another special item, or that
/// cannot be read to identify it. A missing file is fine. Nothing here grants a
/// write.
pub fn check_target(selected: &Path) -> io::Result<()> {
    parent_path(selected)?;
    identity(selected).map(drop)
}

/// Save As must not exchange a conflicted binding for a fresh version of
/// the same file through a different spelling of the name.
pub fn same_destination(bound: &Path, selected: &Path) -> io::Result<bool> {
    parent_path(bound)?;
    let dir = parent_path(selected)?;
    if bound == selected {
        return Ok(true);
    }
    same_destination_held(bound, identity(selected)?.as_ref(), selected, || {
        directory(dir)
    })
}

/// Resolve the binding afresh. Callers with a held selection can supply its
/// parent by reference. Path callers need only open it for a missing leaf.
pub(crate) fn same_destination_held<P: std::borrow::Borrow<Handle>>(
    bound: &Path,
    selected: Option<&Handle>,
    spelling: &Path,
    selected_parent: impl FnOnce() -> io::Result<P>,
) -> io::Result<bool> {
    let dir = parent_path(bound)?;
    if bound == spelling {
        return Ok(true);
    }
    if let Some(target) = selected
        && let Some(original) = identity(bound)?
    {
        return original.same(target);
    }
    // A missing leaf has no handle. Preserve the existing conservative
    // spelling check for a deleted destination on case-insensitive volumes.
    #[cfg(any(windows, target_os = "macos"))]
    if let (Some(left), Some(leaf)) = (bound.file_name(), spelling.file_name())
        && left.to_string_lossy().to_uppercase() == leaf.to_string_lossy().to_uppercase()
    {
        let parent = match directory(dir) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            other => other?,
        };
        return parent.same(selected_parent()?.borrow());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = (dir, selected_parent);
    Ok(false)
}

/// Exact admitted bytes (including a BOM) and the handles that identify their
/// destination. Keep the handles live to prevent recycling their identities.
#[derive(Clone)]
pub struct Version {
    path: PathBuf,
    text: Arc<str>,
    settled: bool,
    parent: Arc<Handle>,
    file: Arc<Handle>,
    #[cfg(windows)]
    security: Arc<[u8]>,
    #[cfg(windows)]
    zone: Option<Arc<[u8]>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    attributes: Arc<Attributes>,
    access: Access,
}

impl Version {
    /// Only a save can confirm its own syncs. A read carries no such evidence.
    pub fn is_settled(&self) -> bool {
        self.settled
    }

    fn settle(mut self, writer: &File, staged: bool) -> io::Result<Self> {
        // A stage was synced before publication. Windows cannot sync the
        // read-only parent, so flush the writable handle under the new name.
        let synced = (cfg!(unix) && staged) || sync_saved(writer).is_ok();
        #[cfg(unix)]
        {
            self.settled = sync_saved(self.parent.as_file()).is_ok() && synced;
        }
        #[cfg(windows)]
        {
            self.settled = synced;
            capture(
                &self.path,
                parent_path(&self.path)?,
                &self.parent,
                Some(Expectation::Held(&Expected::original(&self))),
                EDITABLE_LIMIT,
            )?;
        }
        Ok(self)
    }

    /// Whether a listed read refers to this open object, even after a rename.
    /// Run on a worker. An identity query failure leaves the match unresolved.
    /// This neither checks the current destination nor authorizes a write.
    pub fn same_listed(&self, listed: &crate::listing::ListedFile) -> io::Result<bool> {
        listed.matches_handle(&self.file)
    }

    /// Compare with the held object even after its original name was replaced.
    /// This is routing evidence only. A write still needs a checked destination.
    pub fn same_object(&self, selected: &Path) -> io::Result<bool> {
        parent_path(selected)?;
        identity(selected)?.map_or(Ok(false), |file| file.same(&self.file))
    }

    /// Whether reading `selected` reaches the held object, even through links.
    /// Use this only to find the session that already has the file. Every write
    /// goes through [`Self::same_object`] and refuses links.
    pub fn same_read(&self, selected: &Path) -> io::Result<bool> {
        if !selected.is_absolute() {
            return Err(ErrorKind::InvalidInput.into());
        }
        // Like an inspection, do not open a device or wait on a pipe.
        if !fs::metadata(selected)?.is_file() {
            return Ok(false);
        }
        let mut options = File::options();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        Handle::from_file(options.open(selected)?)?.same(&self.file)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Share the captured bytes without copying them or granting write authority.
    pub fn shared_text(&self) -> Arc<str> {
        Arc::clone(&self.text)
    }
}

impl fmt::Debug for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Version").finish_non_exhaustive()
    }
}

/// Read an existing editable note. Like the save operations, run off the input
/// thread. Concurrent edits can invalidate the result as soon as it is captured.
pub fn probe(path: &Path) -> io::Result<Version> {
    probe_within(path, EDITABLE_LIMIT)
}

/// Like [probe], for a caller with a smaller limit. A file longer than
/// `max_bytes` is refused as invalid before its contents are read, so at most
/// `max_bytes + 1` bytes are read. The limit never exceeds [EDITABLE_LIMIT].
pub fn probe_within(path: &Path, max_bytes: usize) -> io::Result<Version> {
    let dir = parent_path(path)?;
    let parent = Arc::new(directory(dir)?);
    let captured = capture(path, dir, &parent, None, max_bytes.min(EDITABLE_LIMIT))?;
    let text = String::from_utf8(captured.bytes).map_err(|_| ErrorKind::InvalidData)?;
    SaveText::Flat(&text).validate()?;
    Ok(Version {
        path: path.into(),
        text: text.into(),
        settled: false,
        parent,
        #[cfg(windows)]
        security: captured.windows.security.into(),
        #[cfg(windows)]
        zone: captured.windows.zone.map(Into::into),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        attributes: Arc::new(captured.attributes),
        file: Arc::new(captured.file),
        access: access(&captured.metadata),
    })
}

/// Check the expected path, identity, exact bytes and permissions. An unchanged
/// save still checks disk. A changed save syncs a sibling file, then publishes
/// it by rename. The last check and rename are separate OS operations, so an
/// external writer can still race between them. See [Version::is_settled]
/// for sync confirmation. A replacement that cannot keep the original's
/// access rules and supported metadata is refused.
pub fn replace(path: &Path, expected: &Version, text: &str) -> io::Result<Version> {
    replace_checked(path, expected, SaveText::Flat(text), |_| Ok(()))
}

/// Like [replace], coordinating changes across settings writers. Only a
/// changed replacement takes the persistent empty `<name>.lock` sibling.
/// A busy lock returns [TryLockError::WouldBlock]. Reread before retrying.
///
/// The host must reserve the name in a dedicated per-user directory on a
/// local filesystem supporting file locks. Network and synced folders are
/// unsupported. Writers bypassing this protocol can still race the rename.
pub fn replace_settings(
    path: &Path,
    expected: &Version,
    text: &str,
) -> Result<Version, TryLockError> {
    replace_with_writer(
        path,
        expected,
        SaveText::Flat(text),
        Coordination::Settings,
        write_stage,
        |_| Ok(()),
    )
}

enum Coordination {
    Process,
    Settings,
}

/// Preserve the publication boundary even through the shared settings writer
/// and its io::Error / TryLockError conversions.
#[derive(Debug)]
struct Publishing(io::Error);

impl fmt::Display for Publishing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Publishing {}

#[derive(Debug)]
pub enum SaveError {
    Refused(io::Error),
    Unclear(io::Error),
}

impl SaveError {
    pub fn cause(&self) -> &io::Error {
        match self {
            Self::Refused(error) | Self::Unclear(error) => error,
        }
    }

    pub fn kind(&self) -> ErrorKind {
        // Windows sharing and lock violations may otherwise become generic
        // access failures. Classify them before either publication outcome.
        #[cfg(windows)]
        if matches!(self.cause().raw_os_error(), Some(32 | 33)) {
            return ErrorKind::ResourceBusy;
        }
        self.cause().kind()
    }

    pub fn may_have_published(&self) -> bool {
        matches!(self, Self::Unclear(_))
    }
}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        match error.downcast::<Publishing>() {
            Ok(Publishing(error)) => Self::Unclear(error),
            Err(error) => Self::Refused(error),
        }
    }
}

impl From<SaveError> for io::Error {
    fn from(error: SaveError) -> Self {
        match error {
            SaveError::Refused(error) => error,
            SaveError::Unclear(error) => io::Error::new(error.kind(), Publishing(error)),
        }
    }
}

/// Like [replace], with an empty or UTF-8 BOM prefix and frozen document chunks.
pub fn replace_snapshot(
    path: &Path,
    expected: &Version,
    prefix: &str,
    content: &TextSnapshot,
) -> Result<Version, SaveError> {
    let text = SaveText::Snapshot(prefix, content);
    replace_checked(path, expected, text, |_| Ok(())).map_err(Into::into)
}

fn replace_checked(
    path: &Path,
    expected: &Version,
    text: SaveText<'_>,
    before_publish: impl FnOnce(&StageCleanup<'_>) -> io::Result<()>,
) -> io::Result<Version> {
    replace_with_writer(
        path,
        expected,
        text,
        Coordination::Process,
        write_stage,
        before_publish,
    )
    .map_err(Into::into)
}

fn write_stage(stage: &mut impl Write, text: SaveText<'_>) -> io::Result<()> {
    let mut chunks = text.chunks()?;
    let mut writer = BufWriter::with_capacity(text.len_bytes().min(8192), stage);
    let result = chunks
        .try_for_each(|chunk| writer.write_all(chunk.as_bytes()))
        .and_then(|()| writer.flush());
    // Drop must not retry a failed write of buffered bytes.
    let _ = writer.into_parts();
    result
}

fn replace_with_writer<'a>(
    path: &Path,
    expected: &Version,
    text: SaveText<'a>,
    coordination: Coordination,
    write: impl FnOnce(&mut StageCleanup<'a>, SaveText<'a>) -> io::Result<()>,
    before_publish: impl FnOnce(&StageCleanup<'_>) -> io::Result<()>,
) -> Result<Version, TryLockError> {
    use TryLockError::Error;
    catch_save(|| {
        text.validate().map_err(Error)?;
        let dir = parent_path(path).map_err(Error)?;
        if path != expected.path.as_path() {
            return Err(Error(ErrorKind::AlreadyExists.into()));
        }
        let _save = serialize().map_err(Error)?;
        let original = Expected::original(expected);
        let captured = capture(
            path,
            dir,
            &expected.parent,
            Some(Expectation::Complete(&original)),
            EDITABLE_LIMIT,
        )
        .map_err(Error)?;
        if text.matches(expected.text().as_bytes()).map_err(Error)? {
            return expected
                .clone()
                .settle(captured.file.as_file(), false)
                .map_err(Error);
        }

        let (document, sibling) = match coordination {
            #[cfg(windows)]
            Coordination::Process => (
                Some(lock::Document::acquire(captured.file, expected).map_err(Error)?),
                None,
            ),
            #[cfg(not(windows))]
            Coordination::Process => (lock::Document::acquire(captured.file).map_err(Error)?, None),
            Coordination::Settings => {
                drop(captured.file);
                (
                    None,
                    Some(lock::Sibling::acquire(path, dir, &expected.parent)?),
                )
            }
        };
        drop(captured.bytes);
        publish_replacement(
            path,
            expected,
            text,
            &captured.metadata,
            (document.as_ref(), sibling.as_ref()),
            write,
            before_publish,
        )
        .map_err(Error)
    })
    .map_err(Error)?
}

fn publish_replacement<'a>(
    path: &Path,
    expected: &Version,
    text: SaveText<'a>,
    metadata: &Metadata,
    (document, sibling): (Option<&lock::Document>, Option<&lock::Sibling>),
    write: impl FnOnce(&mut StageCleanup<'a>, SaveText<'a>) -> io::Result<()>,
    before_publish: impl FnOnce(&StageCleanup<'_>) -> io::Result<()>,
) -> io::Result<Version> {
    let dir = parent_path(path)?;
    let original = Expected::original(expected);
    #[cfg(all(test, windows))]
    if let Some(check) = tests::BEFORE_STAGE.take() {
        check(path)?;
    }
    let (stage, mut cleanup) = stage_in(dir, Arc::clone(&expected.parent), text)?;
    #[cfg(windows)]
    if cleanup.baseline.security != expected.security {
        return Err(ErrorKind::Unsupported.into());
    }
    write(&mut cleanup, text)?;
    let version = staged_version(
        path,
        dir,
        text,
        &mut cleanup,
        Some((expected, metadata)),
        File::sync_all,
        before_publish,
    )?;
    let check = if cfg!(windows) && document.is_some() {
        Expectation::Held(&original)
    } else {
        Expectation::Complete(&original)
    };
    capture(path, dir, &expected.parent, Some(check), EDITABLE_LIMIT)?;
    if let Some(lock) = sibling {
        lock.check(dir, &expected.parent)?;
    }
    // On Windows the document guard stays with the old object through
    // settlement. After rename, StageCleanup::publish lends its cloned
    // create_stage writer (also denying write sharing) to settle. Only
    // the separately opened reader goes into Version.
    cleanup.publish(|writer| {
        #[cfg(unix)]
        {
            let parent = expected.parent.as_file();
            rustix::fs::renameat(
                parent,
                stage.path().file_name().ok_or(ErrorKind::InvalidInput)?,
                parent,
                path.file_name().ok_or(ErrorKind::InvalidInput)?,
            )?;
        }
        #[cfg(all(test, windows))]
        if let Some(check) = tests::BEFORE_RENAME.take() {
            check(path)?;
        }
        #[cfg(not(unix))]
        fs::rename(stage.path(), path)?;
        version.settle(writer, true)
    })
}

/// A hint from the failed write worker. The picker may open much later,
/// so exclusive publication must still reject any intervening creation.
pub fn suggest_copy(path: &Path) -> Option<(PathBuf, Option<String>)> {
    let dir = parent_path(path).ok()?;
    dir.is_dir().then(|| (dir.to_owned(), copy_name(path, dir)))
}

fn copy_name(path: &Path, dir: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let suffix = match path.extension() {
        Some(ext) => format!(".{}", ext.to_str()?),
        None => String::new(),
    };
    for n in 2..=20 {
        let name = format!("{stem} {n}{suffix}");
        match fs::symlink_metadata(dir.join(&name)) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(name),
            Err(_) => return None,
            Ok(_) => (),
        }
    }
    None
}

/// Publish exact bytes to a new name. An existing destination is never replaced.
pub fn create(path: &Path, text: &str) -> io::Result<Version> {
    publish_new(path, SaveText::Flat(text), |_| Ok(()))
}

/// Like [create], with an empty or UTF-8 BOM prefix and frozen document chunks.
pub fn create_snapshot(
    path: &Path,
    prefix: &str,
    content: &TextSnapshot,
) -> Result<Version, SaveError> {
    publish_new(path, SaveText::Snapshot(prefix, content), |_| Ok(())).map_err(Into::into)
}

/// Create-only Save As for callers that do not need a disk version.
pub fn save_new(path: &Path, text: &str) -> io::Result<()> {
    create(path, text).map(|_| ())
}

fn publish_new(
    path: &Path,
    text: SaveText<'_>,
    before_publish: impl FnOnce(&StageCleanup<'_>) -> io::Result<()>,
) -> io::Result<Version> {
    catch_save(|| {
        text.validate()?;
        let dir = parent_path(path)?;
        let _save = serialize()?;
        let parent = Arc::new(directory(dir)?);
        let (stage, mut cleanup) = stage_in(dir, parent, text)?;
        write_stage(&mut cleanup, text)?;
        let version = staged_version(
            path,
            dir,
            text,
            &mut cleanup,
            None,
            File::sync_all,
            before_publish,
        )?;
        // Refuse a known collision while cleanup is still safe. Once publication
        // starts even a failure may have installed a link to the stage.
        match fs::symlink_metadata(path) {
            Ok(_) => return Err(ErrorKind::AlreadyExists.into()),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        publish_exclusive(cleanup, stage, path, version)
    })?
}

fn publish_exclusive(
    cleanup: StageCleanup<'_>,
    stage: tempfile::NamedTempFile,
    path: &Path,
    version: Version,
) -> io::Result<Version> {
    cleanup.publish(|writer| {
        stage
            .persist_noclobber(path)
            .map(drop)
            .map_err(|error| error.error)?;
        version.settle(writer, true)
    })
}

fn sync_saved(file: &File) -> io::Result<()> {
    #[cfg(test)]
    return tests::SYNC.get()(file);
    #[cfg(not(test))]
    file.sync_all()
}

fn catch_save<T>(action: impl FnOnce() -> T) -> io::Result<T> {
    catch_unwind(AssertUnwindSafe(action)).map_err(|payload| {
        // Accept a rare small leak because dropping the payload can panic again.
        std::mem::forget(payload);
        ErrorKind::Other.into()
    })
}

fn serialize() -> io::Result<MutexGuard<'static, ()>> {
    // The lock protects ordering only. There is no shared data to repair.
    Ok(SAVES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[derive(Clone, Copy)]
enum SaveText<'a> {
    Flat(&'a str),
    Snapshot(&'a str, &'a TextSnapshot),
}

impl<'a> SaveText<'a> {
    fn chunks(self) -> io::Result<impl Iterator<Item = &'a str>> {
        let (first, rest) = match self {
            Self::Flat(text) => (text, None),
            Self::Snapshot(prefix, content) => (
                prefix,
                Some(
                    content
                        .chunks(0..content.len_bytes())
                        .map_err(|_| ErrorKind::InvalidData)?,
                ),
            ),
        };
        Ok(std::iter::once(first).chain(rest.into_iter().flatten()))
    }

    fn len_bytes(self) -> usize {
        match self {
            Self::Flat(text) => text.len(),
            Self::Snapshot(prefix, content) => prefix.len().saturating_add(content.len_bytes()),
        }
    }

    fn validate(self) -> io::Result<()> {
        if let Self::Snapshot(prefix, _) = self
            && !matches!(prefix, "" | "\u{feff}")
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        if self.len_bytes() > EDITABLE_LIMIT
            || self.chunks()?.any(|chunk| chunk.contains(is_raw_control))
        {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    fn matches(self, mut bytes: &[u8]) -> io::Result<bool> {
        for chunk in self.chunks()? {
            let Some(rest) = bytes.strip_prefix(chunk.as_bytes()) else {
                return Ok(false);
            };
            bytes = rest;
        }
        Ok(bytes.is_empty())
    }
}

fn parent_path(path: &Path) -> io::Result<&Path> {
    if !path.is_absolute()
        || path.as_os_str().as_encoded_bytes().contains(&0)
        || path.components().any(|part| part == Component::ParentDir)
    {
        return Err(ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        let local_disk = matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        );
        let stream = path.components().any(|part| {
            matches!(part, Component::Normal(name) if name.as_encoded_bytes().contains(&b':'))
        });
        if !local_disk || stream {
            return Err(ErrorKind::InvalidInput.into());
        }
    }
    path.parent()
        .filter(|_| path.file_name().is_some())
        .ok_or_else(|| ErrorKind::InvalidInput.into())
}

fn directory(path: &Path) -> io::Result<Handle> {
    // Check ancestors from the root so an existing redirect is refused before
    // opening through it. The parent handle also detects directory replacement.
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = fs::symlink_metadata(ancestor)?;
        if !metadata.is_dir() || is_link(&metadata) {
            return Err(ErrorKind::Unsupported.into());
        }
    }
    let mut options = no_follow_options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata().map_err(crate::handle::opened_error)?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(ErrorKind::Unsupported.into());
    }
    Handle::from_file(file)
}

fn check_parent(dir: &Path, expected: &Handle) -> io::Result<()> {
    if !directory(dir).map_err(changed_kind)?.same(expected)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    Ok(())
}

/// Something captured as a plain file or folder is now a link or another kind of
/// item. That is a change to the destination, not an unsupported choice.
fn refused_kind(error: &io::Error) -> bool {
    error.kind() == ErrorKind::Unsupported
        && error.raw_os_error().is_none()
        && error.get_ref().is_none()
}

fn changed_kind(error: io::Error) -> io::Error {
    if refused_kind(&error) {
        ErrorKind::AlreadyExists.into()
    } else {
        error
    }
}

fn no_follow_options() -> OpenOptions {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(OPEN_REPARSE_POINT);
    }
    options
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

fn regular(metadata: &Metadata) -> io::Result<()> {
    if !metadata.is_file() || is_link(metadata) {
        return Err(ErrorKind::Unsupported.into());
    }
    if metadata.permissions().readonly() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn open_regular(path: &Path, write: bool) -> io::Result<File> {
    regular(&fs::symlink_metadata(path)?)?;
    no_follow_options().write(write).open(path)
}

pub(crate) fn check_file(file: &File) -> io::Result<Metadata> {
    let metadata = check_document(file)?;
    #[cfg(target_os = "linux")]
    if rustix::fs::flistxattr_query(file)? != 0 {
        return Err(ErrorKind::Unsupported.into());
    }
    Ok(metadata)
}

// Document callers must also capture and verify the extended attributes.
fn check_document(file: &File) -> io::Result<Metadata> {
    let metadata = file.metadata()?;
    regular(&metadata)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pell_file_metadata::check_unix(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 || metadata.mode() & 0o7000 != 0 {
            return Err(ErrorKind::Unsupported.into());
        }
    }
    #[cfg(windows)]
    {
        use winapi_util::file;
        if !file::typ(file)?.is_disk() || file::information(file)?.number_of_links() != 1 {
            return Err(ErrorKind::Unsupported.into());
        }
    }
    Ok(metadata)
}

#[cfg(unix)]
type Access = (u32, u32, u32, u32);
#[cfg(not(unix))]
type Access = bool;

fn access(metadata: &Metadata) -> Access {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        #[cfg(target_os = "macos")]
        let flags = std::os::macos::fs::MetadataExt::st_flags(metadata);
        #[cfg(not(target_os = "macos"))]
        let flags = 0;
        (metadata.mode(), metadata.uid(), metadata.gid(), flags)
    }
    #[cfg(not(unix))]
    metadata.permissions().readonly()
}

fn preserve_permissions(file: &File, metadata: &Metadata, expected: &mut Access) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, fchown};
        let staged = file.metadata()?;
        let owner = (staged.uid() != metadata.uid()).then_some(metadata.uid());
        let group = (staged.gid() != metadata.gid()).then_some(metadata.gid());
        if owner.is_some() || group.is_some() {
            fchown(file, owner, group)?;
            if let Some(uid) = owner {
                expected.1 = uid;
            }
            if let Some(gid) = group {
                expected.2 = gid;
            }
        }
    }
    #[cfg(all(test, unix))]
    tests::inject("ownership", file)?;
    #[cfg(target_os = "macos")]
    {
        let flags = access(metadata).3;
        pell_file_metadata::preserve_flags(file, flags)?;
        expected.3 = flags;
    }
    #[cfg(all(test, target_os = "macos"))]
    tests::inject("flags", file)?;
    file.set_permissions(metadata.permissions())?;
    #[cfg(unix)]
    {
        expected.0 = access(metadata).0;
    }
    #[cfg(windows)]
    {
        *expected = access(metadata);
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: SystemTime,
    access: Access,
    #[cfg(unix)]
    changed: (i64, i64),
}

fn stamp(metadata: &Metadata) -> io::Result<Stamp> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(Stamp {
        len: metadata.len(),
        modified: metadata.modified()?,
        access: access(metadata),
        #[cfg(unix)]
        changed: (metadata.ctime(), metadata.ctime_nsec()),
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
type Attributes = Vec<(CString, Vec<u8>)>;

#[cfg(any(target_os = "linux", target_os = "macos"))]
const ATTRIBUTE_LIMIT: usize = 1024 * 1024;

#[cfg(target_os = "macos")]
use extended_attributes as mac_attributes;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn attribute_name(bytes: &[u8], count: usize) -> io::Result<&std::ffi::CStr> {
    if count >= 256 {
        return Err(ErrorKind::Unsupported.into());
    }
    let name = std::ffi::CStr::from_bytes_with_nul(bytes).map_err(|_| ErrorKind::InvalidData)?;
    if name.is_empty() {
        return Err(ErrorKind::InvalidData.into());
    }
    #[cfg(target_os = "linux")]
    if !name.to_bytes().starts_with(b"user.") {
        return Err(ErrorKind::Unsupported.into());
    }
    Ok(name)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn attribute_budget(left: usize, size: usize) -> io::Result<usize> {
    left.checked_sub(size)
        .ok_or_else(|| ErrorKind::Unsupported.into())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn extended_attributes(file: &File) -> io::Result<Attributes> {
    use rustix::fs::{fgetxattr, fgetxattr_query, flistxattr, flistxattr_query};

    // Inspection and save are bounded even when a small note has a large
    // resource fork or other metadata.
    let names_len = flistxattr_query(file)?;
    let mut left = attribute_budget(ATTRIBUTE_LIMIT, names_len)?;
    // A nonempty buffer even for an empty list/value distinguishes a read
    // from a size query if an attribute grows between the two calls.
    let mut names = vec![0; names_len.max(1)];
    if flistxattr(file, names.as_mut_slice())? != names_len {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let mut attributes = Vec::new();
    for name in names[..names_len].split_inclusive(|&byte| byte == 0) {
        let name = attribute_name(name, attributes.len())?;
        let len = fgetxattr_query(file, name)?;
        left = attribute_budget(left, len)?;
        let mut value = vec![0; len.max(1)];
        if fgetxattr(file, name, value.as_mut_slice())? != len {
            return Err(ErrorKind::AlreadyExists.into());
        }
        value.truncate(len);
        attributes.push((name.to_owned(), value));
    }
    attributes.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    if attributes.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(attributes)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn preserve_attributes(
    file: &File,
    original: &Attributes,
    expected: &mut Attributes,
) -> io::Result<()> {
    use rustix::fs::{XattrFlags, fsetxattr};

    // The system can supply attributes when creating the sibling. Leave an
    // exact match intact, and let the final comparison reject unexpected ones.
    for (name, value) in original {
        let index = match expected.binary_search_by(|(candidate, _)| candidate.cmp(name)) {
            Ok(index) if expected[index].1 == *value => continue,
            Ok(_) => return Err(ErrorKind::AlreadyExists.into()),
            Err(index) => index,
        };
        #[cfg(all(test, target_os = "linux"))]
        tests::inject("write mark", file)?;
        fsetxattr(file, name.as_c_str(), value, XattrFlags::CREATE)?;
        expected.insert(index, (name.clone(), value.clone()));
        #[cfg(test)]
        tests::inject("attribute", file)?;
    }
    Ok(())
}

struct Captured {
    bytes: Vec<u8>,
    file: Handle,
    metadata: Metadata,
    #[cfg(windows)]
    windows: pell_file_metadata::DocumentMetadata,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    attributes: Attributes,
}

// A stage has identity and metadata before the hook, but its text is only
// eligible for a Version after the checked readback.
struct Expected<'a> {
    file: &'a Handle,
    access: Access,
    #[cfg(windows)]
    security: &'a [u8],
    #[cfg(windows)]
    zone: Option<&'a [u8]>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    attributes: &'a Attributes,
    text: SaveText<'a>,
}

impl<'a> Expected<'a> {
    fn original(version: &'a Version) -> Self {
        Self {
            file: &version.file,
            access: version.access,
            #[cfg(windows)]
            security: &version.security,
            #[cfg(windows)]
            zone: version.zone.as_deref(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            attributes: &version.attributes,
            text: SaveText::Flat(version.text()),
        }
    }
}

#[derive(Clone, Copy)]
enum Expectation<'a> {
    Identity { file: &'a Handle, editable: bool },
    Complete(&'a Expected<'a>),
    Held(&'a Expected<'a>),
}

fn capture(
    path: &Path,
    dir: &Path,
    parent: &Handle,
    expectation: Option<Expectation<'_>>,
    max_bytes: usize,
) -> io::Result<Captured> {
    check_parent(dir, parent)?;
    let open = |write| {
        open_regular(path, write).map_err(|error| match expectation {
            Some(_) => changed_kind(error),
            None => error,
        })
    };
    // A held writer already proves write access and on Windows excludes
    // another writer. Keep all other checks identical.
    let write = matches!(
        expectation,
        None | Some(Expectation::Complete(_) | Expectation::Identity { editable: true, .. })
    );
    let source = Handle::from_file(open(write)?)?;
    let expected = match expectation {
        Some(Expectation::Identity { file, .. }) => {
            if !source.same(file)? {
                return Err(ErrorKind::AlreadyExists.into());
            }
            None
        }
        Some(Expectation::Complete(version) | Expectation::Held(version)) => {
            if !source.same(version.file)? {
                return Err(ErrorKind::AlreadyExists.into());
            }
            Some(version)
        }
        None => None,
    };
    let metadata = check_document(source.as_file())?;
    #[cfg(target_os = "linux")]
    let initial = extended_attributes(source.as_file())?;
    let before = stamp(&metadata)?;
    if let Some(expected) = expected
        && before.access != expected.access
    {
        return Err(ErrorKind::AlreadyExists.into());
    }
    if before.len > max_bytes as u64 {
        return Err(if expected.is_some() {
            ErrorKind::AlreadyExists
        } else {
            ErrorKind::InvalidData
        }
        .into());
    }
    // One extra byte detects growth even if the file shrinks again before the recheck.
    let limit = before.len + 1;
    let mut bytes = Vec::with_capacity(limit as usize);
    source.as_file().take(limit).read_to_end(&mut bytes)?;
    let current = Handle::from_file(open(false)?)?;
    #[cfg(windows)]
    let windows = check_reopened(&source, &current, expected)?;
    #[cfg(not(windows))]
    if !source.same(&current)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    #[cfg(target_os = "macos")]
    let attributes = extended_attributes(source.as_file())?;
    check_parent(dir, parent)?;
    let reopened = check_document(current.as_file())?;
    #[cfg(target_os = "linux")]
    let attributes = extended_attributes(current.as_file())?;
    #[cfg(target_os = "linux")]
    if initial != attributes {
        return Err(ErrorKind::AlreadyExists.into());
    }
    if stamp(&reopened)? != before || bytes.len() as u64 != before.len {
        return Err(ErrorKind::AlreadyExists.into());
    }
    if let Some(expected) = expected
        && !expected.text.matches(&bytes)?
    {
        return Err(ErrorKind::AlreadyExists.into());
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if expected.is_some_and(|expected| attributes != *expected.attributes) {
        return Err(ErrorKind::AlreadyExists.into());
    }
    Ok(Captured {
        bytes,
        // An unchanged save needs the verified writable handle for its flush.
        file: if matches!(expectation, Some(Expectation::Complete(_))) {
            source
        } else {
            current
        },
        metadata,
        #[cfg(windows)]
        windows,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        attributes,
    })
}

#[cfg(windows)]
fn check_reopened(
    source: &Handle,
    current: &Handle,
    expected: Option<&Expected<'_>>,
) -> io::Result<pell_file_metadata::DocumentMetadata> {
    if !source.same(current)? {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let metadata = pell_file_metadata::document_metadata(current.as_file())?;
    if let Some(expected) = expected
        && (metadata.security != expected.security || metadata.zone.as_deref() != expected.zone)
    {
        return Err(ErrorKind::AlreadyExists.into());
    }
    Ok(metadata)
}

#[derive(PartialEq, Eq)]
struct StageMetadata {
    access: Access,
    #[cfg(windows)]
    security: Arc<[u8]>,
    #[cfg(windows)]
    zone: Option<Arc<[u8]>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    attributes: Arc<Attributes>,
}

impl StageMetadata {
    // Advance the cleanup baseline only for operations that succeeded.
    // Even an original value is foreign before we have written it.
    fn preserve(
        &mut self,
        writer: &File,
        reader: &File,
        original: &Version,
        metadata: &Metadata,
    ) -> io::Result<Self> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        preserve_attributes(
            writer,
            &original.attributes,
            Arc::make_mut(&mut self.attributes),
        )?;
        #[cfg(windows)]
        if let Some(zone) = &original.zone {
            #[cfg(test)]
            tests::inject("write mark", writer)?;
            let mut stream = pell_file_metadata::create_zone(writer)?;
            stream.write_all(zone)?;
            stream.sync_all()?;
            self.zone = Some(Arc::clone(zone));
        }
        preserve_permissions(writer, metadata, &mut self.access)?;
        #[cfg(test)]
        tests::inject("permissions", writer)?;
        let finished = Self::read(reader)?;
        if finished.access != original.access {
            return Err(ErrorKind::PermissionDenied.into());
        }
        #[cfg(windows)]
        if finished.zone != original.zone {
            return Err(ErrorKind::AlreadyExists.into());
        }
        #[cfg(windows)]
        if finished.security != original.security {
            return Err(ErrorKind::PermissionDenied.into());
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if finished.attributes != original.attributes {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(finished)
    }

    fn read(file: &File) -> io::Result<Self> {
        Self::from_file(
            file,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Arc::new(extended_attributes(file)?),
        )
    }

    fn from_file(
        file: &File,
        #[cfg(any(target_os = "linux", target_os = "macos"))] attributes: Arc<Attributes>,
    ) -> io::Result<Self> {
        #[cfg(windows)]
        let windows = pell_file_metadata::document_metadata(file)?;
        Ok(Self {
            access: access(&check_document(file)?),
            #[cfg(windows)]
            security: windows.security.into(),
            #[cfg(windows)]
            zone: windows.zone.map(Into::into),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            attributes,
        })
    }
}

struct StageCleanup<'a> {
    baseline: StageMetadata,
    path: PathBuf,
    parent: Arc<Handle>,
    written: Handle,
    text: SaveText<'a>,
    // None during writes and verification, or once publication could have begun.
    count: Option<usize>,
}

impl Write for StageCleanup<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.count.take().ok_or(ErrorKind::InvalidInput)?;
        let result = self.written.as_file().write(bytes);
        // Write::write guarantees no bytes were written on Err.
        self.count = count.checked_add(result.as_ref().copied().unwrap_or(0));
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        self.written.as_file().flush()
    }
}

impl Drop for StageCleanup<'_> {
    fn drop(&mut self) {
        if let Some(count) = self.count {
            // Preserve the save error and leave uncertain names alone.
            let _ = self.remove_owned(count);
        }
    }
}

impl StageCleanup<'_> {
    fn publish<T>(mut self, action: impl FnOnce(&File) -> io::Result<T>) -> io::Result<T> {
        // Even a reported failure can leave a published stage.
        self.count = None;
        catch_save(|| action(self.written.as_file()))
            .flatten()
            .map_err(|error| io::Error::from(SaveError::Unclear(error)))
    }

    fn open_owned(&self) -> io::Result<Handle> {
        let file = Handle::from_file(open_regular(&self.path, false)?)?;
        if !file.same(&self.written)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        Ok(file)
    }

    fn remove_owned(&self, count: usize) -> io::Result<()> {
        if count > self.text.len_bytes() {
            return Ok(());
        }
        let dir = parent_path(&self.path)?;
        let current = capture(
            &self.path,
            dir,
            &self.parent,
            Some(Expectation::Identity {
                file: &self.written,
                editable: false,
            }),
            count,
        )?;
        if current.bytes.len() != count
            || !self
                .text
                .chunks()?
                .flat_map(str::bytes)
                .take(count)
                .eq(current.bytes)
        {
            return Ok(());
        }
        check_parent(dir, &self.parent)?;
        let latest = self.open_owned()?;
        if StageMetadata::read(latest.as_file())? != self.baseline
            || stamp(&latest.as_file().metadata()?)? != stamp(&current.metadata)?
        {
            return Ok(());
        }
        #[cfg(windows)]
        {
            pell_file_metadata::delete_stage(self.written.as_file())?;
        }
        // Unix has no conditional unlink. Recheck the entry after comparing
        // bytes and use the pinned directory to limit the remaining race.
        #[cfg(unix)]
        {
            rustix::fs::unlinkat(
                self.parent.as_file(),
                self.path.file_name().ok_or(ErrorKind::InvalidInput)?,
                rustix::fs::AtFlags::empty(),
            )?;
        }
        Ok(())
    }
}

fn stage_in<'a>(
    dir: &Path,
    parent: Arc<Handle>,
    text: SaveText<'a>,
) -> io::Result<(tempfile::NamedTempFile, StageCleanup<'a>)> {
    // TempPath would otherwise remove a substituted file by name, including
    // when dropping the file returned in a persist_noclobber error.
    let mut builder = tempfile::Builder::new();
    builder.prefix(".pell-save-").disable_cleanup(true);
    #[cfg(windows)]
    let stage = builder.make_in(dir, pell_file_metadata::create_stage)?;
    #[cfg(unix)]
    let stage = builder.tempfile_in(dir)?;
    identify_stage(stage, parent, text, File::try_clone)
}

fn identify_stage<'a>(
    stage: tempfile::NamedTempFile,
    parent: Arc<Handle>,
    text: SaveText<'a>,
    clone_file: impl FnOnce(&File) -> io::Result<File>,
) -> io::Result<(tempfile::NamedTempFile, StageCleanup<'a>)> {
    let dir = parent_path(stage.path())?;
    #[cfg(test)]
    tests::STAGE_PATH.set(stage.path().to_owned());
    // Record system-supplied attributes before an inherited ACL can refuse
    // admission. If this first read fails, we cannot prove the stage empty.
    #[cfg(target_os = "macos")]
    let attributes = Arc::new(mac_attributes(stage.as_file())?);
    let initial = || -> io::Result<StageMetadata> {
        #[cfg(test)]
        tests::inject("initial", stage.as_file())?;
        #[cfg(target_os = "linux")]
        check_file(stage.as_file())?;
        let baseline = StageMetadata::from_file(
            stage.as_file(),
            #[cfg(target_os = "linux")]
            Arc::default(),
            #[cfg(target_os = "macos")]
            Arc::clone(&attributes),
        )?;
        #[cfg(windows)]
        if baseline.zone.is_some() {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(baseline)
    };
    let discard = |baseline: Option<&StageMetadata>| {
        let _ = discard_empty(
            &stage,
            &parent,
            baseline,
            #[cfg(target_os = "macos")]
            &attributes,
        );
    };
    let baseline = initial().inspect_err(|_| discard(None))?;
    #[cfg(test)]
    let clone_file = |file: &File| {
        tests::inject("clone", file)?;
        clone_file(file)
    };
    let written = clone_file(stage.as_file())
        .and_then(Handle::from_file)
        .inspect_err(|_| discard(Some(&baseline)))?;
    let cleanup = StageCleanup {
        baseline,
        path: stage.path().to_owned(),
        parent,
        written,
        text,
        count: Some(0),
    };
    // Creation uses the directory name. Verify the binding while the stage
    // is still empty, before any private bytes can reach a substituted parent.
    check_parent(dir, &cleanup.parent)?;
    let _current = cleanup.open_owned()?;
    check_parent(dir, &cleanup.parent)?;
    Ok((stage, cleanup))
}

#[cfg(target_os = "macos")]
fn only_creation_provenance(created: &Attributes, current: &Attributes) -> bool {
    created == current
        && created
            .iter()
            .all(|(name, _)| name.to_bytes() == b"com.apple.provenance")
}

// The initial metadata query can itself be the reason for refusal (for
// example an inherited ACL). The open creation handle still pins the file.
fn discard_empty(
    stage: &tempfile::NamedTempFile,
    parent: &Handle,
    baseline: Option<&StageMetadata>,
    #[cfg(target_os = "macos")] attributes: &Attributes,
) -> io::Result<()> {
    let dir = parent_path(stage.path())?;
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    let name = stage.path().file_name().ok_or(ErrorKind::InvalidInput)?;
    let file = stage.as_file();
    if let Some(start) = baseline
        && StageMetadata::read(file)? != *start
    {
        return Ok(());
    }
    check_parent(dir, parent)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{AtFlags, fstat, statat, unlinkat};
        // An empty data fork says nothing about extended attributes. An
        // inherited macOS ACL can block admission even with no other data.
        #[cfg(target_os = "linux")]
        if rustix::fs::flistxattr_query(file)? != 0 {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if !only_creation_provenance(attributes, &mac_attributes(file)?)
            || !matches!(
                rustix::fs::fgetxattr_query(file, "com.apple.ResourceFork"),
                Err(rustix::io::Errno::NOATTR)
            )
        {
            return Ok(());
        }
        let held = fstat(file)?;
        let entry = statat(parent.as_file(), name, AtFlags::SYMLINK_NOFOLLOW)?;
        if (held.st_dev, held.st_ino) == (entry.st_dev, entry.st_ino)
            && entry.st_nlink == 1
            && entry.st_size == 0
        {
            unlinkat(parent.as_file(), name, AtFlags::empty())?;
        }
    }
    #[cfg(windows)]
    if pell_file_metadata::stage_name(file)? == dir.canonicalize()?.join(name)
        && check_file(file)?.len() == 0
    {
        pell_file_metadata::check_default_stream(file)?;
        pell_file_metadata::delete_stage(file)?;
    }
    Ok(())
}

fn staged_version(
    path: &Path,
    dir: &Path,
    text: SaveText<'_>,
    stage: &mut StageCleanup<'_>,
    original: Option<(&Version, &Metadata)>,
    sync: impl FnOnce(&File) -> io::Result<()>,
    before_publish: impl FnOnce(&StageCleanup<'_>) -> io::Result<()>,
) -> io::Result<Version> {
    let count = stage.count.take();
    let file = stage.open_owned()?;
    // Never overwrite an outside change and then adopt it as our own.
    // A failed baseline check leaves cleanup disarmed.
    if StageMetadata::read(file.as_file())? != stage.baseline {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let writer = stage.written.as_file();
    if let Some((original, metadata)) = original {
        let finished = stage
            .baseline
            .preserve(writer, file.as_file(), original, metadata)
            .inspect_err(|_| {
                if count == Some(text.len_bytes()) {
                    let _ = stage.remove_owned(text.len_bytes());
                }
            })?;
        stage.baseline = finished;
    }
    // A failed sync can still clean up a verified, unchanged stage.
    stage.count = count;
    sync(writer)?;
    let baseline = &stage.baseline;
    let expected = Expected {
        file: &file,
        access: baseline.access,
        #[cfg(windows)]
        security: &baseline.security,
        #[cfg(windows)]
        zone: baseline.zone.as_deref(),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        attributes: &baseline.attributes,
        text,
    };
    before_publish(stage)?;
    // A failed readback leaves ownership uncertain even if a retry succeeds.
    stage.count = None;
    let verified = capture(
        &stage.path,
        dir,
        &stage.parent,
        Some(Expectation::Held(&expected)),
        EDITABLE_LIMIT,
    )?;
    stage.count = count;
    // Bind the receipt to the staged file. Reopening the destination after
    // publication could instead bind it to a subsequent writer's file.
    Ok(Version {
        path: path.into(),
        settled: false,
        text: std::str::from_utf8(&verified.bytes)
            .map_err(|_| ErrorKind::InvalidData)?
            .into(),
        parent: Arc::clone(&stage.parent),
        access: baseline.access,
        #[cfg(windows)]
        security: Arc::clone(&baseline.security),
        #[cfg(windows)]
        zone: baseline.zone.clone(),
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        attributes: Arc::clone(&baseline.attributes),
        file: Arc::new(file),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspection::Reader;
    use pell_document::Document;
    use std::cell::Cell;

    #[cfg(any(target_os = "linux", windows))]
    mod download_marks {
        use super::*;

        #[cfg(target_os = "linux")]
        fn add(file: &File, bytes: &[u8]) -> io::Result<()> {
            rustix::fs::fsetxattr(
                file,
                "user.xdg.origin.url",
                bytes,
                rustix::fs::XattrFlags::CREATE,
            )?;
            Ok(())
        }

        #[cfg(target_os = "linux")]
        fn mark(version: &Version) -> Option<&[u8]> {
            version
                .attributes
                .iter()
                .find(|(name, _)| name.as_bytes() == b"user.xdg.origin.url")
                .map(|(_, bytes)| bytes.as_slice())
        }

        #[cfg(windows)]
        fn add(file: &File, bytes: &[u8]) -> io::Result<()> {
            let mut stream = pell_file_metadata::create_zone(file)?;
            stream.write_all(bytes)?;
            stream.sync_all()
        }

        #[cfg(windows)]
        fn mark(version: &Version) -> Option<&[u8]> {
            version.zone.as_deref()
        }

        #[test]
        fn save_keeps_marks_and_new_files_start_without_them() -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            for bytes in [
                &b"\x00\xff\r\n"[..],
                b"",
                &[7; 512],
                #[cfg(windows)]
                &[9; 16384],
            ] {
                let path = dir.join(format!("{}.csv", bytes.len()));
                fs::write(&path, "old")?;
                let file = open_regular(&path, true)?;
                add(&file, bytes)?;
                #[cfg(target_os = "linux")]
                rustix::fs::fsetxattr(&file, "user.empty", b"", rustix::fs::XattrFlags::CREATE)?;
                #[cfg(windows)]
                drop(file);
                let original = probe(&path)?;
                assert_eq!(mark(&original), Some(bytes));
                assert_eq!(recheck(&path, &original), Standing::Same);
                let listed = Version::from_listed(
                    &path,
                    directory(&dir)?,
                    &original.parent,
                    &original.file,
                )?;
                assert_eq!(mark(&listed), Some(bytes));
                STAGE_PATH.take();
                assert!(replace(&path, &original, "old")?.same_held(&original)?);
                assert!(STAGE_PATH.take().as_os_str().is_empty());
                let saved = replace(&path, &listed, "new\r\n")?;
                let reopened = probe(&path)?;
                assert_eq!(fs::read(&path)?, b"new\r\n");
                assert_eq!(reopened.text(), saved.text());
                assert_eq!(mark(&saved), Some(bytes));
                assert_eq!(mark(&reopened), Some(bytes));
                #[cfg(windows)]
                assert_eq!(original.security, reopened.security);
                #[cfg(target_os = "linux")]
                assert_eq!(original.attributes, reopened.attributes);
                let copy = path.with_extension("copy");
                create(&copy, saved.text())?;
                assert_eq!(mark(&probe(&copy)?), None);
            }
            Ok(())
        }

        #[test]
        fn changed_marks_refuse_even_unchanged_text() -> io::Result<()> {
            for change in ["added", "changed", "removed"] {
                let temp = tempfile::tempdir()?;
                let dir = temp.path().canonicalize()?;
                let path = dir.join("note");
                fs::write(&path, "old")?;
                let file = open_regular(&path, true)?;
                let after = (change != "removed").then_some(&b"two"[..]);
                #[cfg(target_os = "linux")]
                let original = {
                    if change != "added" {
                        add(&file, b"one")?;
                    }
                    let original = probe(&path)?;
                    if change != "added" {
                        rustix::fs::fremovexattr(&file, "user.xdg.origin.url")?;
                    }
                    if let Some(bytes) = after {
                        add(&file, bytes)?;
                    }
                    original
                };
                #[cfg(windows)]
                let original = if change == "added" {
                    let original = probe(&path)?;
                    add(&file, b"two")?;
                    original
                } else {
                    use std::io::Seek;
                    let mut stream = pell_file_metadata::create_zone(&file)?;
                    stream.write_all(b"one")?;
                    let original = probe(&path)?;
                    assert_eq!(mark(&original), Some(&b"one"[..]));
                    if change == "changed" {
                        stream.rewind()?;
                        stream.write_all(b"two")?;
                    }
                    drop(stream);
                    if change == "removed" {
                        // Simulate an external removal of the synthetic mark.
                        fs::remove_file(dir.join("note:Zone.Identifier"))?;
                    }
                    original
                };
                assert_eq!(recheck(&path, &original), Standing::Unknown);
                for text in ["old", "new"] {
                    assert_eq!(
                        replace(&path, &original, text)
                            .expect_err("mark conflict")
                            .kind(),
                        ErrorKind::AlreadyExists
                    );
                    assert_eq!(fs::read(&path)?, b"old");
                    assert_eq!(mark(&probe(&path)?), after);
                    assert_eq!(dir.read_dir()?.count(), 1);
                }
            }
            Ok(())
        }

        #[test]
        fn failed_mark_write_removes_only_an_owned_stage() -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let path = temp.path().canonicalize()?.join("note");
            fs::write(&path, "old")?;
            add(&open_regular(&path, true)?, b"source")?;
            let original = probe(&path)?;
            for change in ["", "bytes"] {
                FAULT.set(("write mark", change));
                let error =
                    SaveError::from(replace(&path, &original, "ours").expect_err("write failed"));
                assert!(!error.may_have_published());
                assert_eq!(error.kind(), ErrorKind::TimedOut);
                assert_eq!(fs::read(&path)?, b"old");
                assert_eq!(mark(&probe(&path)?), Some(&b"source"[..]));
                let stage = STAGE_PATH.take();
                if change.is_empty() {
                    assert!(!stage.try_exists()?);
                } else {
                    assert_eq!(fs::read(stage)?, b"oursx");
                }
            }
            Ok(())
        }

        #[test]
        fn foreign_stage_mark_prevents_publication_and_cleanup() -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let path = temp.path().canonicalize()?.join("note");
            fs::write(&path, "old")?;
            let original = probe(&path)?;
            let result = replace_checked(&path, &original, SaveText::Flat("ours"), |stage| {
                add(stage.written.as_file(), b"foreign")
            });
            assert_eq!(
                result.expect_err("foreign mark").kind(),
                ErrorKind::AlreadyExists
            );
            assert_eq!(fs::read(&path)?, b"old");
            let stage = STAGE_PATH.take();
            assert_eq!(fs::read(&stage)?, b"ours");
            assert_eq!(mark(&probe(&stage)?), Some(&b"foreign"[..]));
            Ok(())
        }

        #[cfg(windows)]
        #[test]
        fn windows_refuses_excess_streams_and_marked_locks() -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let note = dir.join("note");
            let original = create(&note, "old")?;
            let lock = File::create_new(dir.join("note.lock"))?;
            add(&lock, b"lock")?;
            drop(lock);
            assert!(replace_settings(&note, &original, "new").is_err());
            assert_eq!(fs::read(&note)?, b"old");
            for (name, size) in [("large", 16385), ("second", 1)] {
                let path = dir.join(name);
                fs::write(&path, "old")?;
                let before = probe(&path)?;
                let file = open_regular(&path, true)?;
                add(&file, &vec![7; size])?;
                if name == "second" {
                    fs::write(dir.join("second:extra"), "foreign")?;
                }
                assert_eq!(
                    probe(&path).expect_err("unsupported stream").kind(),
                    ErrorKind::Unsupported
                );
                assert!(replace(&path, &before, "new").is_err());
                assert_eq!(fs::read(&path)?, b"old");
            }
            Ok(())
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn linux_refuses_other_names_and_excess_attributes() -> io::Result<()> {
            for name in [
                c"system.posix_acl_access",
                c"security.selinux",
                c"security.capability",
                c"trusted.test",
                c"user",
            ] {
                assert_eq!(
                    attribute_name(name.to_bytes_with_nul(), 0)
                        .expect_err("namespace")
                        .kind(),
                    ErrorKind::Unsupported
                );
            }
            let name = c"user.test".to_bytes_with_nul();
            attribute_name(name, 255)?;
            assert!(attribute_name(name, 256).is_err());
            let left = attribute_budget(ATTRIBUTE_LIMIT, name.len())?;
            assert_eq!(attribute_budget(left, 1024 * 1024 - name.len())?, 0);
            assert!(attribute_budget(left, 1024 * 1024 + 1 - name.len()).is_err());
            let temp = tempfile::tempdir()?;
            let file = File::create_new(temp.path().join("lock"))?;
            check_file(&file)?;
            add(&file, b"mark")?;
            assert_eq!(
                check_file(&file).expect_err("strict").kind(),
                ErrorKind::Unsupported
            );
            Ok(())
        }
    }

    type SyncFile = fn(&File) -> io::Result<()>;
    thread_local! {
        pub(super) static SYNC: Cell<SyncFile> = const { Cell::new(File::sync_all) };
        static FAILURE: Cell<ErrorKind> = const { Cell::new(ErrorKind::Other) };
        pub(super) static STAGE_PATH: Cell<PathBuf> = const { Cell::new(PathBuf::new()) };
        static FAULT: Cell<(&'static str, &'static str)> = const { Cell::new(("", "")) };
    }

    pub(super) fn inject(step: &str, mut file: &File) -> io::Result<()> {
        let (target, change) = FAULT.get();
        if target != step {
            return Ok(());
        }
        FAULT.set(("", ""));
        match change {
            "" => (),
            "bytes" => file.write_all(b"x")?,
            #[cfg(unix)]
            "mode" | "early mode" => {
                use std::os::unix::fs::PermissionsExt;
                let mode = if change == "early mode" { 0o640 } else { 0o604 };
                file.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            #[cfg(target_os = "macos")]
            "removed" => rustix::fs::fremovexattr(file, "org.pell.one")?,
            #[cfg(target_os = "macos")]
            "attribute" => rustix::fs::fsetxattr(
                file,
                "org.pell.other",
                b"foreign",
                rustix::fs::XattrFlags::CREATE,
            )?,
            #[cfg(target_os = "macos")]
            "value" => rustix::fs::fsetxattr(
                file,
                "org.pell.one",
                b"foreign",
                rustix::fs::XattrFlags::REPLACE,
            )?,
            #[cfg(unix)]
            "link" => {
                let name = STAGE_PATH.take();
                fs::hard_link(&name, name.with_extension("link"))?;
                STAGE_PATH.set(name);
            }
            #[cfg(unix)]
            "identity" => {
                let name = STAGE_PATH.take();
                fs::rename(&name, name.with_extension("moved"))?;
                fs::write(
                    &name,
                    if file.metadata()?.len() == 0 {
                        ""
                    } else {
                        "ours"
                    },
                )?;
                STAGE_PATH.set(name);
            }
            _ => unreachable!(),
        }
        Err(ErrorKind::TimedOut.into())
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn document_lock_fixture(version: &Version) -> io::Result<bool> {
        let file = version.file.as_file();
        let supported = lock::document_volume(file)?;
        #[cfg(target_os = "macos")]
        assert!(supported, "expected a local Mac volume for the lock test");
        #[cfg(target_os = "linux")]
        {
            let kind = rustix::fs::fstatfs(file)?.f_type;
            let action = if supported { "running" } else { "skipping" };
            eprintln!("{action} document lock test on filesystem type {kind:#x}");
        }
        Ok(supported)
    }

    #[cfg(windows)]
    fn document_lock_fixture(_: &Version) -> io::Result<bool> {
        Ok(true)
    }

    // A successful test harness exit could mean --exact matched zero tests.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    const EXIT_LOCKED: i32 = 41;
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    const EXIT_REFUSED: i32 = 42;

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    #[ignore = "started by the publishing process"]
    fn document_lock_contender() -> io::Result<()> {
        let Some(path) = std::env::var_os("PELL_TEST_LOCK_NOTE") else {
            return Ok(());
        };
        let path = PathBuf::from(path);
        let original = probe(&path)?;
        assert_eq!(original.text(), "old");
        let exit_locked = std::env::var_os("PELL_TEST_LOCK_EXIT").is_some();
        #[cfg(unix)]
        if exit_locked {
            let _lock = lock::Document::acquire(Handle::from_file(open_regular(&path, true)?)?)?
                .expect("supported fixture");
            // Leave cleanup to process exit, bypassing the guard's destructor.
            std::process::exit(EXIT_LOCKED);
        }
        replace(&path, &original, "old")?;
        #[cfg(windows)]
        {
            // Probe before the parent starts saving. Even a probe needs
            // write access, so starting it under the hold tests no save.
            let _guard = if exit_locked {
                let file = Handle::from_file(open_regular(&path, true)?)?;
                Some(lock::Document::acquire(file, &original)?)
            } else {
                None
            };
            fs::create_dir(path.with_extension("ready"))?;
            std::io::stdin().read_exact(&mut [0])?;
            assert!(!exit_locked);
        }
        let draft = Document::new("other");
        // Even a broken implementation must stop before publishing.
        FAULT.set(("initial", ""));
        let error = replace_snapshot(&path, &original, "", draft.content())
            .expect_err("another process holds the original");
        assert_eq!(error.kind(), ErrorKind::ResourceBusy);
        assert!(!error.may_have_published());
        assert!(STAGE_PATH.take().as_os_str().is_empty());
        assert!(SaveText::Snapshot("", draft.content()).matches(b"other")?);
        std::process::exit(EXIT_REFUSED)
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    fn document_lock_refuses_a_second_process_before_staging() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let original = create(&path, "old")?;
        if !document_lock_fixture(&original)? {
            return Ok(());
        }
        #[cfg(unix)]
        {
            wait_document_lock_child(document_lock_child(&path, true)?, EXIT_LOCKED)?;
            original.file.as_file().try_lock()?;
            original.file.as_file().unlock()?;
        }
        #[cfg(windows)]
        let mut contender = {
            let mut holder = document_lock_child(&path, true)?;
            let busy = open_regular(&path, true).expect_err("child holds the note");
            assert_eq!(busy.raw_os_error(), Some(32));
            holder.kill()?;
            holder.wait()?;
            drop(open_regular(&path, true)?);
            document_lock_child(&path, false)?
        };
        let saved = replace_checked(&path, &original, SaveText::Flat("winner"), |stage| {
            #[cfg(unix)]
            let contender = document_lock_child(&path, false)?;
            #[cfg(windows)]
            contender
                .stdin
                .take()
                .expect("child input")
                .write_all(b"x")?;
            wait_document_lock_child(contender, EXIT_REFUSED)?;
            assert_eq!(fs::read(&path)?, b"old");
            assert_eq!(fs::read(&stage.path)?, b"winner");
            assert_eq!(dir.read_dir()?.count(), 2);
            Ok(())
        })?;
        assert_eq!(fs::read(&path)?, b"winner");
        assert_eq!(dir.read_dir()?.count(), 1);
        replace(&path, &saved, "next")?;
        assert_eq!(
            replace(&path, &original, "stale")
                .expect_err("old version")
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path)?, b"next");
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    fn document_lock_child(path: &Path, exit_locked: bool) -> io::Result<std::process::Child> {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command
            .args([
                "--ignored",
                "--exact",
                "save::tests::document_lock_contender",
            ])
            .env("PELL_TEST_LOCK_NOTE", path)
            .env_remove("PELL_TEST_LOCK_EXIT");
        if exit_locked {
            command.env("PELL_TEST_LOCK_EXIT", "1");
        }
        #[cfg(unix)]
        return command.spawn();
        #[cfg(windows)]
        {
            use std::time::{Duration, Instant};
            let mut child = command.stdin(std::process::Stdio::piped()).spawn()?;
            let ready = path.with_extension("ready");
            let start = Instant::now();
            while !ready.try_exists()? {
                if child.try_wait()?.is_some() || start.elapsed() >= Duration::from_secs(30) {
                    let _ = child.kill();
                    child.wait()?;
                    return Err(io::Error::other("child did not signal readiness"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            fs::remove_dir(ready)?;
            Ok(child)
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    fn wait_document_lock_child(mut child: std::process::Child, expected: i32) -> io::Result<()> {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            if let Some(status) = child.try_wait()? {
                assert_eq!(status.code(), Some(expected));
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = child.kill();
        child.wait()?;
        Err(ErrorKind::TimedOut.into())
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    fn document_lock_lasts_through_settlement_and_releases_on_every_outcome() -> io::Result<()> {
        #[cfg(unix)]
        thread_local! {
            static OLD: Cell<Option<File>> = const { Cell::new(None) };
        }
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let old = create(&path, "old")?;
        if !document_lock_fixture(&old)? {
            return Ok(());
        }
        #[cfg(unix)]
        let released = |version: &Version| -> io::Result<()> {
            version.file.as_file().try_lock()?;
            version.file.as_file().unlock()
        };
        #[cfg(windows)]
        let released = |_: &Version| open_regular(&path, true).map(drop);
        for unwind in [false, true] {
            let result = replace_checked(&path, &old, SaveText::Flat("new"), |_| {
                if unwind {
                    panic!("before publication");
                }
                Err(ErrorKind::PermissionDenied.into())
            });
            let error = SaveError::from(result.expect_err("refused"));
            assert!(!error.may_have_published());
            assert_eq!(
                error.kind(),
                if unwind {
                    ErrorKind::Other
                } else {
                    ErrorKind::PermissionDenied
                }
            );
            released(&old)?;
        }
        let saved = replace(&path, &old, "saved")?;
        released(&old)?;
        #[cfg(unix)]
        OLD.set(Some(open_regular(&path, true)?));
        #[cfg(unix)]
        SYNC.set(|_| {
            let original = OLD.take().expect("settling");
            let busy = matches!(original.try_lock(), Err(TryLockError::WouldBlock));
            if busy {
                panic!("during settlement");
            }
            Ok(())
        });
        #[cfg(windows)]
        {
            // Give the old object a test-only name after the last link
            // count check so we can try opening both objects after rename.
            BEFORE_RENAME.set(Some(|path| fs::hard_link(path, path.with_extension("old"))));
            SYNC.set(|writer| {
                let path = pell_file_metadata::stage_name(writer)?;
                let old = path.with_extension("old");
                if matches!(open_regular(&old, true), Err(e) if e.raw_os_error() == Some(32))
                    && matches!(move_handle(&path), Err(e) if e.raw_os_error() == Some(32))
                {
                    panic!("during settlement");
                }
                Ok(())
            });
        }
        let result = replace(&path, &saved, "unclear");
        SYNC.set(File::sync_all);
        assert!(SaveError::from(result.expect_err("panic after rename")).may_have_published());
        assert_eq!(fs::read(&path)?, b"unclear");
        released(&saved)?;
        #[cfg(windows)]
        drop(open_regular(&path.with_extension("old"), true)?);
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    #[test]
    fn document_lock_skips_the_shared_settings_and_styles_writer() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("settings");
        let old = create(&path, "old")?;
        if !document_lock_fixture(&old)? {
            return Ok(());
        }
        #[cfg(unix)]
        old.file.as_file().try_lock()?;
        #[cfg(windows)]
        let _writer = open_regular(&path, true)?;
        replace_settings(&path, &old, "new")?;
        assert_eq!(fs::read(&path)?, b"new");
        Ok(())
    }

    #[cfg(windows)]
    type CheckPath = fn(&Path) -> io::Result<()>;
    #[cfg(windows)]
    thread_local! {
        pub(super) static BEFORE_HOLD: Cell<Option<CheckPath>> = const { Cell::new(None) };
        pub(super) static BEFORE_STAGE: Cell<Option<CheckPath>> = const { Cell::new(None) };
        pub(super) static BEFORE_RENAME: Cell<Option<CheckPath>> = const { Cell::new(None) };
    }

    #[cfg(windows)]
    fn move_handle(path: &Path) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        const READ_DELETE: u32 = 0x8001_0000;
        no_follow_options()
            .access_mode(READ_DELETE)
            .share_mode(1 | 4)
            .open(path)
    }

    #[cfg(windows)]
    #[test]
    fn document_lock_refuses_move_and_writer_before_staging() -> io::Result<()> {
        for mover in [false, true] {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let path = dir.join("note");
            let old = create(&path, "old")?;
            STAGE_PATH.take();
            let held = if mover {
                move_handle(&path)?
            } else {
                let writer = open_regular(&path, true)?;
                assert!(replace(&path, &old, "old")?.same_held(&old)?);
                writer
            };
            let error = SaveError::from(replace(&path, &old, "ours").expect_err("busy"));
            assert_eq!(error.kind(), ErrorKind::ResourceBusy);
            assert!(!error.may_have_published());
            assert!(STAGE_PATH.take().as_os_str().is_empty());
            assert_eq!(fs::read(&path)?, b"old");
            assert_eq!(dir.read_dir()?.count(), 1);
            drop(held);
            replace(&path, &old, "ours")?;
            assert_eq!(fs::read(path)?, b"ours");
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn document_lock_reports_a_locked_byte_range_before_staging() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let old = create(&path, "old")?;
        STAGE_PATH.take();
        let writer = open_regular(&path, true)?;
        writer.try_lock()?;
        let error = SaveError::from(replace(&path, &old, "ours").expect_err("locked"));
        assert_eq!(error.cause().raw_os_error(), Some(33));
        assert_eq!(error.kind(), ErrorKind::ResourceBusy);
        assert!(!error.may_have_published());
        assert!(STAGE_PATH.take().as_os_str().is_empty());
        writer.unlock()?;
        assert_eq!(fs::read(path)?, b"old");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn document_lock_refuses_confirmed_overwrite_of_busy_target() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("target");
        fs::write(&path, "target")?;
        let reviewed = probe(&path)?;
        let draft = Document::new("draft");
        let _writer = open_regular(&path, true)?;
        let error = replace_snapshot(&path, &reviewed, "", draft.content()).expect_err("busy");
        assert_eq!(error.kind(), ErrorKind::ResourceBusy);
        assert!(!error.may_have_published());
        assert!(reviewed.same_object(&path)?);
        assert_eq!(fs::read(&path)?, b"target");
        assert_eq!(dir.read_dir()?.count(), 1);
        let copy = dir.join("copy");
        create_snapshot(&copy, "", draft.content())?;
        assert_eq!(fs::read(copy)?, b"draft");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn document_lock_excludes_move_and_writes_but_allows_readers() -> io::Result<()> {
        thread_local! {
            static READER: Cell<Option<File>> = const { Cell::new(None) };
            static SETTLING: Cell<bool> = const { Cell::new(false) };
        }
        fn excluded(path: &Path) -> io::Result<()> {
            for attempt in [move_handle(path), open_regular(path, true)] {
                assert_eq!(attempt.expect_err("held").raw_os_error(), Some(32));
            }
            Ok(())
        }
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let original = create(&path, "old")?;
        BEFORE_STAGE.set(Some(|path| {
            excluded(path)?;
            READER.set(Some(File::open(path)?));
            Ok(())
        }));
        BEFORE_RENAME.set(Some(excluded));
        SYNC.set(|file| {
            let path = pell_file_metadata::stage_name(file)?;
            excluded(&path)?;
            assert_eq!(fs::read(path)?, b"new");
            SETTLING.set(true);
            file.sync_all()
        });
        let saved = replace(&path, &original, "new")?;
        SYNC.set(File::sync_all);
        assert!(saved.is_settled() && SETTLING.get());
        assert!(BEFORE_RENAME.take().is_none());
        let mut bytes = Vec::new();
        READER
            .take()
            .expect("reader before staging")
            .read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"old");
        drop(move_handle(&path)?);
        drop(open_regular(&path, true)?);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn document_lock_rechecks_identity_and_bytes_across_reopen() -> io::Result<()> {
        fn moved(path: &Path) -> io::Result<()> {
            fs::rename(path, path.with_extension("moved"))
        }
        fn substituted(path: &Path) -> io::Result<()> {
            moved(path)?;
            fs::write(path, "old")
        }
        fn edited(path: &Path) -> io::Result<()> {
            fs::write(path, "new")
        }
        for (change, remaining, renamed) in [
            (moved as CheckPath, None, true),
            (substituted, Some("old"), true),
            (edited, Some("new"), false),
        ] {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let path = dir.join("note");
            let old = create(&path, "old")?;
            STAGE_PATH.take();
            BEFORE_HOLD.set(Some(change));
            let error = SaveError::from(replace(&path, &old, "ours").expect_err("changed"));
            assert!(!error.may_have_published());
            if renamed {
                assert_eq!(fs::read(path.with_extension("moved"))?, b"old");
                assert!(STAGE_PATH.take().as_os_str().is_empty());
            }
            if let Some(text) = remaining {
                assert_eq!(error.kind(), ErrorKind::AlreadyExists);
                assert_eq!(fs::read_to_string(path)?, text);
            } else {
                assert_eq!(error.kind(), ErrorKind::NotFound);
                assert!(!path.try_exists()?);
            }
            let entries = usize::from(renamed) + usize::from(remaining.is_some());
            assert_eq!(dir.read_dir()?.count(), entries);
        }
        Ok(())
    }

    #[test]
    fn save_stage_prefix_for_creation_replacement_and_settings() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let check = || {
            assert!(
                STAGE_PATH
                    .take()
                    .file_name()
                    .expect("stage name")
                    .to_string_lossy()
                    .starts_with(".pell-save-")
            )
        };
        let original = create(&path, "old")?;
        check();
        let saved = replace(&path, &original, "new")?;
        check();
        replace_settings(&path, &saved, "settings")?;
        check();
        Ok(())
    }

    #[test]
    fn save_stage_initial_failures_leave_no_empty_siblings() -> io::Result<()> {
        initial_failures("initial")
    }

    #[test]
    fn save_stage_clone_failures_leave_no_empty_siblings() -> io::Result<()> {
        initial_failures("clone")
    }

    fn initial_failures(step: &'static str) -> io::Result<()> {
        for replacing in [false, true] {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let path = dir.join("note");
            let original = replacing.then(|| create(&path, "old")).transpose()?;
            for _ in 0..2 {
                FAULT.set((step, ""));
                let result = match &original {
                    Some(version) => replace(&path, version, "ours"),
                    None => create(&path, "ours"),
                };
                assert_eq!(
                    result.expect_err("stage refusal").kind(),
                    ErrorKind::TimedOut
                );
                assert_eq!(dir.read_dir()?.count(), usize::from(replacing), "{step}");
                if let Some(version) = &original {
                    assert!(version.same_read(&path)?);
                    assert_eq!(fs::read(&path)?, b"old");
                }
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn save_stage_initial_failures_keep_changed_or_linked_entries() -> io::Result<()> {
        for step in ["initial", "clone"] {
            for change in ["bytes", "identity", "link"] {
                let temp = tempfile::tempdir()?;
                let path = temp.path().canonicalize()?.join("note");
                FAULT.set((step, change));
                assert_eq!(
                    create(&path, "ours").expect_err("stage refusal").kind(),
                    ErrorKind::TimedOut
                );
                assert!(!path.try_exists()?);
                let name = STAGE_PATH.take();
                assert_eq!(
                    fs::read(&name)?,
                    if change == "bytes" { "x" } else { "" }.as_bytes()
                );
                if change == "identity" {
                    assert!(fs::read(name.with_extension("moved"))?.is_empty());
                }
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn save_stage_requires_exact_creation_provenance() {
        let provenance = |value| vec![(c"com.apple.provenance".to_owned(), vec![value])];
        let created = provenance(1);
        assert!(only_creation_provenance(&created, &created));
        assert!(!only_creation_provenance(&created, &provenance(2)));
        let empty = Vec::new();
        assert!(only_creation_provenance(&empty, &empty));
        assert!(!only_creation_provenance(&created, &empty));
        assert!(!only_creation_provenance(&empty, &created));
        let mut extra = created;
        extra.push((c"user.pell.synthetic".to_owned(), vec![1]));
        assert!(!only_creation_provenance(&extra, &extra));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn save_stage_initial_refusal_keeps_attribute_data() -> io::Result<()> {
        use rustix::fs::{XattrFlags, fgetxattr, fsetxattr};
        fn check_attribute(key: &str) -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let stage = tempfile::Builder::new()
                .disable_cleanup(true)
                .tempfile_in(&dir)?;
            fsetxattr(stage.as_file(), key, b"foreign", XattrFlags::CREATE)?;
            let name = stage.path().to_owned();
            FAULT.set(("initial", ""));
            let result = identify_stage(
                stage,
                Arc::new(directory(&dir)?),
                SaveText::Flat("ours"),
                File::try_clone,
            );
            assert!(matches!(result, Err(error) if error.kind() == ErrorKind::TimedOut));
            let mut value = [0; 7];
            assert_eq!(
                fgetxattr(File::open(name)?, key, &mut value[..])?,
                value.len()
            );
            assert_eq!(&value, b"foreign");
            Ok(())
        }

        check_attribute("user.pell.synthetic")?;
        #[cfg(target_os = "macos")]
        check_attribute("com.apple.ResourceFork")?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn save_stage_initial_refusal_keeps_alternate_stream() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let stream = |path: &Path| {
            let mut name = path.as_os_str().to_owned();
            name.push(":extra");
            PathBuf::from(name)
        };
        let stage = tempfile::Builder::new()
            .disable_cleanup(true)
            .make_in(&dir, |path| {
                drop(File::create_new(path)?);
                fs::write(stream(path), "foreign")?;
                // Include DELETE so a mistaken disposition would actually remove the stream.
                File::options()
                    .read(true)
                    .write(true)
                    .access_mode(0xc001_0000)
                    .open(path)
            })?;
        let extra = stream(stage.path());
        let result = identify_stage(
            stage,
            Arc::new(directory(&dir)?),
            SaveText::Flat("ours"),
            File::try_clone,
        );
        assert!(matches!(result, Err(error) if error.kind() == ErrorKind::Unsupported));
        assert_eq!(fs::read(extra)?, b"foreign");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn save_stage_inherited_acl_refuses_without_leaving_empty_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let original = create(&path, "old")?;
        assert!(
            std::process::Command::new("/bin/chmod")
                .args(["+a", "everyone allow read,file_inherit"])
                .arg(&dir)
                .status()?
                .success()
        );
        for _ in 0..2 {
            assert_eq!(
                create(&dir.join("new"), "ours")
                    .expect_err("stage refusal")
                    .kind(),
                ErrorKind::Unsupported
            );
            assert_eq!(
                replace(&path, &original, "ours")
                    .expect_err("stage refusal")
                    .kind(),
                ErrorKind::Unsupported
            );
            assert_eq!(dir.read_dir()?.count(), 1);
            assert_eq!(fs::read(&path)?, b"old");
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn save_stage_partial_metadata_cleanup_preserves_foreign_changes() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        for step in [
            #[cfg(target_os = "macos")]
            "attribute",
            "ownership",
            #[cfg(target_os = "macos")]
            "flags",
            "permissions",
        ] {
            for change in [
                "bytes",
                "mode",
                "early mode",
                #[cfg(target_os = "macos")]
                "removed",
                "identity",
                #[cfg(target_os = "macos")]
                "attribute",
                #[cfg(target_os = "macos")]
                "value",
                "",
            ] {
                if change == "early mode" && step == "permissions" {
                    continue;
                }
                let temp = tempfile::tempdir()?;
                let path = temp.path().canonicalize()?.join("note");
                fs::write(&path, "old")?;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o640))?;
                #[cfg(target_os = "macos")]
                for key in ["org.pell.one", "org.pell.two"] {
                    rustix::fs::fsetxattr(
                        &open_regular(&path, true)?,
                        key,
                        b"value",
                        rustix::fs::XattrFlags::CREATE,
                    )?;
                }
                let original = probe(&path)?;
                FAULT.set((step, change));
                assert_eq!(
                    replace(&path, &original, "ours")
                        .expect_err("stage refusal")
                        .kind(),
                    ErrorKind::TimedOut
                );
                assert!(original.same_read(&path)?);
                assert_eq!(fs::read(&path)?, b"old");
                let unchanged = probe(&path)?;
                assert_eq!(unchanged.access, original.access);
                #[cfg(target_os = "macos")]
                assert_eq!(unchanged.attributes, original.attributes);
                let name = STAGE_PATH.take();
                if change.is_empty() {
                    assert!(!name.try_exists()?, "{step}");
                } else {
                    assert_eq!(
                        fs::read(&name)?,
                        if change == "bytes" { "oursx" } else { "ours" }.as_bytes()
                    );
                    if change == "identity" {
                        assert_eq!(fs::read(name.with_extension("moved"))?, b"ours");
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn settlement_belongs_to_one_save() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let first = Document::new("one");
        let second = Document::new("two");
        for kind in [ErrorKind::StorageFull, ErrorKind::Unsupported] {
            let path = path.with_extension(format!("{kind:?}"));
            FAILURE.set(kind);
            SYNC.set(|file| {
                if file.metadata()?.is_dir() == cfg!(unix) {
                    return Err(FAILURE.get().into());
                }
                Ok(())
            });
            let created = create_snapshot(&path, "", first.content())?;
            assert!(!created.is_settled());
            assert_eq!(fs::read(&path)?, b"one");
            let replaced = replace_snapshot(&path, &created, "", second.content())?;
            assert!(!replaced.is_settled());
            assert_eq!(fs::read(&path)?, b"two");
            assert!(!replace(&path, &replaced, "two")?.is_settled());

            SYNC.set(|_| Ok(()));
            let retry = replace(&path, &replaced, "two")?;
            assert!(retry.is_settled());
            assert!(retry.same_held(&replaced)?);
            assert!(!replaced.is_settled());
            assert!(!probe(&path)?.is_settled());
            let changed = replace(&path, &retry, "three")?;
            assert!(changed.is_settled());
            assert!(create(&path.with_extension(format!("{kind:?}-copy")), "three")?.is_settled());

            SYNC.set(|file| {
                if file.metadata()?.is_file() {
                    Err(ErrorKind::StorageFull.into())
                } else {
                    Ok(())
                }
            });
            let unchanged = replace(&path, &changed, "three")?;
            SYNC.set(File::sync_all);
            assert!(!unchanged.is_settled());
            assert!(unchanged.same_held(&changed)?);
            assert!(changed.is_settled());
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_flush_rechecks_published_and_unchanged_files() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        fn corrupt(mut file: &File) -> io::Result<()> {
            use std::io::Seek;
            file.rewind()?;
            file.write_all(b"bad")
        }
        let flushes: [SyncFile; 3] = [
            corrupt,
            |file| {
                corrupt(file)?;
                Err(ErrorKind::StorageFull.into())
            },
            |_| {
                Handle::fail_next_query(false);
                Err(ErrorKind::StorageFull.into())
            },
        ];
        for (i, flush) in flushes.into_iter().enumerate() {
            let path = root.join(i.to_string());
            let existing = create(&path, "old")?;
            assert!(existing.is_settled());
            let same = root.join(format!("same-{i}"));
            let held = create(&same, "old")?;
            SYNC.set(flush);
            let created = create(&root.join(format!("copy-{i}")), "new");
            let replaced = replace(&path, &existing, "new");
            for result in [created, replaced] {
                let error = SaveError::from(result.expect_err("failed verification"));
                assert!(error.may_have_published());
                assert_eq!(
                    error.kind(),
                    if i == 2 {
                        ErrorKind::Other
                    } else {
                        ErrorKind::AlreadyExists
                    }
                );
            }
            let error = replace(&same, &held, held.text()).expect_err("unchanged verification");
            assert!(!SaveError::from(error).may_have_published());
            SYNC.set(File::sync_all);
            let retry = replace(&path, &probe(&path)?, "retry")?;
            assert!(retry.is_settled());
            assert!(replace(&path, &retry, "retry")?.is_settled());
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_flush_rejects_different_identity_with_identical_bytes() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let other = create(&dir.join("other"), "same")?;
        let text = SaveText::Flat(other.text());
        let (stage, mut cleanup) = stage_in(&dir, directory(&dir)?.into(), text)?;
        write_stage(&mut cleanup, text)?;
        let mut version = staged_version(
            &path,
            &dir,
            text,
            &mut cleanup,
            None,
            File::sync_all,
            |_| Ok(()),
        )?;
        Arc::get_mut(&mut version.file)
            .expect("one owner")
            .set_full(Some(&other.file));
        assert!(!version.file.same(&cleanup.written)?);
        let error = SaveError::from(
            publish_exclusive(cleanup, stage, &path, version).expect_err("different identity"),
        );
        assert!(error.may_have_published());
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path)?, other.text().as_bytes());
        Ok(())
    }

    #[test]
    fn save_panics_respect_publication_and_allow_retry() -> io::Result<()> {
        use std::panic::panic_any;

        struct PanicOnDrop;
        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                panic!("panic payload dropped");
            }
        }

        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let text = SaveText::Flat("ours");
        let refused = publish_new(&path, text, |_| panic_any(PanicOnDrop));
        assert!(!SaveError::from(refused.expect_err("before")).may_have_published());
        assert!(!path.try_exists()?);
        assert_eq!(dir.read_dir()?.count(), 0);
        let held = create(&path, "old")?;
        let refused = replace_checked(&path, &held, text, |_| panic_any(PanicOnDrop));
        assert!(!SaveError::from(refused.expect_err("before")).may_have_published());
        assert_eq!(fs::read(&path)?, b"old");
        assert_eq!(dir.read_dir()?.count(), 1);
        let held = replace(&path, &held, "retry")?;

        let (stage, mut cleanup) = stage_in(&dir, directory(&dir)?.into(), text)?;
        write_stage(&mut cleanup, text)?;
        let during: io::Result<()> = cleanup.publish(|_| panic!("during"));
        assert!(SaveError::from(during.expect_err("during")).may_have_published());
        assert_eq!(fs::read(stage.path())?, b"ours");
        let held = replace(&path, &held, "again")?;

        for expected in [None, Some(&held)] {
            let copy = dir.join("copy");
            let target = if expected.is_some() { &path } else { &copy };
            SYNC.set(|_| panic_any(PanicOnDrop));
            let result = match expected {
                Some(version) => replace(target, version, "ours"),
                None => create(target, "ours"),
            };
            SYNC.set(File::sync_all);
            assert!(SaveError::from(result.expect_err("after")).may_have_published());
            assert_eq!(fs::read(target)?, b"ours");
            replace(target, &probe(target)?, "retry")?;
            assert_eq!(fs::read(target)?, b"retry");
        }
        Ok(())
    }

    #[test]
    fn identity_is_checked_before_reading_and_never_weakens_replace() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let path = root.join("note");
        let before = create(&path, "old")?;
        let other = root.join("other");
        fs::write(&other, "new")?;
        // A hard link would fail even the pre-read metadata check. Identity
        // must refuse the substitution before reaching that check.
        fs::hard_link(&other, root.join("alias"))?;
        let read = |path: &Path| {
            capture(
                path,
                &root,
                &before.parent,
                Some(Expectation::Identity {
                    file: &before.file,
                    editable: true,
                }),
                EDITABLE_LIMIT,
            )
        };
        assert!(matches!(read(&other), Err(e) if e.kind() == ErrorKind::AlreadyExists));
        fs::write(&path, "new")?;
        assert_eq!(read(&path)?.bytes, b"new");
        assert_eq!(
            replace(&path, &before, "ours")
                .expect_err("stale text")
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path)?, b"new");
        Ok(())
    }

    #[test]
    fn identity_query_not_found_leaves_standing_unknown() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let version = create(&path, "text")?;
        for directory in [false, true] {
            Handle::fail_next_query(directory);
            assert_eq!(recheck(&path, &version), Standing::Unknown);
        }
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn identity_query_not_found_is_not_a_missing_parent() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        Handle::fail_next_query(true);
        assert!(same_destination(&dir.join("note"), &dir.join("NOTE")).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn changed_stage_permissions_survive_cleanup() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let result = publish_new(&path, SaveText::Flat("text"), |stage| {
            let mut permissions = stage.path.metadata()?.permissions();
            permissions.set_mode(permissions.mode() ^ 0o100);
            fs::set_permissions(&stage.path, permissions)?;
            Err(ErrorKind::TimedOut.into())
        });
        assert!(matches!(result, Err(e) if e.kind() == ErrorKind::TimedOut));
        assert_eq!(dir.read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn held_destination_matches_path_comparison() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let file = root.join("note");
        let alias = root.join("alias");
        let missing = root.join("absent");
        let missing_parent = root.join("gone/note");
        let upper = root.join("NOTE");
        fs::write(&file, "old")?;
        fs::hard_link(&file, &alias)?;
        let fold = cfg!(any(windows, target_os = "macos"));
        let upper_matches = fold || upper.try_exists()?;
        for (bound, selected, expected) in [
            (&file, &file, Ok(true)),
            (&file, &alias, Ok(true)),
            (&missing, &file, Ok(false)),
            (&file, &missing, Ok(false)),
            (&missing_parent, &file, Ok(false)),
            (
                &file,
                &missing_parent,
                if fold {
                    Err(ErrorKind::NotFound)
                } else {
                    Ok(false)
                },
            ),
            (&file, &upper, Ok(upper_matches)),
            (&missing, &root.join("ABSENT"), Ok(fold)),
            (&file, &root.join("gone/other"), Ok(false)),
            (&missing, &missing, Ok(true)),
            (&missing_parent, &missing_parent, Ok(true)),
        ] {
            let target = identity(selected)?;
            let parent = directory(parent_path(selected)?);
            let held = same_destination_held(bound, target.as_ref(), selected, || {
                parent
                    .as_ref()
                    .map_err(|error| io::Error::from(error.kind()))
            });
            assert_eq!(
                held.map_err(|e| e.kind()),
                expected,
                "{bound:?} vs {selected:?}"
            );
            assert_eq!(
                same_destination(bound, selected).map_err(|e| e.kind()),
                expected
            );
        }
        let held = identity(&alias)?;
        fs::rename(&file, root.join("moved"))?;
        fs::write(&file, "old")?;
        assert!(!same_destination_held(
            &file,
            held.as_ref(),
            &alias,
            || -> io::Result<Handle> { panic!("both files exist") }
        )?);
        Ok(())
    }

    // Inject corruption through the existing writer even where Windows
    // refuses a second write handle.
    fn alter_stage(stage: &StageCleanup<'_>, replacement: &str) -> io::Result<()> {
        use std::io::Seek;
        let mut file = stage.written.as_file();
        file.rewind()?;
        file.set_len(0)?;
        file.write_all(replacement.as_bytes())
    }

    #[test]
    fn cleanup_requires_the_exact_known_write_count() -> io::Result<()> {
        for (replacement, known) in [("ab", true), ("abX", true), ("abcd", true), ("abc", false)] {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let (stage, mut cleanup) =
                stage_in(&dir, Arc::new(directory(&dir)?), SaveText::Flat("abcdef"))?;
            cleanup.write_all(b"abc")?;
            alter_stage(&cleanup, replacement)?;
            if !known {
                cleanup.count = None;
            }
            drop(cleanup);
            let path = stage.path().to_owned();
            drop(stage);
            assert_eq!(fs::read_to_string(path)?, replacement);
        }
        Ok(())
    }

    #[test]
    fn failed_clone_never_removes_a_moved_stage_or_its_substitute() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let mut builder = tempfile::Builder::new();
        builder.disable_cleanup(true);
        #[cfg(windows)]
        let stage = builder.make_in(&dir, pell_file_metadata::create_stage)?;
        #[cfg(unix)]
        let stage = builder.tempfile_in(&dir)?;
        let name = stage.path().to_owned();
        let moved = dir.join("moved");
        let result = identify_stage(
            stage,
            Arc::new(directory(&dir)?),
            SaveText::Flat("ours"),
            |_| {
                fs::rename(&name, &moved)?;
                fs::write(&name, "foreign")?;
                Err(ErrorKind::PermissionDenied.into())
            },
        );
        assert!(matches!(result, Err(e) if e.kind() == ErrorKind::PermissionDenied));
        assert_eq!(fs::read(name)?, b"foreign");
        assert!(fs::read(moved)?.is_empty());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn failed_clone_disposes_only_an_unchanged_empty_stage() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        for bytes in ["", "other"] {
            let stage = tempfile::Builder::new()
                .disable_cleanup(true)
                .make_in(&dir, pell_file_metadata::create_stage)?;
            let name = stage.path().to_owned();
            let result = identify_stage(
                stage,
                Arc::new(directory(&dir)?),
                SaveText::Flat("ours"),
                |mut file| {
                    file.write_all(bytes.as_bytes())?;
                    Err(ErrorKind::PermissionDenied.into())
                },
            );
            assert!(matches!(result, Err(e) if e.kind() == ErrorKind::PermissionDenied));
            if bytes.is_empty() {
                assert!(!name.try_exists()?);
            } else {
                assert_eq!(fs::read_to_string(name)?, bytes);
            }
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn full_identity_controls_files_parents_stages_and_listed_reads() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let mut version = create(&path, "text")?;
        let listed = crate::listing::Root::open(&dir)?.open_file(Path::new("note"))?;
        let other = create(&dir.join("other"), "text")?;
        Arc::get_mut(&mut version.file)
            .expect("one owner")
            .set_full(Some(&other.file));
        assert!(!version.same_object(&path)?);
        assert!(!version.same_listed(&listed)?);
        assert_eq!(recheck(&path, &version), Standing::Changed);
        Arc::get_mut(&mut version.file)
            .expect("one owner")
            .set_full(None);
        assert!(version.same_object(&path).is_err());
        assert!(version.same_listed(&listed).is_err());
        assert_eq!(recheck(&path, &version), Standing::Unknown);
        let mut parent = directory(&dir)?;
        parent.set_full(Some(&other.file));
        assert_eq!(
            check_parent(&dir, &parent)
                .expect_err("different parent")
                .kind(),
            ErrorKind::AlreadyExists
        );
        parent.set_full(None);
        assert_eq!(
            check_parent(&dir, &parent)
                .expect_err("unknown parent")
                .kind(),
            ErrorKind::Unsupported
        );
        let (stage, mut cleanup) = stage_in(&dir, Arc::new(directory(&dir)?), SaveText::Flat(""))?;
        cleanup.written.set_full(Some(&other.file));
        assert!(cleanup.open_owned().is_err());
        drop(cleanup);
        assert!(stage.path().try_exists()?);
        Ok(())
    }

    #[test]
    fn failed_stage_readback_keeps_the_stage_even_if_a_retry_would_work() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let mut name = PathBuf::new();
        let result = publish_new(&dir.join("note"), SaveText::Flat("ours"), |stage| {
            name = stage.path.clone();
            Handle::fail_next_query(false);
            Ok(())
        });
        assert!(matches!(result, Err(e) if e.kind() == ErrorKind::Other));
        assert_eq!(fs::read(name)?, b"ours");
        Ok(())
    }

    #[test]
    fn copy_hint_respects_volume_case_and_stops_at_twenty_without_clobbering() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("Note.md");
        let hint = |name: &str| Some((dir.clone(), Some(name.to_owned())));
        assert_eq!(suggest_copy(&path), hint("Note 2.md"));
        fs::write(dir.join("NOTE 2.MD"), "other")?;
        let expected = if dir.join("Note 2.md").exists() {
            "Note 3.md"
        } else {
            "Note 2.md"
        };
        assert_eq!(suggest_copy(&path), hint(expected));
        for n in 2..=20 {
            let item = dir.join(format!("Note {n}.md"));
            if !item.exists() {
                fs::create_dir(item)?;
            }
        }
        assert_eq!(suggest_copy(&path), Some((dir.clone(), None)));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert_eq!(
                suggest_copy(&dir.join(std::ffi::OsStr::from_bytes(b"bad\xff"))),
                Some((dir.clone(), None))
            );
        }
        let hint = dir.join("race.md");
        let (stage, mut cleanup) =
            stage_in(&dir, Arc::new(directory(&dir)?), SaveText::Flat("ours"))?;
        cleanup.write_all(b"ours")?;
        let version = staged_version(
            &hint,
            &dir,
            SaveText::Flat("ours"),
            &mut cleanup,
            None,
            File::sync_all,
            |_| Ok(()),
        )?;
        fs::write(&hint, "theirs")?;
        let error = SaveError::from(
            publish_exclusive(cleanup, stage, &hint, version).expect_err("name taken"),
        );
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert!(error.may_have_published());
        assert_eq!(fs::read(hint)?, b"theirs");
        assert!(suggest_copy(&dir.join("gone/Note.md")).is_none());
        Ok(())
    }

    #[test]
    fn publication_boundary_preserves_each_save_cause() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        let before = create(&path, "original")?;
        for kind in [
            ErrorKind::StorageFull,
            ErrorKind::QuotaExceeded,
            ErrorKind::PermissionDenied,
            ErrorKind::ReadOnlyFilesystem,
            ErrorKind::ResourceBusy,
            ErrorKind::Unsupported,
        ] {
            let text = SaveText::Flat("ours");
            for result in [
                publish_new(&dir.join("new"), text, |_| Err(kind.into())),
                replace_checked(&path, &before, text, |_| Err(kind.into())),
            ] {
                let error = SaveError::from(result.expect_err("before publication"));
                assert_eq!(error.kind(), kind);
                assert!(!error.may_have_published());
            }
            let (_stage, cleanup) = stage_in(&dir, Arc::new(directory(&dir)?), text)?;
            let error = SaveError::from(
                cleanup
                    .publish::<()>(|_| Err(kind.into()))
                    .expect_err("publication failed"),
            );
            assert_eq!(error.kind(), kind);
            assert!(error.may_have_published());
        }
        Ok(())
    }

    #[test]
    fn unclear_publication_error_keeps_the_stage() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let (stage, mut cleanup) =
            stage_in(&dir, Arc::new(directory(&dir)?), SaveText::Flat("ours"))?;
        cleanup.write_all(b"ours")?;
        let name = stage.path().to_owned();
        let error = cleanup
            .publish::<()>(|_| Err(ErrorKind::TimedOut.into()))
            .expect_err("publication outcome unknown");
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        drop(stage);
        assert_eq!(fs::read(name)?, b"ours");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn mixed_reopened_identity_precedes_a_changed_descriptor() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let version = create(&path, "text")?;
        let mut current = Handle::strict(File::open(&path)?)?;
        let mut expected = Expected::original(&version);
        expected.security = b"different";
        assert_eq!(
            check_reopened(&version.file, &current, Some(&expected))
                .expect_err("descriptor")
                .kind(),
            ErrorKind::AlreadyExists
        );
        current.set_full(None);
        assert_eq!(
            check_reopened(&version.file, &current, Some(&expected))
                .expect_err("mixed")
                .kind(),
            ErrorKind::Unsupported
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_stage_denies_writers_until_publication() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let check = |stage: &StageCleanup<'_>| {
            let error = File::options()
                .write(true)
                .open(&stage.path)
                .expect_err("second writer");
            assert_eq!(error.raw_os_error(), Some(32)); // ERROR_SHARING_VIOLATION
            assert!(File::open(&stage.path).is_ok());
            let editable = capture(
                &stage.path,
                parent_path(&stage.path)?,
                &stage.parent,
                Some(Expectation::Identity {
                    file: &stage.written,
                    editable: true,
                }),
                EDITABLE_LIMIT,
            );
            assert!(matches!(editable, Err(e) if e.raw_os_error() == Some(32)));
            Ok(())
        };
        let version = publish_new(&path, SaveText::Flat("first"), check)?;
        let saved = replace_checked(&path, &version, SaveText::Flat("second"), check)?;
        fs::write(&path, "other")?;
        assert_eq!(recheck(&path, &saved), Standing::Changed);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_identification_failure_disposes_the_empty_stage() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let parent = Arc::new(directory(&dir)?);
        Handle::fail_next_query(false);
        let result = stage_in(&dir, parent, SaveText::Flat("ours"));
        assert!(matches!(result, Err(e) if e.kind() == ErrorKind::Other));
        assert_eq!(dir.read_dir()?.count(), 0);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_denied_disposition_never_falls_back_to_the_name() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let (stage, mut cleanup) = stage_in(&dir, Arc::new(directory(&dir)?), SaveText::Flat(""))?;
        let name = stage.path().to_owned();
        cleanup.written = Handle::strict(File::open(&name)?)?;
        assert_eq!(
            pell_file_metadata::delete_stage(cleanup.written.as_file())
                .expect_err("no DELETE access")
                .kind(),
            ErrorKind::PermissionDenied
        );
        drop(cleanup);
        drop(stage);
        assert!(name.try_exists()?);
        fs::remove_file(name)?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_disposition_follows_the_handle_after_a_move() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let name = dir.join("stage");
        let moved = dir.join("moved");
        let file = pell_file_metadata::create_stage(&name)?;
        fs::rename(&name, &moved)?;
        fs::write(&name, "foreign")?;
        pell_file_metadata::delete_stage(&file)?;
        drop(file);
        assert!(!moved.try_exists()?);
        assert_eq!(fs::read(name)?, b"foreign");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_cleanup_waits_for_close() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let (stage, cleanup) = stage_in(&dir, Arc::new(directory(&dir)?), SaveText::Flat(""))?;
        let name = stage.path().to_owned();
        let held = File::open(&name)?;
        drop(cleanup);
        drop(stage);
        assert_eq!(held.metadata()?.len(), 0);
        drop(held);
        assert!(!name.try_exists()?);
        Ok(())
    }

    #[test]
    fn snapshot_round_trip_preserves_prefix_and_all_chunks() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let bom = "\u{feff}";
        let body = format!("{bom}{}end", "日\r\n🌱\te\u{301}\r".repeat(1500));
        let document = Document::new(&body);
        let content = document.content();
        assert!(content.chunks(0..body.len()).expect("full range").count() > 1);
        let first = create_snapshot(&path, bom, content)?;
        assert_eq!(first.text(), format!("{bom}{body}"));
        assert_eq!(fs::read(&path)?, first.text().as_bytes());
        let unchanged = replace_snapshot(&path, &first, bom, content)?;
        assert!(unchanged.file.same(&first.file)?);
        let changed = replace_snapshot(&path, &first, "", content)?;
        assert!(!changed.file.same(&first.file)?);
        assert_eq!(changed.text(), body);
        assert_eq!(probe(&path)?.text(), body);
        fs::write(&path, "external")?;
        assert_eq!(
            replace_snapshot(&path, &changed, "", content)
                .expect_err("stale no-op")
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path)?, b"external");
        Ok(())
    }

    #[test]
    fn snapshot_admission_counts_prefix_and_checks_late_controls_before_io() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let bom = "\u{feff}";
        let body = "x".repeat(EDITABLE_LIMIT - bom.len());
        let document = Document::new(&body);
        let missing = path.join("missing");
        for prefix in ["x", "\u{feff}\u{feff}"] {
            assert_eq!(
                create_snapshot(&missing, prefix, document.content())
                    .expect_err("prefix")
                    .kind(),
                ErrorKind::InvalidInput
            );
        }
        for (prefix, suffix) in [(bom, "x"), ("", "\0"), ("", "\u{85}")] {
            let invalid = Document::new(&format!("{body}{suffix}"));
            assert_eq!(
                create_snapshot(&missing, prefix, invalid.content())
                    .expect_err("invalid text")
                    .kind(),
                ErrorKind::InvalidData
            );
        }
        let full = create_snapshot(&path, bom, document.content())?;
        assert_eq!(full.text(), format!("{bom}{body}"));
        let empty = Document::new("");
        let prefix_only = replace_snapshot(&path, &full, bom, empty.content())?;
        assert_eq!(prefix_only.text(), bom);
        replace_snapshot(&path, &prefix_only, "", empty.content())?;
        assert!(fs::read(path)?.is_empty());
        Ok(())
    }

    #[test]
    fn mismatched_stage_parent_is_refused_before_writing_draft_bytes() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let original = root.join("original");
        let substitute = root.join("substitute");
        fs::create_dir(&original)?;
        fs::create_dir(&substitute)?;
        let parent = Arc::new(directory(&original)?);
        let error = stage_in(&substitute, parent, SaveText::Flat("private draft"))
            .and_then(|(mut stage, _cleanup)| stage.write_all(b"private draft"))
            .expect_err("the directory no longer matches the captured parent");
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(original.read_dir()?.count(), 0);
        // Cleanup cannot claim the name in the other directory.
        let mut entries = substitute.read_dir()?;
        let stage = entries.next().expect("empty stage retained")?;
        assert!(fs::read(stage.path())?.is_empty());
        assert!(entries.next().is_none());
        Ok(())
    }

    #[test]
    fn failed_publication_leaves_substituted_stages_untouched() -> io::Result<()> {
        let document = Document::new("ours");
        let text = SaveText::Snapshot("", document.content());
        for replacing in [false, true] {
            for hook_fails in [false, true] {
                let dir = tempfile::tempdir()?;
                let path = dir.path().canonicalize()?.join("note.txt");
                let moved = path.with_extension("moved");
                let mut substituted = PathBuf::new();
                let swap = |cleanup: &StageCleanup<'_>| {
                    let stage = &cleanup.path;
                    substituted = stage.to_owned();
                    fs::rename(stage, &moved)?;
                    if hook_fails {
                        fs::write(stage, "foreign")?;
                        return Err(ErrorKind::TimedOut.into());
                    }
                    fs::write(stage, fs::read(&moved)?)?;
                    Ok(())
                };
                let error = if replacing {
                    let before = create(&path, "original")?;
                    let result = replace_checked(&path, &before, text, swap);
                    assert_eq!(fs::read(&path)?, b"original");
                    result
                } else {
                    let result = publish_new(&path, text, swap);
                    assert!(!path.exists());
                    result
                }
                .expect_err("stage identity changed or hook failed");
                assert_eq!(fs::read(moved)?, b"ours");
                if hook_fails {
                    assert_eq!(error.kind(), ErrorKind::TimedOut);
                    assert_eq!(fs::read(substituted)?, b"foreign");
                } else {
                    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
                    assert_eq!(fs::read(substituted)?, b"ours");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn failed_create_does_not_remove_a_substitute_on_error_drop() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let path = root.join("taken.txt");
        fs::write(&path, "original")?;
        let (mut stage, cleanup) =
            stage_in(&root, Arc::new(directory(&root)?), SaveText::Flat("ours"))?;
        stage.write_all(b"ours")?;
        let error = stage.persist_noclobber(&path).expect_err("occupied name");
        let name = error.file.path().to_owned();
        let moved = root.join("moved");
        fs::rename(&name, &moved)?;
        fs::write(&name, "foreign")?;
        drop(error);
        drop(cleanup);
        assert_eq!(fs::read(name)?, b"foreign");
        assert_eq!(fs::read(moved)?, b"ours");
        assert_eq!(fs::read(path)?, b"original");
        Ok(())
    }

    #[test]
    fn snapshot_stage_must_match_through_exhaustion() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let base = "x".repeat(12000);
        let document = Document::new(&format!("{base}a"));
        let text = SaveText::Snapshot("\u{feff}", document.content());
        let before = create(&path, "original")?;
        for tail in ["", "b", "ab"] {
            let mut retained = PathBuf::new();
            let error = replace_checked(&path, &before, text, |stage| {
                retained = stage.path.clone();
                alter_stage(stage, &format!("\u{feff}{base}{tail}"))
            })
            .expect_err("changed stage");
            assert_eq!(error.kind(), ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&path)?, b"original");
            assert_eq!(
                fs::read_to_string(retained)?,
                format!("\u{feff}{base}{tail}")
            );
        }
        Ok(())
    }

    #[test]
    fn held_object_follows_rename_but_not_identical_replacement() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let path = root.join("note");
        let moved = root.join("moved");
        fs::write(&path, "original")?;
        let version = probe(&path)?;
        fs::rename(&path, &moved)?;
        assert!(!version.same_object(&path)?);
        fs::write(&path, "original")?;
        assert!(!version.same_object(&path)?);
        assert!(version.same_object(&moved)?);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn reads_through_links_find_the_held_object_but_writes_refuse_them() -> io::Result<()> {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let folder = root.join("folder");
        fs::create_dir(&folder)?;
        let path = folder.join("note");
        fs::write(&path, "original")?;
        let version = probe(&path)?;
        symlink(&path, root.join("link"))?;
        symlink(&folder, root.join("linked"))?;
        for alias in [root.join("link"), root.join("linked/note")] {
            assert!(version.same_read(&alias)?);
            assert!(replace(&alias, &version, "changed").is_err());
        }
        assert!(version.same_object(&root.join("link")).is_err());

        // The link now leads to another file with the same bytes.
        fs::rename(&path, folder.join("moved"))?;
        fs::write(&path, "original")?;
        assert!(!version.same_read(&root.join("link"))?);
        assert!(version.same_read(&folder.join("moved"))?);
        assert!(!version.same_read(&folder)?);
        assert!(version.same_read(&root.join("missing")).is_err());
        assert_eq!(fs::read(path)?, b"original");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_file_or_its_folder_is_a_conflict() -> io::Result<()> {
        use std::os::unix::fs::symlink;

        for through_folder in [false, true] {
            let dir = tempfile::tempdir()?;
            let root = dir.path().canonicalize()?;
            let folder = root.join("folder");
            fs::create_dir(&folder)?;
            let path = folder.join("note");
            let before = create(&path, "original")?;
            // Same bytes and even the same object, now reached through a link.
            let (original, moved) = if through_folder {
                (&folder, root.join("moved"))
            } else {
                (&path, folder.join("moved"))
            };
            fs::rename(original, &moved)?;
            symlink(&moved, original)?;
            for text in ["original", "ours"] {
                assert_eq!(
                    replace(&path, &before, text)
                        .expect_err("a link took the captured place")
                        .kind(),
                    ErrorKind::AlreadyExists
                );
            }
            assert_eq!(fs::read(&path)?, b"original");
            assert!(fs::symlink_metadata(original)?.is_symlink());
            assert_eq!(
                folder.read_dir()?.count(),
                if through_folder { 1 } else { 2 }
            );
        }
        Ok(())
    }

    #[test]
    fn existing_case_variants_use_object_identity() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        assert!(!same_destination(
            &root.join("missing/note"),
            &root.join("note")
        )?);
        let lower = root.join("note");
        let upper = root.join("NOTE");
        fs::write(&lower, "first")?;
        match File::create_new(&upper) {
            Ok(_) => assert!(!same_destination(&lower, &upper)?),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                assert!(same_destination(&lower, &upper)?);
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    #[test]
    fn destination_aliases_do_not_renew_authority() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let path = root.join("note.txt");
        fs::write(&path, "original")?;
        let alias = root.join("alias");
        fs::hard_link(&path, &alias)?;
        assert!(same_destination(&path, &alias)?);
        assert!(!same_destination(&path, &root.join("other.txt"))?);
        #[cfg(any(windows, target_os = "macos"))]
        assert!(same_destination(&path, &root.join("NOTE.txt"))?);
        Ok(())
    }

    #[test]
    fn embedded_nul_cannot_publish_to_a_shorter_name() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        assert_eq!(
            create(&root.join("note\0.txt"), "secret")
                .expect_err("invalid name")
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(root.read_dir()?.count(), 0);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn extra_stream_prevents_replacement() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let path = root.join("note.txt");
        let version = create(&path, "original")?;
        let stream = root.join("note.txt:extra");
        fs::write(&stream, "additional data")?;
        assert!(probe(&path).is_err());
        assert!(replace(&path, &version, "changed").is_err());
        assert_eq!(fs::read(path)?, b"original");
        assert_eq!(fs::read(stream)?, b"additional data");
        Ok(())
    }

    #[test]
    fn bounded_probe_refuses_longer_files_and_clamps_to_the_edit_limit() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("settings.toml");
        save_new(&path, &"x".repeat(16))?;
        assert_eq!(probe_within(&path, 16)?.text(), "x".repeat(16));
        assert_eq!(
            probe_within(&path, 15).expect_err("too long").kind(),
            ErrorKind::InvalidData
        );
        let version = probe_within(&path, 16)?;
        assert_eq!(replace(&path, &version, "y")?.text(), "y");

        let large = dir.path().canonicalize()?.join("large.txt");
        fs::write(&large, "x".repeat(EDITABLE_LIMIT + 1))?;
        assert_eq!(
            probe_within(&large, usize::MAX)
                .expect_err("clamped")
                .kind(),
            ErrorKind::InvalidData
        );
        Ok(())
    }

    #[test]
    fn exact_reopen_including_the_edit_limit() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let limit = "x".repeat(EDITABLE_LIMIT);
        for (i, text) in [
            "",
            "\u{feff}",
            "\u{feff}\u{feff}a\r\n日\re\u{301}\n🌱",
            &limit,
        ]
        .iter()
        .enumerate()
        {
            let path = dir.path().canonicalize()?.join(i.to_string());
            save_new(&path, text)?;
            let page = Reader::open(&path)
                .expect("valid test fixture")
                .page(0)
                .expect("valid test fixture");
            let (prefix, body) = page.editable_copy().expect("valid test fixture");
            assert_eq!([prefix, body.as_bytes()].concat(), text.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn failures_leave_no_partial_file_and_never_clobber_a_racing_writer() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("draft.txt");
        assert!(save_new(&path, &"x".repeat(EDITABLE_LIMIT + 1)).is_err());
        assert!(save_new(&path, "x\0").is_err());
        assert!(
            publish_new(&path, SaveText::Flat("ours"), |_| {
                Err(io::Error::other("publication interrupted"))
            })
            .is_err()
        );
        assert_eq!(dir.path().read_dir()?.count(), 0);
        let race = publish_new(&path, SaveText::Flat("ours"), |_| {
            fs::File::create_new(&path)?.write_all(b"theirs")
        });
        assert!(race.is_err());
        assert!(save_new(&path, "retry").is_err());
        assert_eq!(fs::read(path)?, b"theirs");
        assert_eq!(dir.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn interrupted_stage_write_resumes_without_losing_bytes() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let before = create(&path, "original")?;
        let text = "\u{feff}new\r\n日";
        let after = replace_with_writer(
            &path,
            &before,
            SaveText::Flat(text),
            Coordination::Process,
            |stage, text| {
                let mut writer = ShortWriter {
                    stage,
                    calls: 0,
                    fail: false,
                };
                write_stage(&mut writer, text)?;
                assert!(writer.calls > 2);
                Ok(())
            },
            |_| Ok(()),
        )
        .map_err(io::Error::from)?;
        assert_eq!(after.text(), text);
        assert_eq!(fs::read(path)?, text.as_bytes());
        Ok(())
    }

    struct ShortWriter<'a> {
        stage: &'a mut dyn Write,
        calls: usize,
        fail: bool,
    }

    impl Write for ShortWriter<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.calls += 1;
            match self.calls {
                2 => Err(ErrorKind::Interrupted.into()),
                3 if self.fail => Err(ErrorKind::StorageFull.into()),
                _ => {
                    let n = bytes.len().min(2);
                    self.stage.write_all(&bytes[..n])?;
                    Ok(n)
                }
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            self.stage.flush()
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacement_refuses_stage_mode_changes_during_write() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        let before = create(&path, "original")?;
        let mut name = PathBuf::new();
        let result = replace_with_writer(
            &path,
            &before,
            SaveText::Flat("ours"),
            Coordination::Process,
            |stage, text| {
                write_stage(stage, text)?;
                name = stage.path.clone();
                let mut permissions = fs::metadata(&name)?.permissions();
                permissions.set_mode(permissions.mode() ^ 0o100);
                fs::set_permissions(&name, permissions)
            },
            |_| panic!("unexpected mode was overwritten"),
        );
        assert_eq!(
            io::Error::from(result.expect_err("changed mode")).kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path)?, b"original");
        assert_eq!(fs::read(&name)?, b"ours");
        assert_ne!(fs::metadata(name)?.permissions().mode() & 0o100, 0);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn replacement_keeps_competing_attribute_with_the_same_name() -> io::Result<()> {
        use rustix::fs::{XattrFlags, fsetxattr};
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?.join("note");
        create(&path, "original")?;
        let key = "org.pell.synthetic";
        fsetxattr(
            &open_regular(&path, true)?,
            key,
            b"source",
            XattrFlags::CREATE,
        )?;
        let before = probe(&path)?;
        let mut name = PathBuf::new();
        let result = replace_with_writer(
            &path,
            &before,
            SaveText::Flat("ours"),
            Coordination::Process,
            |stage, text| {
                write_stage(stage, text)?;
                name = stage.path.clone();
                fsetxattr(stage.written.as_file(), key, b"outside", XattrFlags::CREATE)?;
                Ok(())
            },
            |_| panic!("competing attribute was overwritten"),
        );
        assert_eq!(
            io::Error::from(result.expect_err("changed attributes")).kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(path)?, b"original");
        assert_eq!(fs::read(&name)?, b"ours");
        let attributes = mac_attributes(&File::open(name)?)?;
        assert!(
            attributes
                .iter()
                .any(|(k, v)| k.to_bytes() == key.as_bytes() && v == b"outside")
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn failed_sync_removes_only_the_verified_finished_stage() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?;
        let path = dir.join("note");
        fs::write(&path, "original")?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        let original = probe(&path)?;
        let text = SaveText::Flat("ours");
        for changed in [false, true] {
            let (stage, mut cleanup) = stage_in(&dir, Arc::clone(&original.parent), text)?;
            write_stage(&mut cleanup, text)?;
            let result = staged_version(
                &path,
                &dir,
                text,
                &mut cleanup,
                Some((&original, &fs::metadata(&path)?)),
                |file| {
                    assert_eq!(access(&file.metadata()?), original.access);
                    if changed {
                        file.set_permissions(fs::Permissions::from_mode(0o640))?;
                    }
                    Err(ErrorKind::StorageFull.into())
                },
                |_| panic!("sync failed"),
            );
            assert!(matches!(result, Err(e) if e.kind() == ErrorKind::StorageFull));
            drop(cleanup);
            assert_eq!(stage.path().try_exists()?, changed);
            assert_eq!(fs::read(&path)?, b"original");
        }
        Ok(())
    }

    #[test]
    fn failed_stage_writes_and_late_errors_preserve_the_destination() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let before = create(&path, "original")?;
        // A short write fails before these attributes are applied. A failure
        // after sync must clean up against the finished metadata instead.
        #[cfg(target_os = "macos")]
        let before = {
            use rustix::fs::{XattrFlags, fsetxattr};
            fsetxattr(
                before.file.as_file(),
                "org.pell.synthetic",
                b"original",
                XattrFlags::empty(),
            )?;
            probe(&path)?
        };
        let check_original = || -> io::Result<()> {
            assert_eq!(fs::read(&path)?, b"original");
            assert!(probe(&path)?.file.same(&before.file)?);
            assert_eq!(dir.path().read_dir()?.count(), 1);
            Ok(())
        };
        let document = Document::new(&"replacement".repeat(1500));
        for text in [
            SaveText::Flat("replacement"),
            SaveText::Snapshot("", document.content()),
        ] {
            let error = replace_with_writer(
                &path,
                &before,
                text,
                Coordination::Process,
                |stage, text| {
                    let mut writer = ShortWriter {
                        stage,
                        calls: 0,
                        fail: true,
                    };
                    let result = write_stage(&mut writer, text);
                    assert_eq!(writer.calls, 3);
                    assert_eq!(fs::read(&stage.path)?, b"re");
                    result
                },
                |_| panic!("partial write reached publication"),
            )
            .expect_err("stage ran out of space");
            assert_eq!(io::Error::from(error).kind(), ErrorKind::StorageFull);
            check_original()?;
        }

        let error = replace_checked(&path, &before, SaveText::Flat("replacement"), |stage| {
            assert_eq!(fs::read(&stage.path)?, b"replacement");
            Err(ErrorKind::TimedOut.into())
        })
        .expect_err("failure after sync");
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        check_original()
    }

    #[test]
    fn checked_round_trip_and_unchanged_save_keep_exact_bytes() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let first = create(&path, "\u{feff}old\r\n")?;
        assert_eq!(first.text(), "\u{feff}old\r\n");
        let before = probe(&path)?;
        assert!(first.file.same(&before.file)?);

        let modified = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        File::options()
            .write(true)
            .open(&path)?
            .set_modified(modified)?;
        let modified = fs::metadata(&path)?.modified()?;
        let unchanged = replace(&path, &before, before.text())?;
        assert!(unchanged.file.same(&before.file)?);
        assert_eq!(fs::metadata(&path)?.modified()?, modified);

        let after = replace(&path, &before, "\u{feff}new\r\n")?;
        let on_disk = probe(&path)?;
        assert!(after.file.same(&on_disk.file)?);
        assert!(!after.file.same(&before.file)?);
        assert_eq!(after.access, before.access);
        assert_eq!(after.text(), "\u{feff}new\r\n");
        assert_eq!(on_disk.text(), after.text());
        Ok(())
    }

    #[test]
    fn external_change_after_staging_leaves_the_other_writer_intact() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let before = create(&path, "old")?;
        let result = replace_checked(&path, &before, SaveText::Flat("ours"), |_| {
            fs::write(&path, "new")
        });
        #[cfg(windows)]
        {
            let error = result.expect_err("write during the hold");
            assert_eq!(error.raw_os_error(), Some(32));
            assert_eq!(fs::read(&path)?, b"old");
            fs::write(&path, "new")?;
        }
        #[cfg(not(windows))]
        assert_eq!(
            result
                .expect_err("the other writer changed the bytes")
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path)?, b"new");
        assert_eq!(
            replace(&path, &before, before.text())
                .expect_err("stale no-op")
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(dir.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn deletion_and_same_byte_replacement_conflict() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let before = create(&path, "old")?;
        let error = replace_checked(&path, &before, SaveText::Flat("ours"), |_| {
            fs::remove_file(&path)
        })
        .expect_err("the destination disappeared");
        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert!(!path.exists());

        let replacement = create(&path, "old")?;
        assert!(!replacement.file.same(&before.file)?);
        let error = replace(&path, &before, "ours").expect_err("the identity changed");
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(path)?, b"old");
        Ok(())
    }

    #[test]
    fn read_only_change_after_staging_blocks_replacement() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let before = create(&path, "old")?;
        let permissions = fs::metadata(&path)?.permissions();
        let mut read_only = permissions.clone();
        read_only.set_readonly(true);
        let result = replace_checked(&path, &before, SaveText::Flat("ours"), |_| {
            fs::set_permissions(&path, read_only)
        });
        fs::set_permissions(&path, permissions)?;
        assert_eq!(
            result.expect_err("the file became read-only").kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read(path)?, b"old");
        assert_eq!(dir.path().read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn changed_stage_is_never_published() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let tamper = |stage: &StageCleanup<'_>| alter_stage(stage, "new");
        assert!(publish_new(&path, SaveText::Flat("old"), tamper).is_err());
        assert!(!path.exists());
        let before = create(&path, "old")?;
        assert!(replace_checked(&path, &before, SaveText::Flat("ours"), tamper).is_err());
        assert_eq!(fs::read(path)?, b"old");
        assert_eq!(dir.path().read_dir()?.count(), 3);
        Ok(())
    }

    #[test]
    fn hard_links_and_ineligible_bytes_are_refused() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        fs::write(&path, b"old")?;
        fs::hard_link(&path, path.with_extension("alias"))?;
        assert_eq!(
            probe(&path).expect_err("hard link").kind(),
            ErrorKind::Unsupported
        );
        let path = path.with_extension("bad");
        for bytes in [&b"\xff"[..], b"\0", &vec![b'x'; EDITABLE_LIMIT + 1]] {
            fs::write(&path, bytes)?;
            assert_eq!(
                probe(&path).expect_err("ineligible text").kind(),
                ErrorKind::InvalidData
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_in_the_path_are_refused() -> io::Result<()> {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let real_dir = root.join("real");
        fs::create_dir(&real_dir)?;
        let real_path = real_dir.join("note.txt");
        create(&real_path, "original")?;
        symlink(&real_path, root.join("alias.txt"))?;
        symlink(&real_dir, root.join("alias"))?;
        for path in [root.join("alias.txt"), root.join("alias/note.txt")] {
            assert_eq!(
                probe(&path).expect_err("symlink").kind(),
                ErrorKind::Unsupported
            );
        }
        assert_eq!(
            create(&root.join("alias/fresh.txt"), "new")
                .expect_err("directory symlink")
                .kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(fs::read(real_path)?, b"original");
        assert!(!real_dir.join("fresh.txt").exists());
        Ok(())
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_save_preserves_extended_attributes() -> io::Result<()> {
        use rustix::fs::{XattrFlags, fsetxattr};

        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        create(&path, "old")?;
        let file = open_regular(&path, true)?;
        let tags = concat!(
            "<?xml version=\"1.0\"?>",
            "<plist version=\"1.0\"><array><string>Test</string></array></plist>"
        );
        let quarantine = "0081;00000000;Pell;00000000-0000-0000-0000-000000000000";
        for (name, value) in [
            ("com.apple.metadata:_kMDItemUserTags", tags.as_bytes()),
            ("com.apple.quarantine", quarantine.as_bytes()),
            ("org.pell.synthetic", &b"\x00\xff"[..]),
            ("org.pell.empty", &b""[..]),
        ] {
            fsetxattr(&file, name, value, XattrFlags::empty())?;
        }
        let original = mac_attributes(&file)?;
        let original_flags = access(&file.metadata()?).3;
        let before = probe(&path)?;
        let saved = replace(&path, &before, "new\r\n")?;
        assert_eq!(fs::read(&path)?, b"new\r\n");
        assert_eq!(mac_attributes(&open_regular(&path, false)?)?, original);
        assert_eq!(probe(&path)?.attributes, saved.attributes);
        assert_eq!(access(&path.metadata()?).3, original_flags);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_attribute_changes_on_source_or_stage_conflict() -> io::Result<()> {
        use rustix::fs::{XattrFlags, fsetxattr};

        for (change_stage, interrupted) in [(true, false), (true, true), (false, false)] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().canonicalize()?.join("note.txt");
            create(&path, "old")?;
            let before = probe(&path)?;
            let error = replace_checked(&path, &before, SaveText::Flat("new"), |stage| {
                let target = if change_stage { &stage.path } else { &path };
                let file = open_regular(target, true)?;
                fsetxattr(&file, "org.pell.synthetic", b"changed", XattrFlags::empty())?;
                if interrupted {
                    return Err(ErrorKind::TimedOut.into());
                }
                Ok(())
            })
            .expect_err("attribute changes invalidate the captured version");
            assert_eq!(
                error.kind(),
                if interrupted {
                    ErrorKind::TimedOut
                } else {
                    ErrorKind::AlreadyExists
                }
            );
            assert_eq!(fs::read(&path)?, b"old");
            assert_eq!(
                dir.path().read_dir()?.count(),
                if change_stage { 2 } else { 1 }
            );
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_extended_acl_refuses_probe_and_replacement() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().canonicalize()?.join("note.txt");
        let before = create(&path, "old")?;
        assert!(
            std::process::Command::new("/bin/chmod")
                .args(["+a", "everyone allow read"])
                .arg(&path)
                .status()?
                .success()
        );
        assert_eq!(
            probe(&path).expect_err("extended ACL").kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(
            replace(&path, &before, "new")
                .expect_err("extended ACL")
                .kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(fs::read(path)?, b"old");
        Ok(())
    }
}
