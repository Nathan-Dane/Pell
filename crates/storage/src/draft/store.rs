//! Keep drafts in private files below a folder the host chooses.
//!
//! Each draft has a folder named by its identity. It holds a lease and one
//! journal, or two while a new checkpoint replaces the old journal. A journal
//! is named by the sequence of its checkpoint, so `recover` can check both.
//!
//! Every write goes to a journal this process created. After a failed write or
//! sync that journal is never appended to again. After a refused edit, or a
//! checkpoint that failed to replace it with different text, it takes no
//! further edits but can still sync the ones it holds. Only a fresh checkpoint
//! resumes protection, and the last durable journal stays until it succeeds.
//! Nothing here reads, names or writes the document a draft came from.
//!
//! No host uses this store yet. A durable sequence means these calls succeeded:
//!
//! - Every system: the journal's bytes were synced. A checkpoint was also read
//!   back and compared.
//! - Unix: so were the folder entries for the journal, the draft and the root.
//!   Folders above the root's parent are the host's concern.
//! - Windows: folder entries are not synced. A power loss could drop a new
//!   journal, draft or root even though its bytes were.
//!
//! Tests cover failed calls and interrupted steps, not a real power loss. A
//! disk or file system that ignores a sync can still lose a durable edit.

use super::{DraftId, FRAME_BYTES, Prefix, Stop, encode, recover, replay};
use crate::save;
use pell_document::EDITABLE_LIMIT;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

/// Bounds replay after a crash as well as the size of each file.
const SUFFIX_RECORDS: usize = 4096;
const SUFFIX_BYTES: usize = 256 * 1024;
const JOURNAL_BYTES: usize = EDITABLE_LIMIT + FRAME_BYTES + SUFFIX_BYTES;
/// Pell leaves at most two journals. Extra entries are not searched forever.
const FOLDER_ENTRIES: usize = 16;
const LEASE: &str = "lease";
const LOCK: &str = "lock";

/// Room for the two journals a draft normally has. The host divides its quota
/// by this. A power loss can undo a removal and leave a third behind.
pub const DRAFT_BYTES: usize = 1024 * 1024;
const _: () = assert!(2 * JOURNAL_BYTES <= DRAFT_BYTES);

pub struct Store {
    root: PathBuf,
    max_drafts: usize,
}

impl Store {
    /// `root` is absolute and its parent exists. Create it if needed and refuse
    /// a link. Every folder and file must belong to this user and be readable
    /// only by them. A shared folder, or on macOS one with an access list, is
    /// refused.
    ///
    /// Only Linux and macOS check ownership and access. Elsewhere, including
    /// Windows, the store refuses to open outside its tests.
    pub fn open(root: &Path, max_drafts: usize) -> io::Result<Self> {
        if cfg!(not(any(target_os = "linux", target_os = "macos", test))) {
            return Err(ErrorKind::Unsupported.into());
        }
        let parent = root.parent().filter(|_| root.is_absolute());
        let parent = parent.ok_or(ErrorKind::InvalidInput)?;
        match create_folder(root) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
            _ => check_folder(root)?,
        }
        // An existing root may come from an attempt that failed or stopped here.
        sync_folder(parent)?;
        Ok(Self {
            root: root.into(),
            max_drafts,
        })
    }

    /// Start a draft with a durable checkpoint of `text`, including any BOM.
    /// A full store refuses and never makes room by removing another draft.
    /// `WouldBlock` means another process is starting a draft at this moment.
    pub fn create(&self, text: &str) -> io::Result<Journal> {
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|error| io::Error::other(error.to_string()))?;
        let id = DraftId(id);
        let folder = self.folder(id);
        {
            // Other processes count the same folders. Leaving this block
            // unlocks the file. A holder only counts and creates, so a busy
            // lock is refused with `WouldBlock` rather than waited for.
            check_folder(&self.root)?;
            let lock = private()
                .create(true)
                .truncate(false)
                .open(self.root.join(LOCK))?;
            check_file(&lock)?;
            let _lock = Lock::try_hold(lock)?;
            // Reads at most one entry past the quota, plus the lock.
            let mut drafts = 0;
            for entry in fs::read_dir(&self.root)? {
                if drafts >= self.max_drafts {
                    break;
                }
                drafts += usize::from(entry?.file_name() != LOCK);
            }
            if drafts >= self.max_drafts {
                return Err(ErrorKind::QuotaExceeded.into());
            }
            create_folder(&folder)?;
        }
        self.start(id, &folder, text).inspect_err(|_| {
            // Nothing was reported durable. Leave whatever cannot be removed.
            let _ = remove(&journal_path(&folder, 1))
                .and_then(|()| remove(&folder.join(LEASE)))
                .and_then(|()| fs::remove_dir(&folder));
        })
    }

    fn start(&self, id: DraftId, folder: &Path, text: &str) -> io::Result<Journal> {
        check_folder(folder)?;
        let lease = private().create_new(true).open(folder.join(LEASE))?;
        check_file(&lease)?;
        let lease = Lock::try_hold(lease)?;
        sync_folder(&self.root)?;
        let mut journal = Journal {
            id,
            folder: folder.into(),
            _lease: lease,
            sequence: 0,
            durable: 0,
            base: None,
            stale: None,
            active: None,
        };
        journal.checkpoint(text)?;
        Ok(journal)
    }

    /// Hold the draft and verify what it contains without changing any file.
    /// `WouldBlock` means another owner still has it.
    pub fn recover(&self, id: DraftId) -> io::Result<Recovery> {
        let folder = self.folder(id);
        check_folder(&folder)?;
        let lease = private().open(folder.join(LEASE))?;
        check_file(&lease)?;
        let lease = Lock::try_hold(lease)?;

        let mut starts = Vec::new();
        for (index, entry) in fs::read_dir(&folder)?.enumerate() {
            if index == FOLDER_ENTRIES {
                return Err(ErrorKind::InvalidData.into());
            }
            starts.extend(journal_start(&entry?.file_name().to_string_lossy()));
        }
        // A later journal starts after every sequence in the ones before it.
        starts.sort_unstable();
        let mut newer_rejected = None;
        let mut newer_unreadable: Option<io::Error> = None;
        for start in starts.into_iter().rev() {
            match read_journal(&folder, id, start) {
                Ok(Ok(prefix)) => {
                    return Ok(Recovery {
                        prefix: Ok(prefix),
                        newer_rejected,
                        newer_unreadable: newer_unreadable.map(|error| error.kind()),
                        _lease: lease,
                    });
                }
                Ok(Err(reason)) => newer_rejected = newer_rejected.or(Some(reason)),
                Err(error) => {
                    newer_unreadable.get_or_insert(error);
                }
            }
        }
        // A journal that could not be read may still hold the draft, so it is
        // never reported as damaged.
        if let Some(error) = newer_unreadable {
            return Err(error);
        }
        Ok(Recovery {
            prefix: Err(newer_rejected.unwrap_or(Stop::Torn)),
            newer_rejected,
            newer_unreadable: None,
            _lease: lease,
        })
    }

    fn folder(&self, id: DraftId) -> PathBuf {
        self.root
            .join(format!("{:032x}", u128::from_be_bytes(id.0)))
    }
}

/// A lock on a whole file, held without waiting and released when dropped.
///
/// The lock belongs to the open file, which a child process shares while it
/// starts. Closing our descriptor would leave the lock with the child until it
/// finishes starting, so dropping unlocks first.
struct Lock(File);

impl Lock {
    /// `WouldBlock` means someone else holds it.
    fn try_hold(file: File) -> io::Result<Self> {
        file.try_lock()?;
        Ok(Self(file))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file releases it too, once no other process shares it.
        let _ = self.0.unlock();
    }
}

/// Holds the draft until dropped. The files stay as they were.
pub struct Recovery {
    /// An error means no checkpoint could be verified.
    pub prefix: Result<Prefix, Stop>,
    /// A later journal exists but is unusable. An interrupted checkpoint leaves
    /// one without losing anything. Damage could have cost later edits.
    pub newer_rejected: Option<Stop>,
    /// A later journal could not be read, so nothing is known about what it
    /// holds. It may have later edits. Keep the draft while this is set.
    pub newer_unreadable: Option<ErrorKind>,
    _lease: Lock,
}

/// The only writer of one draft. Dropping it keeps the draft for recovery.
pub struct Journal {
    id: DraftId,
    folder: PathBuf,
    _lease: Lock,
    /// Last sequence used, including by failed attempts. Never reused.
    sequence: u64,
    durable: u64,
    /// The journal that holds `durable`.
    base: Option<u64>,
    /// A superseded or failed journal of ours that may still exist.
    stale: Option<u64>,
    active: Option<Active>,
}

/// Edits are replayed into `text` before they are written, so a journal never
/// holds one that recovery would refuse.
struct Active {
    file: File,
    /// The last sequence written to this file.
    sequence: u64,
    text: String,
    bytes: usize,
    records: usize,
    checksum: u32,
    /// Cleared by any edit that is not written, and by a checkpoint that could
    /// not replace this journal unless it held the same text. The live text
    /// has moved on, so a later edit would apply to the wrong text. Only a
    /// successful checkpoint sets it again. The written edits can still be
    /// synced.
    accepting: bool,
}

impl Journal {
    pub fn id(&self) -> DraftId {
        self.id
    }

    /// The last sequence whose syncs succeeded, within the limits described for
    /// this module. Failures never lower it.
    pub fn durable(&self) -> u64 {
        self.durable
    }

    /// Write one edit in the coordinates of the text before it, and return its
    /// sequence. It is protected only once `sync` reports that sequence.
    /// `None` records nothing and asks for a checkpoint, because the journal is
    /// full, has failed or refused an earlier edit. An invalid edit is refused
    /// with `InvalidInput`. Either way only a checkpoint resumes recording.
    pub fn append(&mut self, range: Range<usize>, added: &str) -> io::Result<Option<u64>> {
        let Some(active) = self.active.as_mut().filter(|active| active.accepting) else {
            return Ok(None);
        };
        // Every early return below leaves the journal refusing edits.
        active.accepting = false;
        let offsets = match (u32::try_from(range.start), u32::try_from(range.end)) {
            (Ok(start), Ok(end)) if added.len() <= EDITABLE_LIMIT => {
                [start.to_le_bytes(), end.to_le_bytes()].concat()
            }
            _ => return Err(ErrorKind::InvalidInput.into()),
        };
        // Accepting means no sequence was used elsewhere since this journal's.
        let sequence = active.sequence + 1;
        let previous = Some(active.checksum);
        let frame = encode(self.id, sequence, previous, &offsets, added);
        if active.records == SUFFIX_RECORDS || active.bytes + frame.len() > SUFFIX_BYTES {
            return Ok(None);
        }
        let (_, checksum) =
            replay(&frame, self.id, sequence, previous, &mut active.text).map_err(invalid)?;
        self.sequence = sequence;
        if let Err(error) = write(&active.file, &frame) {
            // The journal may now end in part of a frame.
            self.active = None;
            return Err(error);
        }
        active.sequence = sequence;
        active.bytes += frame.len();
        active.records += 1;
        active.checksum = checksum;
        active.accepting = true;
        Ok(Some(sequence))
    }

    /// Make every appended edit durable and return the last one.
    pub fn sync(&mut self) -> io::Result<u64> {
        // After a failed sync the system may forget what it could not write,
        // so a second sync of the same file proves nothing.
        let active = self.active.take().ok_or(ErrorKind::BrokenPipe)?;
        if self.durable < active.sequence {
            sync_file(&active.file)?;
            self.durable = active.sequence;
        }
        self.active = Some(active);
        Ok(self.durable)
    }

    /// Replace the journal with the complete current text and return its
    /// durable sequence. The previous durable journal remains until then, and
    /// can still sync the edits it holds. After a failure it takes new edits
    /// only if nothing changed on disk and it already holds exactly `text`.
    pub fn checkpoint(&mut self, text: &str) -> io::Result<u64> {
        let result = self.replace(text);
        if result.is_err()
            && let Some(active) = self.active.as_mut()
        {
            // The live text is `text`, so only equal text keeps edits aligned.
            // A sequence used by the attempt breaks the chain all the same.
            active.accepting &= active.sequence == self.sequence && active.text == text;
        }
        result
    }

    fn replace(&mut self, text: &str) -> io::Result<u64> {
        if text.len() > EDITABLE_LIMIT {
            return Err(invalid(Stop::TooLarge));
        }
        let start = self.sequence + 1;
        let frame = encode(self.id, start, None, &[], text);
        let mut current = String::new();
        let (_, checksum) = replay(&frame, self.id, start, None, &mut current).map_err(invalid)?;

        // Until a stale journal is gone a later checkpoint tries again. A draft
        // never holds three journals.
        self.remove_stale()?;
        self.sequence = start;
        let path = journal_path(&self.folder, start);
        let file = private().create_new(true).open(&path)?;
        self.stale = Some(start);
        // An access list inherited from the folder could share the text.
        check_file(&file)?;
        write(&file, &frame)?;
        sync_file(&file)?;
        sync_folder(&self.folder)?;
        match read_journal(&self.folder, self.id, start)? {
            Ok(prefix) if prefix.stopped.is_none() && prefix.text == current => {}
            _ => return Err(ErrorKind::InvalidData.into()),
        }

        self.stale = self.base.replace(start);
        self.durable = start;
        self.active = Some(Active {
            file,
            sequence: start,
            text: current,
            bytes: 0,
            records: 0,
            checksum,
            accepting: true,
        });
        // The new journal is already safe. The next checkpoint tries again.
        let _ = self.remove_stale();
        Ok(start)
    }

    fn remove_stale(&mut self) -> io::Result<()> {
        if let Some(start) = self.stale {
            remove(&journal_path(&self.folder, start))?;
            self.stale = None;
        }
        Ok(())
    }
}

fn invalid(reason: Stop) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, format!("{reason:?}"))
}

fn journal_path(folder: &Path, start: u64) -> PathBuf {
    folder.join(format!("{start:016x}.draft"))
}

fn journal_start(name: &str) -> Option<u64> {
    let start = u64::from_str_radix(name.strip_suffix(".draft")?, 16).ok()?;
    (name == format!("{start:016x}.draft")).then_some(start)
}

/// The outer error is a failed read, which says nothing about the content.
fn read_journal(folder: &Path, id: DraftId, start: u64) -> io::Result<Result<Prefix, Stop>> {
    let path = journal_path(folder, start);
    if !fs::symlink_metadata(&path)?.is_file() {
        return Ok(Err(Stop::Unsupported));
    }
    let file = options().open(&path)?;
    check_file(&file)?;
    let mut bytes = Vec::new();
    file.take(JOURNAL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let oversized = bytes.len() > JOURNAL_BYTES;
    bytes.truncate(JOURNAL_BYTES);
    Ok(
        recover(&bytes, id, start, SUFFIX_RECORDS + 1).map(|mut prefix| {
            if oversized {
                prefix.stopped = Some(Stop::TooLarge);
            }
            prefix
        }),
    )
}

/// Open without following a link at the last component or waiting on a pipe.
fn options() -> OpenOptions {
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

/// On Windows a new file takes its access list from the user's own folder.
fn private() -> OpenOptions {
    let mut options = options();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

fn create_folder(path: &Path) -> io::Result<()> {
    reach()?;
    #[allow(unused_mut)]
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Refuse a link, a shared folder or one that belongs to someone else.
fn check_folder(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(ErrorKind::Unsupported.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let folder = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_NOCTTY)
            .open(path)?;
        if folder.metadata()?.mode() & 0o077 != 0 {
            return Err(ErrorKind::PermissionDenied.into());
        }
        check_owner(&folder)?;
    }
    Ok(())
}

/// Apply the checks a saved file passes, then require this user as owner. The
/// private folder decides who else can reach the file.
fn check_file(file: &File) -> io::Result<()> {
    save::check_file(file)?;
    check_owner(file)
}

fn check_owner(file: &File) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pell_file_metadata::check_private(file)?;
    // Other systems open a store only in tests.
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = file;
    Ok(())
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

fn write(mut file: &File, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if let Err(error) = reach() {
        file.write_all(&bytes[..bytes.len() / 2])?;
        return Err(error);
    }
    file.write_all(bytes)
}

fn sync_file(file: &File) -> io::Result<()> {
    reach()?;
    file.sync_all()
}

/// Make new and removed names durable on Unix. On Windows this does nothing.
fn sync_folder(path: &Path) -> io::Result<()> {
    reach()?;
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn remove(path: &Path) -> io::Result<()> {
    reach()?;
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Tests stop the store here, before each change to the disk.
#[cfg(not(test))]
fn reach() -> io::Result<()> {
    Ok(())
}
#[cfg(test)]
use tests::reach;
