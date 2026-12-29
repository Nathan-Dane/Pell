//! Opt-in draft capture for bounded sessions, and the worker that writes it.
//!
//! Recording starts with `Keeper::protect` or `Session::protect`. After
//! that, `Session::apply` hands every effective edit here once it succeeds, so
//! typing, Undo, Redo and authorized MCP edits share one route. Identical
//! edits and refusals record nothing, and the first effective edit starts the
//! draft with a checkpoint of the complete text.
//!
//! The input side never touches the disk or waits. It sends one bounded change
//! into a queue of one. When the queue is full, the store refused an edit or a
//! write failed, it sends no further edit until a checkpoint of the current
//! text is queued. The worker refuses queued edits after a failed checkpoint
//! until a checkpoint succeeds. A stopped worker ends capture for the session.
//!
//! Keeper schedules one worker per capture. Dropping a capture preserves
//! the draft unless the host explicitly requests retirement.

use crate::resources::{OwnedDocument, SavedText};
use crate::{Delta, EDITABLE_LIMIT, OpenId, Rejection, Session, Snapshot};
use pell_document::Revision;
use pell_storage::draft::store::{Journal, Store};
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::time::{Duration, Instant, SystemTime};

mod keeper;
pub use keeper::{DraftList, Keeper, Preview, Setting};
mod secure;
pub use secure::{SecureRequest, Secured};
mod restore;
pub use restore::{RecoveryReport, RecoveryStop, RestoreError, RestoredDraft, RestoredSession};

/// Added text the input path copies for one edit. A larger edit is protected
/// by the next checkpoint instead.
const EDIT_BYTES: usize = 4096;

/// Why a session cannot be protected by a draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unprotected {
    /// An unbounded session can hold raw controls that replay refuses.
    Unbounded,
    /// The session's limit plus the prefix exceeds what a draft holds.
    TooLarge,
    /// The session already records into a draft.
    Recording,
    Busy,
}

/// What the host can tell the person, kept as separate facts. None of them
/// means the document was saved.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Protection {
    /// The last sequence the store reported durable for this session's draft.
    pub durable: Option<u64>,
    pub revision: Option<Revision>,
    pub draft: Option<DraftIdentity>,
    pub written_at: Option<SystemTime>,
    /// A snapshot is needed even if recording started at this revision.
    pub owed: bool,
    pub pending: bool,
    pub paused: bool,
    pub retry_at: Option<Instant>,
    /// Effective edits made since the text that sequence holds.
    pub lag: u64,
    /// The last failed write, cleared by the next durable sequence, or
    /// `BrokenPipe` once the worker disconnects.
    pub failure: Option<ErrorKind>,
}

struct Message {
    generation: u64,
    revision: Revision,
    change: Change,
    epoch: u64,
    secure: Option<SecureRequest>,
}

enum Change {
    /// A byte range of the previous text, already offset by the prefix.
    Edit {
        range: Range<usize>,
        added: String,
    },
    Checkpoint {
        text: SavedText,
    },
}

struct Reply {
    generation: u64,
    revision: Revision,
    result: Written,
    secure: Option<SecureRequest>,
    draft: Option<DraftIdentity>,
    written_at: Option<SystemTime>,
}

enum Written {
    Durable(u64),
    /// Nothing was written because the journal needs a checkpoint first.
    Refused,
    Paused,
    Failed(ErrorKind),
    VerificationFailed(ErrorKind),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Alignment {
    /// No effective edit yet, so there is no draft.
    Idle,
    /// Every effective edit since the last queued checkpoint was queued too.
    Aligned,
    /// An edit was not queued or not written. Only a checkpoint may follow.
    Gapped,
    /// The worker stopped. No further changes or retries can be queued.
    Disconnected,
}

/// The input side, owned by one session.
pub(crate) struct Capture {
    /// Binds replies to this capture. A capture never outlives its session.
    generation: u64,
    prefix: &'static str,
    queue: SyncSender<Message>,
    replies: Mutex<Receiver<Reply>>,
    alignment: Alignment,
    // Attaching modified text can owe a checkpoint before the first edit.
    edited: bool,
    #[cfg(test)]
    clock: Option<Instant>,
    /// Outstanding FIFO write replies through the newest queued checkpoint.
    /// An earlier edit can have the same revision as its replacement.
    checkpoint_position: usize,
    durable: Option<u64>,
    /// The revision whose text `durable` holds, or the one recording began at.
    covered: Revision,
    failure: Option<ErrorKind>,
    draft: Option<DraftIdentity>,
    written_at: Option<SystemTime>,
    pending: usize,
    retry_at: Option<Instant>,
    delay: Duration,
    request: Option<SecureRequest>,
    secured: Option<Secured>,
    // Dropped after the queue so the keeper wakes to see disconnection.
    link: Option<keeper::Link>,
}

/// Start recording a session at `revision`. The worker side is returned to
/// the host. `limit` is the session's byte limit, if it has one.
pub(crate) fn start(
    limit: Option<usize>,
    prefix: &'static str,
    revision: Revision,
) -> Result<(Capture, Worker), Unprotected> {
    let limit = limit.ok_or(Unprotected::Unbounded)?;
    if limit
        .checked_add(prefix.len())
        .is_none_or(|bytes| bytes > EDITABLE_LIMIT)
    {
        return Err(Unprotected::TooLarge);
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let generation = NEXT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("capture generations exhausted");
    let (queue, receiver) = mpsc::sync_channel(1);
    // The input side reads every reply before it sends again, so at most the
    // queued change and the one being written are ever unanswered.
    let (replies_sender, replies) = mpsc::channel();
    let capture = Capture {
        generation,
        prefix,
        queue,
        replies: Mutex::new(replies),
        alignment: Alignment::Idle,
        edited: false,
        #[cfg(test)]
        clock: None,
        checkpoint_position: 0,
        durable: None,
        covered: revision,
        failure: None,
        draft: None,
        written_at: None,
        pending: 0,
        retry_at: None,
        delay: Duration::from_secs(1),
        request: None,
        secured: None,
        link: None,
    };
    let worker = Worker {
        prefix,
        replies: replies_sender,
        queue: receiver,
        journal: None,
        checkpoint_failed: false,
        label: String::new(),
        served: revision,
        secured: None,
    };
    Ok((capture, worker))
}

impl Capture {
    /// Record one effective edit that `document` now includes. Never blocks
    /// and never refuses the edit.
    pub(crate) fn observe(&mut self, document: &OwnedDocument, delta: &Delta) {
        self.cancel();
        self.poll();
        if !self.edited {
            self.edited = true;
            if let Some(link) = &self.link {
                link.first_edit();
            }
        }
        if self.alignment == Alignment::Aligned && !self.paused() {
            let revision = document.get().revision();
            let sent = self.edit(document, delta).is_some_and(|change| {
                self.send(Message {
                    generation: self.generation,
                    revision,
                    change,
                    epoch: self.epoch(),
                    secure: None,
                })
            });
            if sent {
                return;
            }
        }
        self.resync(document);
    }

    /// Read replies, retry a checkpoint the lane or a full queue refused, and
    /// report what is protected. Never blocks.
    pub(crate) fn refresh(&mut self, document: &OwnedDocument) -> Protection {
        self.poll();
        if self.alignment == Alignment::Gapped {
            self.resync(document);
        }
        Protection {
            durable: self.durable,
            revision: self.durable.map(|_| self.covered),
            draft: self.draft,
            written_at: self.written_at,
            owed: self.alignment == Alignment::Gapped
                || (self.durable.is_none() && self.pending != 0),
            pending: self.pending != 0,
            paused: self.paused(),
            retry_at: self
                .retry_at
                .filter(|_| !self.paused() && self.alignment == Alignment::Gapped),
            lag: document.get().revision().0 - self.covered.0,
            failure: self.failure,
        }
    }

    /// The change in prefixed coordinates, or None when it is too large to
    /// copy on the input path.
    fn edit(&self, document: &OwnedDocument, delta: &Delta) -> Option<Change> {
        if delta.new.len() > EDIT_BYTES {
            return None;
        }
        let added = document.get().content().chunks(delta.new.clone()).ok()?;
        let offset = self.prefix.len();
        Some(Change::Edit {
            range: delta.old.start + offset..delta.old.end + offset,
            added: added.collect(),
        })
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.clock {
            return now;
        }
        Instant::now()
    }

    pub(crate) fn resync(&mut self, document: &OwnedDocument) {
        if self.alignment == Alignment::Disconnected {
            return;
        }
        self.alignment = Alignment::Gapped;
        if self.request.is_some()
            || self.paused()
            || self.retry_at.is_some_and(|at| self.now() < at)
        {
            return;
        }
        // A busy lane means protection lags. Saves keep their slots.
        let Ok(text) = document.capture_checkpoint() else {
            return;
        };
        let revision = document.get().revision();
        let message = Message {
            generation: self.generation,
            revision,
            change: Change::Checkpoint { text },
            epoch: self.epoch(),
            secure: None,
        };
        self.send(message);
    }

    fn epoch(&self) -> u64 {
        self.link.as_ref().map_or(0, keeper::Link::epoch)
    }

    /// A full or closed queue drops the message, including any reservation.
    fn send(&mut self, message: Message) -> bool {
        let checkpoint = matches!(message.change, Change::Checkpoint { .. });
        match self.queue.try_send(message) {
            Ok(()) => {
                self.pending += 1;
                if checkpoint {
                    self.checkpoint_position = self.pending;
                    self.alignment = Alignment::Aligned;
                }
                if let Some(link) = &self.link {
                    link.wake();
                }
                true
            }
            Err(TrySendError::Full(_)) => false,
            Err(TrySendError::Disconnected(_)) => {
                // The worker may have finished between poll and try_send.
                // Its reply sender closes first, so poll drains it here.
                self.poll();
                false
            }
        }
    }

    fn poll(&mut self) {
        if self
            .request
            .is_some_and(|request| request.epoch != self.epoch())
        {
            self.cancel();
        }
        loop {
            // Only exclusive access reads replies, so this never locks.
            match self.replies.get_mut().expect("reply receiver").try_recv() {
                Ok(reply) => self.accept(reply),
                Err(TryRecvError::Empty) => {
                    if self.link.as_mut().is_some_and(keeper::Link::take_retry) {
                        self.retry_at = None;
                    }
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.cancel();
                    self.pending = 0;
                    self.checkpoint_position = 0;
                    self.retry_at = None;
                    self.alignment = Alignment::Disconnected;
                    self.failure = Some(ErrorKind::BrokenPipe);
                    return;
                }
            }
        }
    }

    /// Replies of another capture, or older than what is already durable,
    /// change nothing.
    fn accept(&mut self, reply: Reply) {
        if reply.generation != self.generation {
            return;
        }
        if !matches!(reply.result, Written::VerificationFailed(_)) {
            self.pending = self.pending.saturating_sub(1);
            self.checkpoint_position = self.checkpoint_position.saturating_sub(1);
        }
        let matching = reply.secure.is_some() && self.request == reply.secure;
        if matching && !matches!(reply.result, Written::Durable(_)) {
            self.cancel();
        }
        match reply.result {
            Written::Durable(sequence) => {
                let newer = self.durable.is_none_or(|durable| sequence > durable)
                    && reply.revision.0 >= self.covered.0;
                if newer {
                    self.durable = Some(sequence);
                    self.covered = reply.revision;
                    self.failure = None;
                    self.retry_at = None;
                    self.delay = Duration::from_secs(1);
                    self.draft = reply.draft;
                    self.written_at = reply.written_at;
                    if matching && let (Some(request), Some(draft)) = (reply.secure, reply.draft) {
                        self.secured = Some(Secured { request, draft });
                    }
                }
            }
            Written::Refused | Written::Paused => self.unwritten(),
            Written::Failed(kind) | Written::VerificationFailed(kind) => {
                self.failure = Some(kind);
                if self.link.is_some() {
                    self.retry_at = Some(self.now() + self.delay);
                    self.delay = (self.delay * 2).min(Duration::from_secs(60));
                }
                self.unwritten();
            }
        }
    }

    /// After consuming this reply, only a checkpoint still ahead can cover
    /// the gap. Edits queued behind a failed checkpoint cannot repair it.
    fn unwritten(&mut self) {
        if self.request.is_none() && self.checkpoint_position == 0 {
            self.alignment = Alignment::Gapped;
        }
    }
}

/// Access to a private draft directory for capture workers.
pub struct DraftStore(Store);

impl DraftStore {
    /// Open or create a private directory at an absolute path whose parent
    /// exists. The store refuses new drafts once `max_drafts` is reached.
    /// Open it off the input thread. Only Linux and macOS support opening it.
    pub fn open(root: &Path, max_drafts: usize) -> io::Result<Self> {
        Store::open(root, max_drafts).map(Self)
    }
}

/// The stable identity of a draft, independent of its checkpoint sequence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DraftIdentity([u8; 16]);

impl DraftIdentity {
    /// Stable identifier bytes for matching the draft during recovery.
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// The writing side of one session's draft. It owns the draft's only journal.
pub struct Worker {
    prefix: &'static str,
    // Drop replies before the queue so a disconnected send can drain them.
    replies: Sender<Reply>,
    queue: Receiver<Message>,
    journal: Option<Journal>,
    checkpoint_failed: bool,
    label: String,
    served: Revision,
    secured: Option<Secured>,
}

impl Worker {
    pub(crate) fn set_label(&mut self, label: &str) {
        self.label =
            label[..label.floor_char_boundary(pell_storage::draft::LABEL_BYTES)].to_owned();
    }

    /// Write one queued change. Returns false immediately if none is queued.
    pub fn serve_next(&mut self, store: &DraftStore) -> bool {
        match self.queue.try_recv() {
            Ok(message) => {
                self.serve(&store.0, message);
                true
            }
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => false,
        }
    }

    /// Write changes as they arrive until the session stops recording.
    pub fn run(&mut self, store: &DraftStore) {
        while let Ok(message) = self.queue.recv() {
            self.serve(&store.0, message);
        }
    }

    /// The draft, once a checkpoint has created it.
    pub fn draft(&self) -> Option<DraftIdentity> {
        self.journal
            .as_ref()
            .map(|journal| DraftIdentity(journal.id().0))
    }

    fn serve(&mut self, store: &Store, message: Message) {
        let result = match message.change {
            Change::Checkpoint { text } => self.checkpoint(store, text).and_then(|sequence| {
                if message.secure.is_some() {
                    store.verify(self.journal.as_ref().ok_or(ErrorKind::NotFound)?)?;
                }
                Ok(Some(sequence))
            }),
            Change::Edit { range, added } => self.append(range, &added),
        };
        let result = match result {
            Ok(Some(sequence)) => Written::Durable(sequence),
            Ok(None) => Written::Refused,
            Err(error) => Written::Failed(error.kind()),
        };
        self.answer(message.generation, message.revision, message.secure, result);
    }

    fn answer(
        &mut self,
        generation: u64,
        revision: Revision,
        secure: Option<SecureRequest>,
        result: Written,
    ) {
        self.served.0 = self.served.0.max(revision.0);
        let success = matches!(result, Written::Durable(_));
        self.checkpoint_failed = !success;
        let draft = self.draft();
        self.secured = match (secure, draft) {
            (Some(request), Some(draft)) if success => Some(Secured { request, draft }),
            _ => None,
        };
        // A closed session no longer needs the answer.
        let _ = self.replies.send(Reply {
            generation,
            revision,
            secure,
            draft,
            written_at: success.then(SystemTime::now),
            result,
        });
    }

    fn checkpoint(&mut self, store: &Store, text: SavedText) -> io::Result<u64> {
        self.checkpoint_failed = true;
        let content = text.content();
        let mut full = String::with_capacity(self.prefix.len() + content.len_bytes());
        full.push_str(self.prefix);
        let chunks = content
            .chunks(0..content.len_bytes())
            .map_err(|_| ErrorKind::InvalidData)?;
        full.extend(chunks);
        // Return the reservation before the disk work.
        drop(text);
        self.write_checkpoint(store, &full)
    }

    fn write_checkpoint(&mut self, store: &Store, full: &str) -> io::Result<u64> {
        let result = match &mut self.journal {
            Some(journal) => store
                .check_writer(journal)
                .and_then(|()| journal.checkpoint_with_label(full, &self.label)),
            None => store
                .create_with_label(full, &self.label)
                .map(|journal| self.journal.insert(journal).durable()),
        };
        self.checkpoint_failed = result.is_err();
        result
    }

    fn append(&mut self, range: Range<usize>, added: &str) -> io::Result<Option<u64>> {
        // Storage can still accept edits after a same-text checkpoint fails
        // before consuming a sequence. Capture must realign first.
        if self.checkpoint_failed {
            return Ok(None);
        }
        let Some(journal) = self.journal.as_mut() else {
            return Ok(None);
        };
        match journal.append(range, added)? {
            Some(_) => journal.sync().map(Some),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests;
