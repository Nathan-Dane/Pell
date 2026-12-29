use super::*;
use pell_storage::draft::DraftId;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, OnceLock};
use std::thread::{self, Thread};

const QUOTA: usize = 128;
const MAX_WORKERS: usize = 256;
const INTERVAL: Duration = Duration::from_secs(1);

/// Supplied by the host's settings reader. Missing file or no choice is
/// Default. A parse or read error must be returned as an error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Setting {
    Default,
    On,
    Off,
}

impl Setting {
    pub fn enabled(self) -> bool {
        match self {
            Self::Default => !cfg!(debug_assertions),
            Self::On => true,
            Self::Off => false,
        }
    }
}

#[derive(Default, Debug)]
pub struct DraftList {
    pub ids: Vec<DraftIdentity>,
    pub truncated: bool,
}

pub struct Preview {
    pub label: String,
    pub modified: Option<SystemTime>,
    pub sequence: u64,
    pub first_line: String,
}

#[derive(Default)]
struct State {
    // Each observed pause invalidates even a proof not yet read by the host.
    epoch: AtomicU64,
    paused: AtomicBool,
    retry: AtomicU64,
    check: AtomicBool,
    count: AtomicUsize,
}

struct Wake(Thread);

impl Drop for Wake {
    fn drop(&mut self) {
        self.0.unpark();
    }
}

/// One per application. Clones share a bounded mailbox and a single disk
/// thread. The notification callback should only wake the host event loop.
#[derive(Clone)]
pub struct Keeper {
    commands: SyncSender<Command>,
    state: Arc<State>,
    wake: Arc<Wake>,
}

type Retirement = (Revision, Sender<io::Result<()>>);

#[derive(Default)]
struct End {
    retire: OnceLock<Retirement>,
    closed: AtomicBool,
    queued: AtomicBool,
    authorized: AtomicU64,
}

pub(super) struct Link {
    keeper: Keeper,
    end: Arc<End>,
    retry: u64,
}

impl Link {
    pub(super) fn authorize(&self, request: Option<SecureRequest>) {
        self.end.authorized.store(
            request.map_or(0, |request| request.number + 1),
            Ordering::Release,
        );
    }

    pub(super) fn wake(&self) {
        self.end.queued.store(true, Ordering::Release);
        self.keeper.wake.0.unpark();
    }

    pub(super) fn first_edit(&self) {
        self.keeper.check_setting();
    }

    pub(super) fn take_retry(&mut self) -> bool {
        let retry = self.keeper.state.retry.load(Ordering::Acquire);
        std::mem::replace(&mut self.retry, retry) != retry
    }

    pub(super) fn epoch(&self) -> u64 {
        self.keeper.state.epoch.load(Ordering::Acquire)
    }
    pub(super) fn paused(&self) -> bool {
        self.keeper.paused()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.end.closed.store(true, Ordering::Release);
        self.keeper.wake.0.unpark();
    }
}

enum Command {
    Add(Box<Entry>),
    List(Sender<io::Result<DraftList>>),
    Preview(DraftIdentity, Sender<Result<Preview, RestoreError>>),
    Restore(DraftIdentity, Sender<Result<RestoredDraft, RestoreError>>),
    Verify(Vec<Secured>, Sender<io::Result<()>>),
    Retry,
}

impl Keeper {
    /// Does no I/O until a request arrives. The reader runs on the disk
    /// thread, including on first edit, activation, Retry and Secure.
    pub fn start(
        root: PathBuf,
        read: impl FnMut() -> io::Result<Setting> + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (commands, inbox) = mpsc::sync_channel(MAX_WORKERS);
        let state = Arc::new(State::default());
        let service = Service {
            root,
            store: None,
            cleaned: false,
            state: state.clone(),
            workers: VecDeque::new(),
            read: Box::new(read),
            notify: Box::new(notify),
        };
        let thread = thread::Builder::new()
            .name("draft keeper".into())
            .spawn(move || service.run(inbox))?;
        Ok(Self {
            commands,
            state,
            wake: Arc::new(Wake(thread.thread().clone())),
        })
    }

    /// Attach without waiting for the disk. Use modified for restored copies
    /// and for documents already changed when recovery becomes available.
    pub fn protect(
        &self,
        session: &mut Session,
        prefix: &'static str,
        label: &str,
        modified: bool,
    ) -> Result<(), Unprotected> {
        if session.draft.is_some() {
            return Err(Unprotected::Recording);
        }
        let (mut capture, mut worker) =
            start(session.byte_limit(), prefix, session.document().revision())?;
        worker.set_label(label);
        if self
            .state
            .count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_WORKERS).then_some(count + 1)
            })
            .is_err()
        {
            return Err(Unprotected::Busy);
        }
        let end = Arc::new(End::default());
        let entry = Entry {
            worker,
            end: end.clone(),
            next: None,
        };
        if self.send(Command::Add(Box::new(entry))).is_err() {
            self.state.count.fetch_sub(1, Ordering::Release);
            return Err(Unprotected::Busy);
        }
        capture.link = Some(Link {
            keeper: self.clone(),
            end,
            retry: self.state.retry.load(Ordering::Acquire),
        });
        if modified {
            self.check_setting();
            capture.resync(&session.document);
        }
        session.draft = Some(Box::new(capture));
        Ok(())
    }

    fn send(&self, command: Command) -> Result<(), Rejection> {
        self.commands
            .try_send(command)
            .map_err(|_| Rejection::Busy)?;
        self.wake.0.unpark();
        Ok(())
    }

    fn request<T>(
        &self,
        make: impl FnOnce(Sender<T>) -> Command,
    ) -> Result<Receiver<T>, Rejection> {
        let (tx, rx) = mpsc::channel();
        self.send(make(tx))?;
        Ok(rx)
    }

    pub fn list(&self) -> Result<Receiver<io::Result<DraftList>>, Rejection> {
        self.request(Command::List)
    }

    pub fn preview(
        &self,
        id: DraftIdentity,
    ) -> Result<Receiver<Result<Preview, RestoreError>>, Rejection> {
        self.request(|tx| Command::Preview(id, tx))
    }

    pub fn restore(
        &self,
        id: DraftIdentity,
    ) -> Result<Receiver<Result<RestoredDraft, RestoreError>>, Rejection> {
        self.request(|tx| Command::Restore(id, tx))
    }

    pub fn verify_again(&self, answers: &[Secured]) -> Result<Receiver<io::Result<()>>, Rejection> {
        if answers.is_empty()
            || answers.len() > QUOTA
            || answers
                .iter()
                .any(|answer| answer.request.attempt != answers[0].request.attempt)
        {
            return Err(Rejection::Stale);
        }
        self.request(|tx| Command::Verify(answers.to_vec(), tx))
    }

    /// Activation and changes to settings can coalesce into one read.
    pub fn check_setting(&self) {
        self.state.check.store(true, Ordering::Release);
        self.wake.0.unpark();
    }

    pub fn paused(&self) -> bool {
        self.state.paused.load(Ordering::Acquire)
    }

    pub fn retry(&self) -> Result<(), Rejection> {
        self.send(Command::Retry)
    }
}

impl Session {
    /// Detach this capture. Draining and removal are asynchronous, so a new
    /// capture may already be running when this receipt arrives.
    pub fn retire_draft(
        &mut self,
        snapshot: Snapshot,
    ) -> Result<Receiver<io::Result<()>>, Rejection> {
        if snapshot != self.snapshot() {
            return Err(Rejection::Stale);
        }
        let link = self
            .draft
            .as_ref()
            .and_then(|capture| capture.link.as_ref())
            .ok_or(Rejection::Stale)?;
        let (tx, rx) = mpsc::channel();
        link.end
            .retire
            .set((snapshot.revision, tx))
            .map_err(|_| Rejection::Stale)?;
        self.draft = None;
        Ok(rx)
    }

    /// End protection without authorizing removal.
    pub fn keep_draft(&mut self) {
        self.draft = None;
    }
}

struct Entry {
    worker: Worker,
    end: Arc<End>,
    next: Option<Instant>,
}

impl Entry {
    fn finish(mut self) {
        if let Some((revision, tx)) = self.end.retire.get() {
            let result = if self.worker.served.0 > revision.0 {
                Err(ErrorKind::InvalidInput.into())
            } else {
                self.worker.journal.take().map_or(Ok(()), Journal::retire)
            };
            let _ = tx.send(result);
        }
    }
}

struct Service {
    root: PathBuf,
    store: Option<DraftStore>,
    cleaned: bool,
    state: Arc<State>,
    workers: VecDeque<Box<Entry>>,
    read: Box<dyn FnMut() -> io::Result<Setting> + Send>,
    notify: Box<dyn Fn() + Send>,
}

impl Service {
    fn run(mut self, inbox: Receiver<Command>) {
        loop {
            let mut active = false;
            if self.state.check.swap(false, Ordering::AcqRel) {
                self.enabled();
                (self.notify)();
                active = true;
            }
            // One bounded read between writes, even under continuous demand.
            match inbox.try_recv() {
                Ok(command) => {
                    self.command(command);
                    (self.notify)();
                    active = true;
                }
                Err(TryRecvError::Disconnected) if self.workers.is_empty() => break,
                _ => {}
            }
            let (served, deadline) = self.turn(Instant::now);
            if !active && !served {
                match deadline {
                    Some(at) => thread::park_timeout(at.saturating_duration_since(Instant::now())),
                    None => thread::park(),
                }
            }
        }
    }

    fn turn(&mut self, now: impl Fn() -> Instant) -> (bool, Option<Instant>) {
        let mut deadline = None;
        for _ in 0..self.workers.len() {
            let mut entry = self.workers.pop_front().expect("counted worker");
            let closed = entry.end.closed.load(Ordering::Acquire);
            let queued = entry.end.queued.load(Ordering::Acquire);
            if let Some(at) = entry.next
                && at > now()
                && queued
            {
                deadline = Some(deadline.map_or(at, |old: Instant| old.min(at)));
                self.workers.push_back(entry);
                continue;
            }
            if !closed && !queued {
                self.workers.push_back(entry);
                continue;
            }
            entry.end.queued.store(false, Ordering::Release);
            match entry.worker.queue.try_recv() {
                Ok(message) => {
                    self.write(&mut entry, message, &now);
                    self.workers.push_back(entry);
                }
                Err(TryRecvError::Disconnected) => {
                    entry.finish();
                    self.state.count.fetch_sub(1, Ordering::Release);
                }
                Err(TryRecvError::Empty) => {
                    self.workers.push_back(entry);
                    continue;
                }
            }
            (self.notify)();
            return (true, deadline);
        }
        (false, deadline)
    }

    fn enabled(&mut self) -> bool {
        let enabled = match (self.read)() {
            Ok(setting) => setting.enabled(),
            Err(error) if error.kind() == ErrorKind::NotFound => Setting::Default.enabled(),
            Err(_) => false,
        };
        if !enabled {
            self.state.epoch.fetch_add(1, Ordering::AcqRel);
        }
        self.state.paused.store(!enabled, Ordering::Release);
        enabled
    }

    fn write(&mut self, entry: &mut Entry, message: Message, now: impl Fn() -> Instant) {
        let worker = &mut entry.worker;
        let refuse = |worker: &mut Worker, result| {
            worker.answer(message.generation, message.revision, message.secure, result);
        };
        if !self.enabled() || message.epoch != self.state.epoch.load(Ordering::Acquire) {
            refuse(worker, Written::Paused);
            return;
        }
        if self.store.is_none() || !self.cleaned {
            match DraftStore::open(&self.root, QUOTA) {
                Ok(store) => {
                    if !self.cleaned {
                        self.cleaned = true;
                        if let Ok(list) = store.0.list() {
                            for id in list.ids {
                                // Occupied, damaged and leased folders stay.
                                let _ = store.0.remove_empty(id);
                            }
                        }
                    }
                    self.store = Some(store);
                }
                Err(error) => {
                    refuse(worker, Written::Failed(error.kind()));
                    return;
                }
            }
            if !self.enabled() {
                refuse(worker, Written::Paused);
                return;
            }
        }
        entry.next = Some(now() + INTERVAL);
        worker.serve(&self.store.as_ref().expect("opened").0, message);
    }

    fn existing(&mut self) -> io::Result<Option<&DraftStore>> {
        if self.store.is_none() {
            self.store = Store::open_existing(&self.root, QUOTA)?.map(DraftStore);
        }
        Ok(self.store.as_ref())
    }

    fn reader(&mut self) -> Result<&DraftStore, RestoreError> {
        self.existing()
            .map_err(RestoreError::Read)?
            .ok_or_else(|| RestoreError::Read(ErrorKind::NotFound.into()))
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Add(entry) => self.workers.push_back(entry),
            Command::Retry => {
                self.store = None;
                self.enabled();
                self.state.retry.fetch_add(1, Ordering::Release);
            }
            Command::List(tx) => {
                let result = self.existing().and_then(|store| {
                    let Some(store) = store else {
                        return Ok(DraftList::default());
                    };
                    let list = store.0.list()?;
                    Ok(DraftList {
                        ids: list.ids.into_iter().map(|id| DraftIdentity(id.0)).collect(),
                        truncated: list.truncated,
                    })
                });
                if result
                    .as_ref()
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound)
                {
                    self.store = None;
                    let _ = tx.send(Ok(DraftList::default()));
                } else {
                    let _ = tx.send(result);
                }
            }
            Command::Preview(id, tx) => {
                let _ = tx.send(self.reader().and_then(|store| {
                    let recovery = store.0.recover(DraftId(id.0)).map_err(RestoreError::Read)?;
                    let prefix = recovery.prefix.map_err(|stop| {
                        RestoreError::NoCheckpoint(RecoveryStop::from_replay(stop))
                    })?;
                    let first_line = prefix
                        .text
                        .trim_start_matches('\u{feff}')
                        .chars()
                        .take_while(|ch| !matches!(*ch, '\r' | '\n'))
                        .take(256)
                        .collect();
                    Ok(Preview {
                        label: prefix.label,
                        modified: recovery.modified,
                        sequence: prefix.sequence,
                        first_line,
                    })
                }));
            }
            Command::Restore(id, tx) => {
                let _ = tx.send(self.reader().and_then(|store| store.restore(id)));
            }
            Command::Verify(answers, tx) => {
                let _ = tx.send(self.verify(&answers));
            }
        }
    }

    fn verify(&mut self, answers: &[Secured]) -> io::Result<()> {
        if !self.enabled() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let epoch = self.state.epoch.load(Ordering::Acquire);
        if let Err(error) = self.existing().and_then(|store| {
            store
                .map(|_| ())
                .ok_or_else(|| io::Error::from(ErrorKind::NotFound))
        }) {
            self.state.epoch.fetch_add(1, Ordering::AcqRel);
            return Err(error);
        }
        let store = self.store.as_ref().expect("present");
        for answer in answers {
            let request = answer.request;
            let entry = self
                .workers
                .iter_mut()
                .find(|entry| entry.worker.secured == Some(*answer))
                .filter(|entry| {
                    !entry.end.closed.load(Ordering::Acquire)
                        && request.epoch == epoch
                        && entry.end.authorized.load(Ordering::Acquire) == request.number + 1
                })
                .ok_or(ErrorKind::InvalidInput)?;
            let worker = &mut entry.worker;
            if let Err(error) = store
                .0
                .verify(worker.journal.as_ref().ok_or(ErrorKind::NotFound)?)
            {
                worker.answer(
                    request.generation,
                    request.snapshot.revision,
                    Some(request),
                    Written::VerificationFailed(error.kind()),
                );
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use crate::Edit;

    fn manual_worker(root: &Path) -> (Service, Session) {
        let (commands, inbox) = mpsc::sync_channel(1);
        let state = Arc::new(State::default());
        let keeper = Keeper {
            commands,
            state: state.clone(),
            wake: Arc::new(Wake(thread::current())),
        };
        let mut service = Service {
            root: root.to_owned(),
            store: None,
            cleaned: false,
            state,
            workers: VecDeque::new(),
            read: Box::new(|| Ok(Setting::On)),
            notify: Box::new(|| {}),
        };
        let mut session = Session::bounded(String::new(), 16).expect("bounded");
        keeper
            .protect(&mut session, "", "test", false)
            .expect("worker");
        service.command(inbox.try_recv().expect("registered"));
        (service, session)
    }

    #[test]
    fn automatic_retry_caps_then_resets_and_repairs_a_linked_base() -> io::Result<()> {
        use std::fs;

        let dir = tempfile::tempdir()?;
        let parent = dir.path().join("missing");
        let root = parent.join("drafts");
        let (mut service, mut session) = manual_worker(&root);
        let mut now = Instant::now();
        let refresh = |session: &mut Session, at| {
            session.draft.as_mut().expect("attached").clock = Some(at);
            session.refresh_protection().expect("protection")
        };
        session
            .apply(
                session.snapshot(),
                Edit::Replace {
                    range: 0..0,
                    value: "before",
                },
            )
            .expect("first edit");
        for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
            assert!(service.turn(|| now).0);
            let failure = refresh(&mut session, now);
            let deadline = now + Duration::from_secs(seconds);
            assert_eq!(failure.failure, Some(ErrorKind::NotFound));
            assert_eq!(failure.retry_at, Some(deadline));
            assert!(!refresh(&mut session, deadline - Duration::from_nanos(1)).pending);
            now = deadline;
            assert!(refresh(&mut session, now).pending);
        }
        fs::create_dir(parent)?;
        assert!(service.turn(|| now).0);
        let first = refresh(&mut session, now);
        assert_eq!(first.retry_at, None);
        assert_eq!(first.durable, Some(1));
        let id = DraftId(*first.draft.expect("draft").as_bytes());
        let folder = root.join(format!("{:032x}", u128::from_be_bytes(id.0)));
        let alias = dir.path().join("alias");
        fs::hard_link(folder.join("0000000000000001.draft"), &alias)?;
        let before = fs::read(&alias)?;
        session
            .apply(
                session.snapshot(),
                Edit::Replace {
                    range: 0..6,
                    value: "after",
                },
            )
            .expect("small edit");
        now += INTERVAL;
        assert!(service.turn(|| now).0);
        let failed = refresh(&mut session, now);
        assert_eq!(failed.durable, first.durable);
        assert_eq!(failed.lag, 1);
        assert!(failed.owed);
        assert_eq!(failed.retry_at, Some(now + Duration::from_secs(1)));
        assert_eq!(fs::read(&alias)?, before);
        now += Duration::from_secs(1);
        assert!(refresh(&mut session, now).pending);
        assert!(service.turn(|| now).0);
        let repaired = refresh(&mut session, now);
        assert_eq!(repaired.failure, None);
        assert_eq!(repaired.lag, 0);
        assert_eq!(repaired.durable, Some(2));
        drop(session);
        assert!(service.turn(|| now).0);
        let store = Store::open_existing(&root, QUOTA)?.expect("present");
        let recovered = store.recover(id)?.prefix.expect("new checkpoint");
        assert_eq!(recovered.text, "after");
        assert_eq!(recovered.label, "test");
        assert_eq!(fs::read(alias)?, before);
        Ok(())
    }

    #[test]
    fn three_edits_cross_two_ticks_without_another_keystroke() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("drafts");
        let (mut service, mut session) = manual_worker(&root);
        let edit = |session: &mut Session, pos, value| {
            session
                .apply(
                    session.snapshot(),
                    Edit::Replace {
                        range: pos..pos,
                        value,
                    },
                )
                .expect("edit");
        };
        let start = Instant::now();
        edit(&mut session, 0, "a");
        assert!(service.turn(|| start).0);
        edit(&mut session, 1, "b");
        assert_eq!(
            service.turn(|| start + INTERVAL - Duration::from_nanos(1)),
            (false, Some(start + INTERVAL))
        );
        edit(&mut session, 2, "c");
        assert!(service.turn(|| start + INTERVAL).0);
        let lagging = session.refresh_protection().expect("catch up");
        assert_eq!(lagging.lag, 1);
        assert!(lagging.pending);
        assert!(!service.turn(|| start + INTERVAL).0);
        assert!(service.turn(|| start + INTERVAL * 2).0);
        let current = session.refresh_protection().expect("durable");
        assert_eq!(current.lag, 0);
        assert_eq!(current.revision, Some(Revision(3)));
        assert_eq!(service.turn(|| start + INTERVAL * 2), (false, None));
        let id = current.draft.expect("draft");
        // Even a stale retirement delivered directly to a draining worker
        // cannot remove text newer than the named revision.
        let (tx, rx) = mpsc::channel();
        assert!(service.workers[0].end.retire.set((Revision(2), tx)).is_ok());
        drop(session);
        assert!(service.turn(|| start + INTERVAL * 2).0);
        assert!(rx.try_recv().expect("receipt").is_err());
        let store = Store::open_existing(&root, QUOTA)?.expect("present");
        assert_eq!(
            store.recover(DraftId(id.0))?.prefix.expect("text").text,
            "abc"
        );
        Ok(())
    }
}
