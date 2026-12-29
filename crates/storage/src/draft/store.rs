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
//! Dropping a writer keeps its draft. Only `Journal::retire` and
//! explicit discard through Recovery remove one, and only when the folder
//! holds nothing but a lease and the files that writer made or recovery
//! verified. Pell never writes to a lease, so one with content is unknown
//! and stays with its draft. Every removal,
//! including of a superseded journal, first checks on Unix that the name still
//! leads to a file held open. A different file there stays, and the removal
//! refuses to go on rather than guess.
//!
//! No host uses this store yet. A durable sequence means these calls succeeded:
//!
//! - Every system: the journal's bytes were synced. A checkpoint was also read
//!   back and compared.
//! - Unix: so were the folder entries for the journal, the draft and the root.
//!   Folders above the root's parent are the host's concern. After the sync,
//!   the lease and the journal still had the names recovery opens. A writer
//!   that finds another file or none there claims nothing new, leaves that
//!   name alone and takes no edits until a checkpoint succeeds. A checkpoint
//!   first requires the lease to be its own, and refusing stops edits too.
//! - Windows: folder entries are not synced and names are not checked. A power
//!   loss could drop a new journal, draft or root even though its bytes were.
//!
//! The names are checked once, after the sync. Another process of this user
//! can still move or replace a file after that check, and nothing here
//! notices until the next sync or checkpoint. The private folder keeps out
//! everyone else.
//!
//! Tests cover failed calls and interrupted steps, not a real power loss. A
//! disk or file system that ignores a sync can still lose a durable edit.

use super::{
    DraftId, FRAME_BYTES, LABEL_BYTES, LABEL_FIELD, Prefix, SUFFIX_BYTES, Stop, encode, recover,
    replay,
};
use crate::save;
use pell_document::EDITABLE_LIMIT;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read as _, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(test)]
mod tests;

/// Bounds replay after a crash as well as the size of each file.
const SUFFIX_RECORDS: usize = 4096;
const JOURNAL_BYTES: usize = EDITABLE_LIMIT + LABEL_FIELD + FRAME_BYTES + SUFFIX_BYTES;
/// Pell leaves at most two journals. Extra entries are not searched forever.
const FOLDER_ENTRIES: usize = 16;
/// `discard` holds every journal open with its bytes, so it refuses a draft
/// with more than Pell leaves. Recovery still searches up to the entry bound.
const DISCARD_JOURNALS: usize = 2;
const LEASE: &str = "lease";
const LOCK: &str = "lock";

/// Room for the two journals a draft normally has. The host divides its quota
/// by this. A power loss can undo a removal and leave a third behind.
pub const DRAFT_BYTES: usize = 1024 * 1024;
const _: () = assert!(2 * JOURNAL_BYTES <= DRAFT_BYTES);

pub struct Store {
    root: PathBuf,
    max_drafts: usize,
    parent_synced: bool,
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
        let parent = Self::parent(root)?;
        match create_folder(root) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
            _ => check_folder(root)?,
        }
        // An existing root may come from an attempt that failed or stopped here.
        sync_folder(parent)?;
        Ok(Self {
            root: root.into(),
            max_drafts,
            parent_synced: true,
        })
    }

    /// Open for discovery without creating, syncing or cleaning anything.
    /// A missing root means there are no drafts.
    pub fn open_existing(root: &Path, max_drafts: usize) -> io::Result<Option<Self>> {
        Self::parent(root)?;
        match check_folder(root) {
            Ok(()) => Ok(Some(Self {
                root: root.into(),
                max_drafts,
                parent_synced: false,
            })),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn parent(root: &Path) -> io::Result<&Path> {
        if cfg!(not(any(target_os = "linux", target_os = "macos", test))) {
            return Err(ErrorKind::Unsupported.into());
        }
        root.parent()
            .filter(|_| root.is_absolute())
            .ok_or_else(|| ErrorKind::InvalidInput.into())
    }

    /// Start a draft with a durable checkpoint of `text`, including any BOM.
    /// A full store refuses and never makes room by removing another draft.
    /// `ResourceBusy` means another process is starting a draft or taking the
    /// lease of one at this moment.
    pub fn create(&self, text: &str) -> io::Result<Journal> {
        self.create_with_label(text, "")
    }

    /// The label is a display hint and never identifies a file.
    pub fn create_with_label(&self, text: &str, label: &str) -> io::Result<Journal> {
        // Discovery may have found a root whose creator never synced its name.
        if !self.parent_synced {
            sync_folder(Self::parent(&self.root)?)?;
        }
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|error| io::Error::other(error.to_string()))?;
        let id = DraftId(id);
        let folder = self.folder(id);
        let lease = {
            // Other processes count the same folders, and `recover` shares the
            // lock while it takes a lease. Leaving this block unlocks the file.
            // A holder only counts, creates a folder and holds its new lease,
            // so a busy lock is refused with `ResourceBusy` rather than waited
            // for. Syncs and the checkpoint come after it is released.
            check_folder(&self.root)?;
            let lock = private()
                .create(true)
                .truncate(false)
                .open(self.root.join(LOCK))?;
            check_file(&lock)?;
            let _lock = Lock::try_hold(lock).map_err(root_lock_error)?;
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
            // The lease is held before the lock is released, so `recover`
            // never finds it free while the draft starts.
            let lease = check_folder(&folder)
                .and_then(|()| private().create_new(true).open(folder.join(LEASE)))
                .inspect_err(|_| {
                    let _ = fs::remove_dir(&folder);
                })?;
            #[cfg(test)]
            tests::probe();
            // Only an owner that bypassed the lock could hold the lease first.
            // That owner keeps the draft, so leave it.
            Lock::try_hold(lease)?
        };
        // Nothing is reported durable until this returns. A failure removes
        // what it can, holding the lease so nobody recovers a draft as it goes.
        let mut journal = Journal {
            id,
            folder,
            _lease: lease,
            sequence: 0,
            durable: 0,
            base: None,
            stale: None,
            active: None,
        };
        let started = check_file(&journal._lease.0)
            .and_then(|()| sync_folder(&self.root))
            .and_then(|()| journal.checkpoint_with_label(text, label));
        match started {
            Ok(_) => Ok(journal),
            Err(error) => {
                // Leave whatever cannot be removed or verified.
                let _ = journal.remove_draft();
                Err(error)
            }
        }
    }

    /// Name the drafts in the store without opening or changing any of them.
    /// Every name is one `recover` may find, and only `recover` says what it
    /// holds. It reads at most one entry past the quota, besides the lock, as
    /// `create` counts. Entries that are not folders named by an identity, such
    /// as links, count without being listed.
    pub fn list(&self) -> io::Result<Listing> {
        check_folder(&self.root)?;
        let mut listing = Listing {
            ids: Vec::new(),
            truncated: false,
        };
        let mut entries = 0;
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == LOCK {
                continue;
            }
            if entries == self.max_drafts {
                listing.truncated = true;
                break;
            }
            entries += 1;
            let Some(id) = name.to_str().and_then(draft_id) else {
                continue;
            };
            // The type describes the entry itself, so a link is never followed.
            // An entry that vanished since the read was a draft being retired.
            // Any other failure lists the name, and `recover` reports it.
            match entry.file_type() {
                Ok(kind) if !kind.is_dir() => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                _ => listing.ids.push(id),
            }
        }
        Ok(listing)
    }

    /// Hold the draft and verify what it contains without creating, changing
    /// or removing any file. `WouldBlock` means another owner still has it,
    /// and `ResourceBusy` means the root lock is contended.
    ///
    /// `NotFound` means there is no folder or no lease. A finished retirement
    /// removes the folder, so it is no longer listed. A listed folder that
    /// keeps returning `NotFound` has lost its lease, after an interrupted
    /// start or retirement, damage, or a restore that skipped the lease. It
    /// may still hold journals with text that cannot be verified without a
    /// lease. Keep it visible as unavailable and never treat it as empty.
    ///
    /// Any other error leaves unknown what text the draft holds.
    pub fn recover(&self, id: DraftId) -> io::Result<Recovery> {
        let folder = self.folder(id);
        let lease = self.hold_lease(&folder)?;
        // The lease may have been opened just before its draft was retired.
        check_named(&lease.0, &folder.join(LEASE))?;
        // Content in the lease is not Pell's, so it rules out discard without
        // changing what recovery returns.
        let mut verified = check_empty(&lease.0)
            .map(|()| Verified::default())
            .map_err(|_| DiscardRefusal::Lease);
        let mut starts = Vec::new();
        for (index, entry) in fs::read_dir(&folder)?.enumerate() {
            if index == FOLDER_ENTRIES {
                return Err(ErrorKind::InvalidData.into());
            }
            let name = entry?.file_name();
            if let Some(start) = name.to_str().and_then(journal_start) {
                starts.push(start);
            } else if name != LEASE {
                verified = Err(DiscardRefusal::UnexpectedEntry);
            }
        }
        if starts.len() > DISCARD_JOURNALS {
            verified = Err(DiscardRefusal::TooManyJournals);
        }
        starts.sort_unstable();
        let modified = starts.last().and_then(|&start| {
            let metadata = fs::symlink_metadata(journal_path(&folder, start)).ok()?;
            if metadata.is_file() {
                metadata.modified().ok()
            } else {
                None
            }
        });
        let mut shown = None;
        let mut newer_rejected = None;
        let mut newer_unreadable = None;
        for start in starts.into_iter().rev() {
            // Once removal is ruled out, only search until we can restore.
            if shown.is_some() && verified.is_err() {
                break;
            }
            match read_journal(&folder, id, start) {
                Ok(Read {
                    content: Ok(prefix),
                    seen,
                }) => {
                    verified = verified.and_then(|held| held.include(seen, &prefix));
                    shown.get_or_insert(prefix);
                }
                Ok(Read {
                    content: Err(reason),
                    ..
                }) => {
                    verified = Err(DiscardRefusal::Checkpoint(reason));
                    if shown.is_none() {
                        newer_rejected.get_or_insert(reason);
                    }
                }
                Err(error) => {
                    verified = Err(DiscardRefusal::Unreadable(error.kind()));
                    if shown.is_none() {
                        newer_unreadable.get_or_insert(error);
                    }
                }
            }
        }
        // An unreadable journal might still hold the draft.
        if shown.is_none()
            && let Some(error) = newer_unreadable
        {
            return Err(error);
        }
        Ok(Recovery {
            prefix: shown.ok_or(newer_rejected.unwrap_or(Stop::Torn)),
            newer_rejected,
            newer_unreadable: newer_unreadable.map(|error| error.kind()),
            modified,
            folder,
            verified,
            _lease: lease,
        })
    }

    /// Take the lease of a draft another process may be starting. `create`
    /// holds the root lock from making the folder until it holds the lease,
    /// so sharing that lock here keeps out of that gap.
    fn hold_lease(&self, folder: &Path) -> io::Result<Lock> {
        let (lease, _starting) = Self::open_lease(&self.root, folder)?;
        Lock::try_hold(lease)
    }

    // Keep the shared root lock until the caller has acquired or compared
    // the lease. A live writer must never lock its own lease a second time.
    fn open_lease(root: &Path, folder: &Path) -> io::Result<(File, Option<Lock>)> {
        check_folder(root)?;
        // `create` makes the lock before any folder and nothing removes it, so
        // without it no draft is starting. Recovery never creates it.
        let starting = match options().open(root.join(LOCK)) {
            Ok(lock) => {
                check_file(&lock)?;
                Some(Lock::try_share(lock).map_err(root_lock_error)?)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        check_folder(folder)?;
        let lease = private().open(folder.join(LEASE))?;
        check_private_writer(&lease)?;
        Ok((lease, starting))
    }

    /// Remove only a verified empty shell, without replaying any journals.
    pub fn remove_empty(&self, id: DraftId) -> io::Result<()> {
        let folder = self.folder(id);
        let lease = self.hold_lease(&folder)?;
        remove_lease_and_folder(&folder, &lease.0)
    }

    /// Reopen the lease by name without locking the writer out of itself.
    /// Check privacy before putting a fresh checkpoint in an existing folder.
    pub fn check_writer(&self, journal: &Journal) -> io::Result<()> {
        let folder = self.folder(journal.id);
        if folder != journal.folder {
            return Err(ErrorKind::InvalidInput.into());
        }
        Self::check_writer_lease(&folder, &journal._lease)
    }

    fn check_writer_lease(folder: &Path, held: &Lock) -> io::Result<()> {
        let root = folder.parent().ok_or(ErrorKind::InvalidInput)?;
        let (lease, _starting) = Self::open_lease(root, folder)?;
        check_identity(&held.0, &lease.metadata()?)?;
        check_named(&held.0, &folder.join(LEASE))?;
        check_empty(&held.0)
    }

    /// Reopen a writer's durable checkpoint as recovery would. The writer
    /// keeps its exclusive lease across this read and the close decision.
    pub fn verify(&self, journal: &Journal) -> io::Result<()> {
        self.check_writer(journal)?;
        let folder = &journal.folder;
        let base = journal.base.as_ref().ok_or(ErrorKind::InvalidData)?;
        let active = journal.active.as_ref().ok_or(ErrorKind::InvalidData)?;
        let held: Vec<_> = [&journal.base, &journal.stale]
            .into_iter()
            .flatten()
            .collect();
        check_only(folder, &journal._lease.0, &held)?;
        check_base(folder, &journal._lease, base)?;
        let listing = self.list()?;
        if listing.truncated
            || !listing.ids.contains(&journal.id)
            || journal
                .stale
                .as_ref()
                .is_some_and(|stale| stale.start > base.start)
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let read = read_journal(folder, journal.id, base.start)?;
        let seen = read.seen.ok_or(ErrorKind::InvalidData)?;
        check_identity(&base.file, &seen.journal.file.metadata()?)?;
        let prefix = read.content.map_err(invalid)?;
        if prefix.stopped.is_some()
            || prefix.sequence != journal.durable
            || active.sequence != journal.durable
            || prefix.text != active.text
            || prefix.label != active.label
        {
            return Err(ErrorKind::InvalidData.into());
        }
        check_held(folder, &journal._lease, base)
    }

    fn folder(&self, id: DraftId) -> PathBuf {
        self.root.join(folder_name(id))
    }
}

/// What `Store::list` found.
#[derive(Debug)]
pub struct Listing {
    /// In no particular order.
    pub ids: Vec<DraftId>,
    /// The store holds more entries than its quota, for example because the
    /// host lowered it, so some drafts may be missing from `ids`.
    pub truncated: bool,
}

fn folder_name(id: DraftId) -> String {
    format!("{:032x}", u128::from_be_bytes(id.0))
}

/// Only the exact name `folder_name` gives.
fn draft_id(name: &str) -> Option<DraftId> {
    let id = DraftId(u128::from_str_radix(name, 16).ok()?.to_be_bytes());
    (folder_name(id) == name).then_some(id)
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

    /// Others may share it too. `WouldBlock` means someone holds it alone.
    fn try_share(file: File) -> io::Result<Self> {
        file.try_lock_shared()?;
        Ok(Self(file))
    }
}

fn root_lock_error(error: io::Error) -> io::Error {
    if error.kind() == ErrorKind::WouldBlock {
        ErrorKind::ResourceBusy.into()
    } else {
        error
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file releases it too, once no other process shares it.
        let _ = self.0.unlock();
    }
}

/// Holds the draft until dropped or discarded. The files stay as they were
/// unless explicitly discarded. While discard is allowed it also holds each
/// journal open with its bytes, at most two and `DRAFT_BYTES` in all.
pub struct Recovery {
    /// An error means no checkpoint could be verified. With `newer_rejected`
    /// unset it means the folder holds no journal at all, as an interrupted
    /// start or retirement can leave.
    pub prefix: Result<Prefix, Stop>,
    /// A later journal exists but is unusable. An interrupted checkpoint leaves
    /// one without losing anything. Damage could have cost later edits.
    pub newer_rejected: Option<Stop>,
    /// A later journal could not be read, so nothing is known about what it
    /// holds. It may have later edits. Keep the draft while this is set.
    pub newer_unreadable: Option<ErrorKind>,
    /// Modification time of the highest numbered journal, for display only.
    pub modified: Option<SystemTime>,
    folder: PathBuf,
    verified: Result<Verified, DiscardRefusal>,
    _lease: Lock,
}

/// Why this recovery cannot authorize removal, even if it can restore text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiscardRefusal {
    Lease,
    UnexpectedEntry,
    TooManyJournals,
    Unreadable(ErrorKind),
    Checkpoint(Stop),
    Suffix(Stop),
    Overlap,
}

/// Journals in removal order. The journal supplying the shown text goes
/// last. A rejected checkpoint always rules out removal of the entire draft.
#[derive(Default)]
struct Verified {
    journals: Vec<Seen>,
    interrupted: Option<Stop>,
}

impl Verified {
    fn include(mut self, seen: Option<Seen>, prefix: &Prefix) -> Result<Self, DiscardRefusal> {
        if let Some(stop) = prefix.stopped {
            if !matches!(stop, Stop::Torn | Stop::Checksum) {
                return Err(DiscardRefusal::Suffix(stop));
            }
            self.interrupted.get_or_insert(stop);
        }
        if let Some(next) = self.journals.first()
            && prefix.sequence >= next.journal.start
        {
            return Err(DiscardRefusal::Overlap);
        }
        let seen = seen.ok_or(DiscardRefusal::Suffix(Stop::TooLarge))?;
        self.journals.insert(0, seen);
        Ok(self)
    }
}

impl Recovery {
    /// Folder to identify for manual review when removal is unavailable.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// None permits strict discard. A stop requires explicit incomplete
    /// discard, even if only an older journal was interrupted.
    pub fn discard_status(&self) -> Result<Option<Stop>, DiscardRefusal> {
        self.verified
            .as_ref()
            .map(|held| held.interrupted)
            .map_err(|reason| *reason)
    }

    /// Remove the draft for good because the person chose to discard it after
    /// seeing what recovery found. Choosing when is the host's decision.
    /// Nothing here discards a draft on its own, and nothing ever takes a
    /// lease for one that cannot be recovered.
    ///
    /// Recovery binds discard to what it read: every journal in the folder,
    /// held open with all of its bytes. It allows discard only when each of
    /// them verified completely as this draft's, with no torn, damaged,
    /// unknown or over-budget tail, and an older one ended before the newest
    /// started. It also allows discard when the folder had no journal at all.
    /// Either way the lease must be empty, as Pell leaves it. A draft with
    /// more journals than the two Pell leaves cannot be discarded. None of
    /// this changes what recovery returns.
    ///
    /// Before any removal, and again just before each one, every journal must
    /// still be the same file at its name with exactly the bytes recovery
    /// read. The folder must hold nothing else besides the lease, which must
    /// still be empty. Otherwise it refuses, every file stays and the draft
    /// can be recovered again:
    ///
    /// - `InvalidData`: discard was not allowed when recovering, a journal
    ///   changed since, or the lease has content.
    /// - `DirectoryNotEmpty`: an entry that recovery did not read, such as
    ///   another file or a journal added since.
    /// - `AlreadyExists` or `NotFound`: a file was replaced, moved or removed.
    /// - `Unsupported`: a journal gained another name, or this system cannot
    ///   tell a file from a replacement at its name, so nothing is removed.
    /// - Any other error, such as a journal that cannot be read again.
    ///
    /// Older journals go first and their removal is synced, so a power loss
    /// never leaves an older journal without the newest one. The lease is held
    /// until the folder is gone, and is checked again with the folder before
    /// it is removed. An error after removal began leaves what an interrupted
    /// retirement leaves: the newest journal, a folder without journals that
    /// can be discarded again, or a folder without its lease, which nothing
    /// here removes. A journal or lease changed during removal, or an entry
    /// added then, refuses at the next check and stays.
    ///
    /// Another process of this user can still change a file between the last
    /// check and its removal. The private folder keeps out everyone else.
    pub fn discard(self) -> io::Result<()> {
        self.remove(false)
    }

    /// Consume the same held review after confirmation that later edits
    /// may be lost. Only Torn or Checksum after a verified checkpoint qualify.
    pub fn discard_incomplete(self) -> io::Result<()> {
        self.remove(true)
    }

    fn remove(self, incomplete: bool) -> io::Result<()> {
        if cfg!(not(unix)) {
            return Err(ErrorKind::Unsupported.into());
        }
        let held = self.verified.map_err(|reason| match reason {
            DiscardRefusal::UnexpectedEntry => ErrorKind::DirectoryNotEmpty,
            _ => ErrorKind::InvalidData,
        })?;
        if held.interrupted.is_some() != incomplete {
            return Err(ErrorKind::InvalidData.into());
        }
        let journals = held.journals;
        let lease = &self._lease.0;
        for seen in &journals {
            check_unchanged(&self.folder, seen)?;
        }
        let mut remaining = journals.into_iter();
        while let Some(seen) = remaining.next() {
            check_unchanged(&self.folder, &seen)?;
            // Another owner may have acquired a replacement lease while
            // the previous unlink was syncing. Only remaining names belong.
            let held: Vec<_> = std::iter::once(&seen.journal)
                .chain(remaining.as_slice().iter().map(|next| &next.journal))
                .collect();
            check_only(&self.folder, lease, &held)?;
            remove_journal(&self.folder, seen.journal)?;
        }
        remove_lease_and_folder(&self.folder, lease)
    }
}

/// The only writer of one draft. Dropping it keeps the draft for recovery, and
/// only `retire` removes it.
pub struct Journal {
    id: DraftId,
    folder: PathBuf,
    _lease: Lock,
    /// Last sequence used, including by failed attempts. Never reused.
    sequence: u64,
    durable: u64,
    /// The journal that holds `durable`.
    base: Option<Owned>,
    /// A superseded or failed journal of ours that may still exist.
    stale: Option<Owned>,
    /// Describes `base` while it takes edits.
    active: Option<Active>,
}

/// A journal this writer created. Its file stays open, even after a failed
/// write, so a removal can tell it from a replacement at the same name.
struct Owned {
    start: u64,
    file: File,
}

/// Edits are replayed into `text` before they are written, so a journal never
/// holds one that recovery would refuse.
struct Active {
    /// The last sequence written to the base journal.
    sequence: u64,
    text: String,
    label: String,
    bytes: usize,
    records: usize,
    checksum: u32,
    /// Cleared by any edit that is not written, by a checkpoint that found the
    /// lease gone, and by one that could not replace this journal unless it
    /// held the same text. The live text has moved on or the draft is no
    /// longer ours, so a later edit would go wrong. Only a successful
    /// checkpoint sets it again. The written edits can still be synced.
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
        let (Some(active), Some(base)) = (
            self.active.as_mut().filter(|active| active.accepting),
            self.base.as_ref(),
        ) else {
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
        // A second name could expose every subsequent edit. Reject before
        // changing either the replay state or the held file.
        Store::check_writer_lease(&self.folder, &self._lease)?;
        check_base(&self.folder, &self._lease, base)?;
        let (_, checksum, _) =
            replay(&frame, self.id, sequence, previous, &mut active.text).map_err(invalid)?;
        self.sequence = sequence;
        if let Err(error) = write(&base.file, &frame) {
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

    /// Make every appended edit durable and return the last one. Edits synced
    /// to a journal that recovery can no longer find are not durable, so that
    /// is refused with `AlreadyExists` or `NotFound`. Any error stops the
    /// journal until a checkpoint succeeds.
    pub fn sync(&mut self) -> io::Result<u64> {
        // After a failed sync the system may forget what it could not write,
        // so a second sync of the same file proves nothing.
        let active = self.active.take().ok_or(ErrorKind::BrokenPipe)?;
        let base = self.base.as_ref().ok_or(ErrorKind::BrokenPipe)?;
        if self.durable < active.sequence {
            sync_file(&base.file)?;
            check_base(&self.folder, &self._lease, base)?;
            self.durable = active.sequence;
        }
        self.active = Some(active);
        Ok(self.durable)
    }

    /// Replace the journal with the complete current text and return its
    /// durable sequence. The previous durable journal remains until then, and
    /// can still sync the edits it holds. After a failure it takes new edits
    /// only if nothing changed on disk and it already holds exactly `text`.
    ///
    /// A lease that is no longer at its name is refused before anything is
    /// written, and then no edits are taken until a checkpoint succeeds. A
    /// missing base journal is not refused, so a checkpoint can replace it.
    pub fn checkpoint(&mut self, text: &str) -> io::Result<u64> {
        self.checkpoint_with_label(text, "")
    }

    /// Replace the display label along with the text.
    pub fn checkpoint_with_label(&mut self, text: &str, label: &str) -> io::Result<u64> {
        let result = self.replace(text, label);
        if result.is_err()
            && let Some(active) = self.active.as_mut()
        {
            // The live text is `text`, so only equal text keeps edits aligned.
            // A sequence used by the attempt breaks the chain all the same.
            active.accepting &= active.sequence == self.sequence && active.text == text;
        }
        result
    }

    fn replace(&mut self, text: &str, label: &str) -> io::Result<u64> {
        if text.len() > EDITABLE_LIMIT || label.len() > LABEL_BYTES {
            return Err(invalid(Stop::TooLarge));
        }
        let start = self.sequence + 1;
        let frame = encode(self.id, start, None, label.as_bytes(), text);
        let mut current = String::new();
        let (_, checksum, _) =
            replay(&frame, self.id, start, None, &mut current).map_err(invalid)?;

        // A draft whose lease is gone or replaced is no longer ours to write,
        // so it takes no edits either, even when it already holds `text`.
        if let Err(error) = check_named(&self._lease.0, &self.folder.join(LEASE)) {
            if let Some(active) = self.active.as_mut() {
                active.accepting = false;
            }
            return Err(error);
        }
        // Until a stale journal is gone a later checkpoint tries again. A draft
        // never holds three journals.
        self.remove_stale()?;
        self.sequence = start;
        let path = journal_path(&self.folder, start);
        let file = private().create_new(true).open(&path)?;
        let new = self.stale.insert(Owned { start, file });
        // An access list inherited from the folder could share the text.
        check_file(&new.file)?;
        write(&new.file, &frame)?;
        sync_file(&new.file)?;
        sync_folder(&self.folder)?;
        match read_journal(&self.folder, self.id, start)?.content {
            Ok(prefix)
                if prefix.stopped.is_none() && prefix.text == current && prefix.label == label => {}
            _ => return Err(ErrorKind::InvalidData.into()),
        }
        // The read went by name, so it proves nothing about our file unless
        // that name, and the lease's, still lead to the files we hold.
        check_held(&self.folder, &self._lease, new)?;

        let written = self.stale.take();
        self.stale = std::mem::replace(&mut self.base, written);
        self.durable = start;
        self.active = Some(Active {
            sequence: start,
            text: current,
            label: label.to_owned(),
            bytes: 0,
            records: 0,
            checksum,
            accepting: true,
        });
        // The new journal is already safe. The next checkpoint tries again.
        let _ = self.remove_stale();
        Ok(start)
    }

    /// Remove the draft for good, once the host no longer needs it: its text
    /// was saved and closed, or the person discarded it. Choosing when is the
    /// host's decision. Nothing here retires a draft on its own.
    ///
    /// Before changing anything this checks that the folder holds only the
    /// lease, still empty, and the journals this writer made, as the same
    /// files, even after a failed write. Otherwise it refuses and every file
    /// stays. The same check covers the remaining names before each later
    /// unlink, including the lease. Nothing is removed recursively.
    ///
    /// An error after removal began leaves one of these, all held by the lease
    /// until it returns:
    ///
    /// - The newest journal, which recovers to the last durable sequence.
    /// - A folder without journals, whose recovery verifies no text and which
    ///   `Recovery::discard` can remove, or one without a lease, which cannot
    ///   be recovered. Both count against the quota. Nothing here removes a
    ///   folder without a lease.
    ///
    /// The draft is never left with only an older journal. Drafts are never
    /// retired again automatically after an error.
    pub fn retire(mut self) -> io::Result<()> {
        self.remove_draft()
    }

    fn remove_draft(&mut self) -> io::Result<()> {
        let held: Vec<_> = [&self.stale, &self.base].into_iter().flatten().collect();
        check_only(&self.folder, &self._lease.0, &held)?;
        // From here the journal takes no edits and claims nothing new.
        self.active = None;
        // A stale journal can be older than the base, so it goes first.
        if let Some(stale) = self.stale.take() {
            remove_journal(&self.folder, stale)?;
            // The sync can outlast our ownership of the draft. A new owner
            // or a new entry at the stale name must stop retirement here.
            if let Some(base) = &self.base {
                check_only(&self.folder, &self._lease.0, &[base])?;
            }
        }
        if let Some(base) = self.base.take() {
            remove_journal(&self.folder, base)?;
        }
        remove_lease_and_folder(&self.folder, &self._lease.0)
    }

    fn remove_stale(&mut self) -> io::Result<()> {
        // Another file at the old name is never ours to remove, so it refuses
        // every later checkpoint and keeps the draft as it is.
        if let Some(stale) = &self.stale {
            remove_held(&stale.file, &journal_path(&self.folder, stale.start))?;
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

/// What a journal held when it was read.
struct Read {
    content: Result<Prefix, Stop>,
    /// Unset when the journal is not a file or is larger than was read.
    seen: Option<Seen>,
}

/// A journal held open with every byte it had when read. A checksum would
/// not show that the bytes are the same.
struct Seen {
    journal: Owned,
    bytes: Vec<u8>,
}

/// The outer error is a failed read, which says nothing about the content.
fn read_journal(folder: &Path, id: DraftId, start: u64) -> io::Result<Read> {
    let path = journal_path(folder, start);
    if !fs::symlink_metadata(&path)?.is_file() {
        return Ok(Read {
            content: Err(Stop::Unsupported),
            seen: None,
        });
    }
    let file = options().open(&path)?;
    check_file(&file)?;
    let mut bytes = read_bounded(&file)?;
    let oversized = bytes.len() > JOURNAL_BYTES;
    bytes.truncate(JOURNAL_BYTES);
    let content = recover(&bytes, id, start, SUFFIX_RECORDS + 1).map(|mut prefix| {
        if oversized {
            prefix.stopped = Some(Stop::TooLarge);
        }
        prefix
    });
    let seen = (!oversized).then(|| Seen {
        bytes,
        journal: Owned { start, file },
    });
    Ok(Read { content, seen })
}

/// Read from the start, at most one byte past the size of a journal.
fn read_bounded(mut file: &File) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(JOURNAL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Refuse unless the journal's name still leads to the file that was read,
/// that file passes the checks it passed then, and it has exactly the same
/// bytes.
fn check_unchanged(folder: &Path, seen: &Seen) -> io::Result<()> {
    let journal = &seen.journal;
    check_named(&journal.file, &journal_path(folder, journal.start))?;
    check_file(&journal.file)?;
    if read_bounded(&journal.file)? != seen.bytes {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

/// Refuse unless the folder holds only `lease`, still empty, and `journals`,
/// each still at its name. A journal in `journals` may already be gone. Reads
/// a bounded number of entries.
fn check_only(folder: &Path, lease: &File, journals: &[&Owned]) -> io::Result<()> {
    check_folder(folder)?;
    check_named(lease, &folder.join(LEASE))?;
    check_empty(lease)?;
    for (index, entry) in fs::read_dir(folder)?.enumerate() {
        if index == FOLDER_ENTRIES {
            return Err(ErrorKind::DirectoryNotEmpty.into());
        }
        let entry = entry?;
        let name = entry.file_name();
        let start = name.to_str().and_then(journal_start);
        let held = if name == LEASE {
            Some(lease)
        } else {
            journals
                .iter()
                .find(|owned| Some(owned.start) == start)
                .map(|owned| &owned.file)
        };
        let Some(held) = held else {
            return Err(ErrorKind::DirectoryNotEmpty.into());
        };
        if !entry.file_type()?.is_file() {
            return Err(ErrorKind::DirectoryNotEmpty.into());
        }
        check_named(held, &entry.path())?;
    }
    Ok(())
}

/// Sync each unlink before checking ownership for the next one, so a power
/// loss cannot bring back an earlier journal without the ones after it.
fn remove_journal(folder: &Path, owned: Owned) -> io::Result<()> {
    remove_held(&owned.file, &journal_path(folder, owned.start))?;
    sync_folder(folder)
}

/// Pell never writes to a lease, so content there is unknown.
fn check_empty(lease: &File) -> io::Result<()> {
    if lease.metadata()?.len() != 0 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

/// Remove the lease last, so no journal outlives the name that lets a host
/// find it, then the folder, which must be empty. The folder is checked
/// first, so an entry added during removal, or content in the lease, keeps
/// both.
fn remove_lease_and_folder(folder: &Path, lease: &File) -> io::Result<()> {
    check_only(folder, lease, &[])?;
    remove_held(lease, &folder.join(LEASE))?;
    reach()?;
    fs::remove_dir(folder)?;
    let root = folder.parent().ok_or(ErrorKind::InvalidInput)?;
    sync_folder(root)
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

/// Refuse when `path` no longer names `file`. `NotFound` means nothing has the
/// name, for example because the draft was retired. `AlreadyExists` means
/// another file has it. Other systems open a store only in tests and are not
/// checked.
fn check_named(file: &File, path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    check_identity(file, &fs::symlink_metadata(path)?)?;
    #[cfg(not(unix))]
    let _ = (file, path);
    Ok(())
}

fn check_identity(file: &File, named: &Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let held = file.metadata()?;
        if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
            return Err(ErrorKind::AlreadyExists.into());
        }
    }
    #[cfg(not(unix))]
    let _ = (file, named);
    Ok(())
}

/// A live base must still be private, singly linked, and at its own name.
fn check_base(folder: &Path, lease: &Lock, base: &Owned) -> io::Result<()> {
    check_held(folder, lease, base)?;
    check_private_writer(&base.file)
}

fn check_private_writer(file: &File) -> io::Result<()> {
    check_file(file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.mode() & 0o777 != 0o600 {
            return Err(ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

/// Refuse unless the lease and `journal` still have the names recovery opens.
fn check_held(folder: &Path, lease: &Lock, journal: &Owned) -> io::Result<()> {
    check_named(&lease.0, &folder.join(LEASE))?;
    check_named(&journal.file, &journal_path(folder, journal.start))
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

/// Remove `path` only while it names `file`, which this writer holds open. A
/// name that is already gone counts as removed, since nothing else had it.
///
/// Another process of the same user can still replace the file between the
/// check and the removal. The private folder keeps out everyone else.
fn remove_held(file: &File, path: &Path) -> io::Result<()> {
    match check_named(file, path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        checked => checked.and_then(|()| remove(path)),
    }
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
