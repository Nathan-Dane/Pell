//! Opt-in draft capture for bounded sessions, and the worker that writes it.
//!
//! A session records nothing until the host calls `Session::protect`. After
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
//! The worker runs wherever the host chooses and owns the only `Journal` of
//! its draft. Dropping either side keeps the draft. Retiring it is the host's
//! decision and nothing here does so.

use crate::resources::{OwnedDocument, SavedText};
use crate::{Delta, EDITABLE_LIMIT};
use pell_document::Revision;
use pell_storage::draft::store::{Journal, Store};
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};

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
}

/// What the host can tell the person, kept as separate facts. None of them
/// means the document was saved.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Protection {
    /// The last sequence the store reported durable for this session's draft.
    pub durable: Option<u64>,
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
}

enum Written {
    Durable(u64),
    /// Nothing was written because the journal needs a checkpoint first.
    Refused,
    Failed(ErrorKind),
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
    /// The revision of the last queued checkpoint. Refusals of earlier
    /// changes are already covered by it.
    checkpoint: Option<Revision>,
    durable: Option<u64>,
    /// The revision whose text `durable` holds, or the one recording began at.
    covered: Revision,
    failure: Option<ErrorKind>,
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
        checkpoint: None,
        durable: None,
        covered: revision,
        failure: None,
    };
    let worker = Worker {
        prefix,
        replies: replies_sender,
        queue: receiver,
        journal: None,
        checkpoint_failed: false,
    };
    Ok((capture, worker))
}

impl Capture {
    /// Record one effective edit that `document` now includes. Never blocks
    /// and never refuses the edit.
    pub(crate) fn observe(&mut self, document: &OwnedDocument, delta: &Delta) {
        self.poll();
        if self.alignment == Alignment::Aligned {
            let revision = document.get().revision();
            let sent = self.edit(document, delta).is_some_and(|change| {
                self.send(Message {
                    generation: self.generation,
                    revision,
                    change,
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

    fn resync(&mut self, document: &OwnedDocument) {
        if self.alignment == Alignment::Disconnected {
            return;
        }
        self.alignment = Alignment::Gapped;
        // A busy lane means protection lags. Saves keep their slots.
        let Ok(text) = document.capture_checkpoint() else {
            return;
        };
        let revision = document.get().revision();
        let message = Message {
            generation: self.generation,
            revision,
            change: Change::Checkpoint { text },
        };
        if self.send(message) {
            self.alignment = Alignment::Aligned;
            self.checkpoint = Some(revision);
        }
    }

    /// A full or closed queue drops the message, including any reservation.
    fn send(&mut self, message: Message) -> bool {
        match self.queue.try_send(message) {
            Ok(()) => true,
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
        loop {
            // Only exclusive access reads replies, so this never locks.
            match self.replies.get_mut().expect("reply receiver").try_recv() {
                Ok(reply) => self.accept(reply),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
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
        match reply.result {
            Written::Durable(sequence) => {
                let newer = self.durable.is_none_or(|durable| sequence > durable)
                    && reply.revision.0 >= self.covered.0;
                if newer {
                    self.durable = Some(sequence);
                    self.covered = reply.revision;
                    self.failure = None;
                }
            }
            Written::Refused => self.unwritten(reply.revision),
            Written::Failed(kind) => {
                self.failure = Some(kind);
                self.unwritten(reply.revision);
            }
        }
    }

    /// The worker drops every edit until the next checkpoint succeeds, so only
    /// a change at or after the last queued checkpoint needs another one.
    fn unwritten(&mut self, revision: Revision) {
        if self
            .checkpoint
            .is_none_or(|checkpoint| revision.0 >= checkpoint.0)
        {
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
}

impl Worker {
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
            Change::Checkpoint { text } => self.checkpoint(store, text).map(Some),
            Change::Edit { range, added } => self.append(range, &added),
        };
        let result = match result {
            Ok(Some(sequence)) => Written::Durable(sequence),
            Ok(None) => Written::Refused,
            Err(error) => Written::Failed(error.kind()),
        };
        // A closed session no longer needs the answer.
        let _ = self.replies.send(Reply {
            generation: message.generation,
            revision: message.revision,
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
            Some(journal) => journal.checkpoint(full),
            None => store
                .create(full)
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
