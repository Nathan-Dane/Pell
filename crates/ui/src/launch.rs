//! One reserved Open crosses platform startup. Only the worker leaves the main thread.
use pell_views::{
    operations::{FileLifecycle, OpenReply},
    presentation::files::Files,
    window::WindowSessions,
};
use std::{
    future::poll_fn,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    task::{Poll, Waker},
    time::Instant,
};

pub struct FileLaunch {
    pub(super) sessions: WindowSessions,
    pub(super) pending: Pending,
}

pub(super) struct Pending {
    pub path: PathBuf,
    pub started: Instant,
    pub flow: FileLifecycle,
    pub delivery: Delivery<OpenReply>,
}

impl FileLaunch {
    pub(super) fn start(path: PathBuf, files: Files) -> Self {
        let (launch, read) = Self::prepare(path);
        // Dropping the worker on spawn failure reports a failed Open.
        let _ = std::thread::Builder::new()
            .name("pell-open".into())
            .spawn(move || read(files));
        launch
    }

    /// Run the returned work once on a file thread before entering the platform.
    pub fn prepare(path: PathBuf) -> (Self, impl FnOnce(Files) + Send + 'static) {
        Self::prepare_with(path, WindowSessions::empty)
    }

    fn prepare_with(
        path: PathBuf,
        empty: impl FnOnce() -> WindowSessions,
    ) -> (Self, impl FnOnce(Files) + Send + 'static) {
        let started = Instant::now();
        let mut sessions = empty();
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = flow
            .open_path(sessions.file_source(), path.clone())
            .expect("empty window accepts Open");
        let work = sessions
            .start_launch(&mut flow, job)
            .expect("first worker slot");
        let (delivery, sender) = Delivery::pair();
        let pending = Pending {
            path,
            started,
            flow,
            delivery,
        };
        (Self { sessions, pending }, move |files| {
            sender.run(|| work.execute(files))
        })
    }
}

// A Keeper notification has no payload. Only the window owns the slot.
pub(super) struct DraftSignals(Arc<Mutex<Signal>>);

#[derive(Default)]
struct Signal {
    pending: bool,
    waiter: Option<Waker>,
}

impl DraftSignals {
    #[cfg(test)]
    pub(super) fn pair() -> (Self, impl Fn() + Send + 'static) {
        let receiver = Self(Arc::default());
        let weak = Arc::downgrade(&receiver.0);
        (receiver, move || {
            let Some(slot) = weak.upgrade() else { return };
            let waiter = {
                let mut signal = slot.lock().expect("draft signal");
                signal.pending = true;
                signal.waiter.take()
            };
            if let Some(waiter) = waiter {
                waiter.wake();
            }
        })
    }

    pub(super) async fn receive(&mut self) {
        let mut first = true;
        poll_fn(|cx| {
            let mut signal = self.0.lock().expect("draft signal");
            // Even a continuously busy producer gets at most one update per turn.
            if std::mem::take(&mut first) && signal.pending {
                drop(signal);
                cx.waker().wake_by_ref();
                Poll::Pending
            } else if std::mem::take(&mut signal.pending) {
                Poll::Ready(())
            } else {
                signal.waiter = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

// A single-use channel. The window owns the buffer, so a failed window
// releases even a queued document. Never hold the lock during I/O or wake.
pub(super) struct Delivery<T>(Arc<Mutex<Slot<T>>>);

struct Slot<T> {
    waiter: Option<Waker>,
    reply: Option<T>,
    closed: bool,
}

pub(super) struct Sender<T> {
    slot: Weak<Mutex<Slot<T>>>,
    reply: Option<T>,
}

impl<T> Sender<T> {
    pub(super) fn run(mut self, work: impl FnOnce() -> T) {
        if self.slot.strong_count() != 0 {
            self.reply = Some(work());
        }
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.upgrade() {
            let mut slot = slot.lock().expect("delivery slot");
            slot.reply = self.reply.take();
            slot.closed = true;
            let waiter = slot.waiter.take();
            drop(slot);
            if let Some(waiter) = waiter {
                waiter.wake();
            }
        }
    }
}

impl<T> Delivery<T> {
    pub(super) fn pair() -> (Self, Sender<T>) {
        let slot = Arc::new(Mutex::new(Slot {
            waiter: None,
            reply: None,
            closed: false,
        }));
        let sender = Sender {
            slot: Arc::downgrade(&slot),
            reply: None,
        };
        (Self(slot), sender)
    }

    pub(super) async fn receive(self) -> Option<T> {
        poll_fn(|cx| {
            let mut slot = self.0.lock().expect("delivery slot");
            if slot.closed {
                Poll::Ready(slot.reply.take())
            } else {
                slot.waiter = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::{
        operations::{FileError, OpenResult},
        presentation::{Inspection, Presenter, SourcePage},
        window::Screen,
    };
    use std::task::{Context, Wake};

    fn files() -> Files {
        Files {
            inspect: |_| {
                Inspection::new(|_| {
                    Ok(SourcePage {
                        offset: 0,
                        more: false,
                        spans: Vec::new(),
                        editable: None,
                    })
                })
            },
            ..Files::native(&[])
        }
    }

    #[test]
    fn draft_signals_coalesce_before_mount_and_release_the_consumer() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Waiting(Weak<Mutex<Signal>>, AtomicUsize);
        impl Wake for Waiting {
            fn wake(self: Arc<Self>) {
                self.1.fetch_add(1, Ordering::Relaxed);
                let slot = self.0.upgrade().expect("consumer");
                assert!(slot.try_lock().expect("unlocked on wake").pending);
            }
        }
        let (mut signals, notify) = DraftSignals::pair();
        let weak = Arc::downgrade(&signals.0);
        let waiting = Arc::new(Waiting(weak.clone(), AtomicUsize::new(0)));
        let waker = Waker::from(waiting.clone());
        let mut cx = Context::from_waker(&waker);
        for _ in 0..100 {
            notify();
        }
        {
            let mut first = std::pin::pin!(signals.receive());
            assert!(first.as_mut().poll(&mut cx).is_pending());
            assert!(first.poll(&mut cx).is_ready());
        }
        {
            let mut next = std::pin::pin!(signals.receive());
            assert!(next.as_mut().poll(&mut cx).is_pending());
            assert_eq!(waiting.1.load(Ordering::Relaxed), 1);
            notify();
            notify();
            assert_eq!(waiting.1.load(Ordering::Relaxed), 2);
            assert!(next.poll(&mut cx).is_ready());
        }
        assert!(std::pin::pin!(signals.receive()).poll(&mut cx).is_pending());
        assert_eq!(waiting.1.load(Ordering::Relaxed), 2);
        drop(signals);
        notify();
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn draft_deadlines_use_one_earliest_timer_and_ignore_superseded_callbacks() {
        use crate::{DraftSchedule, DraftWake, Duration};
        let now = Instant::now();
        let early = now + Duration::from_millis(100);
        let later = now + Duration::from_secs(2);
        let mut schedule = DraftSchedule::default();
        schedule.record(Some(DraftWake::Keeper), now);
        assert!(schedule.retry.is_none());
        schedule.record(Some(DraftWake::RetryAt(later)), now);
        schedule.record(Some(DraftWake::Capacity), now);
        schedule.record(Some(DraftWake::Capacity), early);
        assert_eq!(schedule.retry, Some(now + Duration::from_secs(1)));
        schedule.record(Some(DraftWake::RetryAt(early)), now);
        schedule.finish_pass();
        let old = schedule.timer_id;
        assert_eq!(schedule.due, Some(early));
        assert!(!schedule.fire(old, now));
        schedule.finish_pass();
        assert!(!schedule.fire(old, later));
        assert!(!schedule.requested);
        assert!(schedule.fire(schedule.timer_id, early));
        assert!(schedule.requested);
        assert!(!schedule.fire(schedule.timer_id, later));
        assert!(schedule.advance(&mut WindowSessions::empty()).is_none());
        assert!(schedule.due.is_none() && schedule.capacity.is_none());
    }

    #[test]
    fn desktop_defaults_to_no_keeper_with_or_without_a_first_path() {
        let (_, mut untitled, pending) = crate::desktop_start(None);
        assert!(pending.is_none());
        assert_eq!(untitled.count(), 1);
        let first = untitled.active_id().expect("untitled");
        assert!(!untitled.has_draft_capture(first));
        let mut pass = untitled.draft_pass();
        assert!(untitled.refresh_draft(&mut pass).is_none());

        let (launch, read) = FileLaunch::prepare("first".into());
        let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
        drop(read);
        let pending = pending.expect("launch");
        assert!(matches!(
            sessions.fail_open(pending.flow.generation(), pending.path),
            OpenResult::Failed(..)
        ));
        let new = sessions.add(Screen::Example(Presenter::untitled()));
        assert!(!sessions.has_draft_capture(new));
        let mut pass = sessions.draft_pass();
        assert!(sessions.refresh_draft(&mut pass).is_none());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    mod recovery {
        use super::*;
        use std::{collections::HashSet, fs, sync::mpsc, time::Duration};

        const WAIT: Duration = Duration::from_secs(10);

        struct Folder {
            root: PathBuf,
            events: mpsc::Receiver<()>,
            signals: DraftSignals,
        }

        impl Folder {
            fn fixture(name: &str) -> (Self, impl FnOnce(Option<Screen>) -> WindowSessions) {
                let root = std::env::temp_dir()
                    .canonicalize()
                    .expect("temp")
                    .join(format!("pell-launch-{name}-{}", std::process::id()));
                fs::create_dir(&root).expect("fresh directory");
                let drafts = root.join("drafts");
                let (wake, events) = mpsc::channel();
                let (signals, notify) = DraftSignals::pair();
                (
                    Self {
                        root,
                        events,
                        signals,
                    },
                    move |screen| {
                        WindowSessions::with_test_keeper(screen, drafts, move || {
                            notify();
                            let _ = wake.send(());
                        })
                    },
                )
            }

            fn wait_for_drafts(&self, sessions: &mut WindowSessions) {
                let deadline = Instant::now() + WAIT;
                assert_ne!(sessions.count(), 0);
                loop {
                    let mut pass = sessions.draft_pass();
                    let mut complete = true;
                    let mut tabs: HashSet<_> = sessions.items().map(|(id, _)| id).collect();
                    while !tabs.is_empty() {
                        let status = sessions.refresh_draft(&mut pass).expect("tab");
                        assert!(tabs.remove(&status.open), "expected an unvisited tab");
                        let p = status.protection.expect("editable").expect("attached");
                        assert_eq!(p.failure, None);
                        complete &= p.draft.is_some()
                            && p.durable.is_some()
                            && !p.owed
                            && !p.pending
                            && !p.paused
                            && p.lag == 0;
                    }
                    assert!(sessions.refresh_draft(&mut pass).is_none());
                    if complete {
                        return;
                    }
                    self.events
                        .recv_timeout(
                            deadline
                                .checked_duration_since(Instant::now())
                                .expect("draft timeout"),
                        )
                        .expect("keeper notification");
                }
            }
        }

        impl Drop for Folder {
            fn drop(&mut self) {
                // The notification sender lives on the disk thread until shutdown.
                let deadline = Instant::now() + WAIT;
                let stopped = loop {
                    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                        break false;
                    };
                    if let Err(error) = self.events.recv_timeout(remaining) {
                        break error == mpsc::RecvTimeoutError::Disconnected;
                    }
                };
                if !stopped {
                    let path = self.root.display();
                    if std::thread::panicking() {
                        use std::io::Write;
                        let _ = writeln!(
                            std::io::stderr(),
                            "keeper shutdown timeout, retained {path}"
                        );
                        return;
                    }
                    panic!("keeper shutdown timeout, retained {path}");
                }
                let cleanup = fs::remove_dir_all(&self.root);
                if !std::thread::panicking() {
                    cleanup.expect("remove test directory");
                }
            }
        }

        fn edit(sessions: &mut WindowSessions) {
            let Some(Screen::Example(note)) = sessions.active_mut() else {
                panic!("expected editor")
            };
            note.insert_source(&note.source_input().expect("input"), None, "change")
                .expect("edit");
        }

        fn delivered(pending: Pending) -> OpenReply {
            let mut delivery = std::pin::pin!(pending.delivery.receive());
            let Poll::Ready(Some(reply)) = delivery
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("read already completed")
            };
            assert_eq!(reply.generation(), pending.flow.generation());
            reply
        }

        #[test]
        fn draft_activation_wakes_an_empty_window_and_preserves_a_close_check() {
            use pell_views::operations::{ClosePoll, CloseScope};
            let (mut folder, prepare) = Folder::fixture("activation");
            let mut sessions = prepare(None);
            sessions.check_draft_setting();
            folder.events.recv_timeout(WAIT).expect("setting read");
            let mut cx = Context::from_waker(Waker::noop());
            let mut signal = std::pin::pin!(folder.signals.receive());
            assert!(signal.as_mut().poll(&mut cx).is_pending());
            assert!(signal.poll(&mut cx).is_ready());

            let selected = sessions.add(Screen::Example(Presenter::untitled()));
            let check = sessions
                .begin_close_check(CloseScope::Tab, Instant::now())
                .expect("check");
            let mut schedule = crate::DraftSchedule::default();
            schedule.observe_close(&sessions);
            sessions.window_returned();
            sessions.check_draft_setting();
            schedule.request(false);
            assert_eq!(
                schedule.advance(&mut sessions).map(|s| s.open),
                Some(selected)
            );
            assert!(schedule.advance(&mut sessions).is_none());
            assert!(sessions.active().is_some());
            assert_eq!(sessions.items().count(), 1);
            assert_eq!(sessions.active_id(), Some(selected));
            assert!(sessions.draft_close_check() == Some(check));
            assert!(matches!(
                sessions.poll_close_check(check, check.deadline()),
                ClosePoll::Ready
            ));
            schedule.observe_close(&sessions);
            assert!(!schedule.requested, "Ready continues the same attempt");
            sessions.cancel_close();
            schedule.observe_close(&sessions);
            assert!(schedule.requested, "no Keeper wake needed for Cancel");
            assert_eq!(
                schedule.advance(&mut sessions).map(|s| s.open),
                Some(selected)
            );
        }

        #[test]
        fn draft_activation_preserves_write_backoff() {
            let (folder, prepare) = Folder::fixture("backoff");
            fs::write(folder.root.join("drafts"), "occupied").expect("block draft store");
            let mut sessions = prepare(Some(Screen::Example(Presenter::untitled())));
            edit(&mut sessions);
            // The raw callback sees admission, the first edit's setting check
            // and the failed write, before the receiver coalesces them.
            for _ in 0..3 {
                folder.events.recv_timeout(WAIT).expect("first edit");
            }
            let retry = |sessions: &mut WindowSessions| {
                let mut pass = sessions.draft_pass();
                sessions
                    .refresh_draft(&mut pass)
                    .expect("tab")
                    .protection
                    .expect("editable")
                    .expect("attached")
                    .retry_at
                    .expect("backoff")
            };
            let at = retry(&mut sessions);
            sessions.check_draft_setting();
            folder.events.recv_timeout(WAIT).expect("activation read");
            assert_eq!(retry(&mut sessions), at);
        }

        #[test]
        #[ignore = "fills process-wide document capacity, run this test alone"]
        fn parked_paste_retries_without_another_edit_or_keeper_wake() {
            use pell_views::window::recovery::DocumentResources;
            let resources = DocumentResources::start().expect("document pool");
            let (folder, prepare) = Folder::fixture("parked-paste");
            let note = || Screen::Example(Presenter::untitled());
            let mut sessions = prepare(Some(note()));
            let front = sessions.active_id().expect("first");
            edit(&mut sessions);
            let owner = sessions.add(note());
            edit(&mut sessions);
            folder.wait_for_drafts(&mut sessions);

            let mut schedule = crate::DraftSchedule::default();
            schedule.observe_edit(&mut sessions);
            let Some(Screen::Example(p)) = sessions.active_mut() else {
                panic!("editor")
            };
            let mut held = Vec::new();
            while let Ok(reader) = p.draft() {
                held.push(reader);
                assert!(held.len() <= 256, "bounded pool");
            }
            assert!(!held.is_empty());
            p.insert_source(&p.source_input().expect("input"), None, &"x".repeat(4097))
                .expect("paste");
            schedule.observe_edit(&mut sessions);
            assert!(schedule.requested);
            assert!(sessions.activate(front));
            schedule.observe_edit(&mut sessions);

            // Deliver no callbacks. Only the edit, then the capacity timer,
            // may request another pass. Disposal returns the slots asynchronously.
            let pass = |schedule: &mut crate::DraftSchedule, sessions: &mut WindowSessions| {
                assert!(schedule.requested);
                let tabs = [(); 2].map(|_| schedule.advance(sessions).expect("tab"));
                assert!(schedule.advance(sessions).is_none());
                tabs.into_iter().find(|s| s.open == owner).expect("parked")
            };
            let blocked = pass(&mut schedule, &mut sessions);
            assert_eq!(blocked.wake, Some(crate::DraftWake::Capacity));
            drop(held);
            let limit = Instant::now() + WAIT;
            loop {
                let due = schedule.due.expect("capacity retry");
                assert!(schedule.fire(schedule.timer_id, due));
                let status = pass(&mut schedule, &mut sessions);
                if status.wake != Some(crate::DraftWake::Capacity) {
                    let p = status.protection.expect("editable").expect("attached");
                    assert!(p.pending || (!p.owed && p.lag == 0));
                    break;
                }
                assert!(Instant::now() < limit, "capacity never returned");
                std::thread::yield_now();
            }
            folder.wait_for_drafts(&mut sessions);
            assert_eq!(sessions.active_id(), Some(front));
            drop(sessions);
            resources.shutdown().expect("drain");
        }

        #[test]
        fn returning_original_retires_the_clean_draft_without_a_keeper_wake() {
            let (folder, prepare) = Folder::fixture("returning-original");
            let original = folder.root.join("note.txt");
            let away = folder.root.join("away.txt");
            fs::write(&original, "original").expect("file");
            let files = Files::native(&[]);
            let mut sessions = prepare(Some(files.open(original.clone()).expect("open").into()));
            edit(&mut sessions);
            folder.wait_for_drafts(&mut sessions);
            let recheck = |sessions: &mut WindowSessions| {
                sessions.window_returned();
                let work = sessions.start_recheck().expect("comparison");
                assert!(sessions.finish_recheck(work.execute(files)));
            };
            fs::rename(&original, &away).expect("move aside");
            recheck(&mut sessions);
            let Some(Screen::Example(p)) = sessions.active_mut() else {
                panic!("editor")
            };
            p.source_command(
                &p.source_input().expect("source"),
                pell_views::presentation::SourceCommand::Undo,
            )
            .expect("undo to baseline");
            folder.wait_for_drafts(&mut sessions);
            let mut schedule = crate::DraftSchedule::default();
            schedule.observe_edit(&mut sessions);
            fs::rename(&away, &original).expect("restore original");
            recheck(&mut sessions);
            schedule.observe_edit(&mut sessions);
            assert!(!schedule.requested, "the revision did not change");
            schedule.request(false);
            let tab = schedule.advance(&mut sessions).expect("clean tab");
            let p = tab.protection.expect("editable").expect("attached");
            assert!(p.draft.is_none() && !p.owed && !p.pending);
            assert!(schedule.advance(&mut sessions).is_none());
        }

        #[test]
        fn draft_pass_finishes_through_bursts_and_restarts_after_reorder_and_add() {
            let (_folder, prepare) = Folder::fixture("passes");
            let note = || Screen::Example(Presenter::untitled());
            let mut sessions = prepare(Some(note()));
            let first = sessions.active_id().expect("first");
            let parked = sessions.add_background(note());
            let mut schedule = crate::DraftSchedule::default();
            schedule.observe_edit(&mut sessions);
            schedule.request(true);
            assert_eq!(schedule.advance(&mut sessions).map(|s| s.open), Some(first));
            schedule.observe_edit(&mut sessions);
            assert!(!schedule.requested);
            edit(&mut sessions);
            schedule.observe_edit(&mut sessions);
            assert!(schedule.requested && schedule.pass.is_some());
            for _ in 0..100 {
                schedule.request(false);
            }
            assert_eq!(
                schedule.advance(&mut sessions).map(|s| s.open),
                Some(parked)
            );
            assert!(schedule.advance(&mut sessions).is_none());
            assert!(schedule.requested);
            assert_eq!(
                schedule.advance(&mut sessions).map(|s| s.open),
                Some(parked)
            );
            assert!(!schedule.requested);
            assert!(sessions.move_tab(first, parked));
            schedule.request(true);
            assert_eq!(
                schedule.advance(&mut sessions).map(|s| s.open),
                Some(parked)
            );
            let third = sessions.add_background(note());
            schedule.request(true);
            let mut visited = HashSet::new();
            for _ in 0..3 {
                assert!(visited.insert(schedule.advance(&mut sessions).expect("one tab").open));
            }
            assert!(schedule.advance(&mut sessions).is_none());
            assert_eq!(visited, HashSet::from([first, parked, third]));
            assert!(!schedule.requested);
            assert_eq!(sessions.active_id(), Some(first));

            let replacement = sessions.replace_active(note());
            schedule.request(true);
            assert_ne!(
                schedule.advance(&mut sessions).expect("live tab").open,
                first
            );
            crate::close::checked_close(&mut sessions, pell_views::operations::CloseScope::Tab);
            assert!(
                matches!(sessions.finish_close(), pell_views::CloseStep::Removed(id) if id == replacement)
            );
            schedule.request(true);
            let remaining: HashSet<_> = (0..2)
                .map(|_| schedule.advance(&mut sessions).expect("remaining tab").open)
                .collect();
            assert_eq!(remaining, HashSet::from([parked, third]));
            assert!(schedule.advance(&mut sessions).is_none());
        }

        #[test]
        fn untitled_start_protects_the_first_edit() {
            let (folder, prepare) = Folder::fixture("untitled");
            let (_, mut sessions, pending) =
                crate::desktop_start_with(None, |screen| prepare(Some(screen)));
            assert!(pending.is_none());
            let untitled = sessions.active_id().expect("untitled");
            assert!(sessions.has_draft_capture(untitled));
            edit(&mut sessions);
            folder.wait_for_drafts(&mut sessions);
        }

        #[test]
        fn first_and_background_opens_share_draft_progress() {
            let (folder, prepare) = Folder::fixture("opened");
            let first = folder.root.join("first.txt");
            let later = folder.root.join("later.txt");
            fs::write(&first, "first").expect("first file");
            fs::write(&later, "later").expect("later file");
            let (launch, read) = FileLaunch::prepare_with(first, || prepare(None));
            read(Files::native(&[]));
            let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
            let OpenResult::Opened(opened, true) =
                sessions.finish_open(delivered(pending.expect("launch")))
            else {
                panic!("first open")
            };
            let first = sessions.add(opened.into());
            assert!(sessions.has_draft_capture(first));
            assert!(sessions.queue_system_open(later));
            let work = sessions.start_system_open().expect("later read");
            edit(&mut sessions);
            sessions.yield_focus();
            assert!(
                sessions
                    .stage_system_reply(work.execute(Files::native(&[])))
                    .is_none()
            );
            let Some((_, OpenResult::Opened(opened, false))) = sessions.next_system_result() else {
                panic!("background open")
            };
            let later = sessions.add_background(opened.into());
            assert!(sessions.has_draft_capture(later));
            assert_eq!(sessions.active_id(), Some(first));
            assert!(sessions.activate(later));
            edit(&mut sessions);
            assert!(sessions.activate(first));
            folder.wait_for_drafts(&mut sessions);
            assert_eq!(sessions.active_id(), Some(first));
        }

        #[test]
        fn failed_or_cancelled_launch_keeps_recovery_for_new() {
            for cancel in [false, true] {
                let (folder, prepare) = Folder::fixture(if cancel { "cancel" } else { "missing" });
                let path = folder.root.join("note.txt");
                if cancel {
                    fs::write(&path, "late").expect("file");
                }
                let (launch, read) = FileLaunch::prepare_with(path, || prepare(None));
                let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
                let pending = pending.expect("launch");
                if cancel {
                    assert!(sessions.cancel_open(pending.flow.generation()));
                }
                read(Files::native(&[]));
                let result = sessions.finish_open(delivered(pending));
                if cancel {
                    assert!(matches!(result, OpenResult::Ignore));
                } else {
                    assert!(matches!(result, OpenResult::Failed(..)));
                }
                assert!(sessions.active().is_none());
                let new = sessions.add(Screen::Example(Presenter::untitled()));
                assert!(sessions.has_draft_capture(new));
                edit(&mut sessions);
                folder.wait_for_drafts(&mut sessions);
            }
        }
    }

    #[test]
    fn new_during_launch_keeps_the_first_generation_ahead_through_retry() {
        let (launch, read) = FileLaunch::prepare("first".into());
        let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
        assert!(sessions.queue_system_open("second".into()));
        let second = sessions.start_system_open().expect("second");
        sessions.add(Screen::Example(Presenter::untitled()));
        assert!(
            sessions
                .stage_system_reply(second.execute(files()))
                .is_none()
        );
        assert!(sessions.next_system_result().is_none());
        // A picker can still install another binding before the early read.
        let other = files().open("picker".into()).expect("picker");
        sessions.add(other.into());
        read(files());
        let reply = gpui::block_on(pending.expect("launch").delivery.receive()).expect("first");
        let OpenResult::Retry(work) = sessions.finish_open(reply) else {
            panic!("recheck")
        };
        assert!(sessions.next_system_result().is_none());
        let OpenResult::Opened(first, false) = sessions.finish_open(work.execute(files())) else {
            panic!("first in background")
        };
        sessions.add_background(first.into());
        let (_, OpenResult::Retry(work)) = sessions.next_system_result().expect("second released")
        else {
            panic!("second recheck")
        };
        assert!(sessions.stage_system_reply(work.execute(files())).is_none());
        assert!(matches!(
            sessions.next_system_result(),
            Some((_, OpenResult::Opened(_, false)))
        ));
    }

    #[test]
    fn closing_abandons_the_first_generation_even_if_its_worker_is_still_out() {
        let (launch, read) = FileLaunch::prepare("first".into());
        let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
        crate::close::checked_close(&mut sessions, pell_views::operations::CloseScope::Window);
        sessions.cancel_close();
        assert!(sessions.queue_system_open("later".into()));
        let first = sessions
            .start_system_open()
            .expect("restored launch")
            .execute(files());
        let later = sessions
            .start_system_open()
            .expect("later arrival")
            .execute(files());
        assert_eq!(first.path(), std::path::Path::new("first"));
        assert_eq!(later.path(), std::path::Path::new("later"));
        let first_id = first.generation();
        let later_id = later.generation();
        assert!(sessions.stage_system_reply(later).is_none());
        assert!(sessions.next_system_result().is_none());
        assert!(sessions.stage_system_reply(first).is_none());
        assert!(matches!(
            sessions.next_system_result(),
            Some((id, OpenResult::Opened(_, false))) if id == first_id
        ));
        assert!(matches!(
            sessions.next_system_result(),
            Some((id, OpenResult::Opened(_, true))) if id == later_id
        ));
        read(files());
        let late = gpui::block_on(pending.expect("launch").delivery.receive()).expect("late");
        assert_ne!(late.generation(), first_id);
        assert!(matches!(sessions.finish_open(late), OpenResult::Ignore));
        assert!(sessions.next_system_result().is_none());
        assert!(sessions.start_system_open().is_none());
    }

    #[test]
    fn reply_before_window_keeps_the_original_reservation() {
        let (launch, read) = FileLaunch::prepare("note".into());
        std::thread::spawn(move || read(files()))
            .join()
            .expect("read");
        let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
        let pending = pending.expect("launch");
        let reply = gpui::block_on(pending.delivery.receive()).expect("reply");
        assert_eq!(pending.flow.generation(), reply.generation());
        assert!(matches!(
            sessions.finish_open(reply),
            OpenResult::Opened(_, true)
        ));
        assert!(!sessions.opening());
    }

    #[test]
    fn delivery_wakes_outside_the_lock_and_skips_abandoned_work() {
        struct Signal(Weak<Mutex<Slot<u8>>>);
        impl Wake for Signal {
            fn wake(self: Arc<Self>) {
                let slot = self.0.upgrade().expect("receiver");
                assert!(slot.try_lock().expect("unlocked before wake").closed);
            }
        }
        let (delivery, sender) = Delivery::pair();
        let waker = Waker::from(Arc::new(Signal(Arc::downgrade(&delivery.0))));
        let mut cx = Context::from_waker(&waker);
        let mut reply = std::pin::pin!(delivery.receive());
        assert!(reply.as_mut().poll(&mut cx).is_pending());
        sender.run(|| 7);
        assert_eq!(reply.poll(&mut cx), Poll::Ready(Some(7)));

        let (delivery, sender) = Delivery::<u8>::pair();
        drop(delivery);
        sender.run(|| panic!("window gone"));
        let (delivery, sender) = Delivery::<u8>::pair();
        drop(sender);
        assert_eq!(gpui::block_on(delivery.receive()), None);
    }

    #[test]
    fn waiting_window_wakes_for_a_late_reply_or_lost_worker() {
        struct Signal(std::sync::atomic::AtomicBool);
        impl Wake for Signal {
            fn wake(self: Arc<Self>) {
                self.0.store(true, std::sync::atomic::Ordering::Release);
            }
        }

        for lost in [false, true] {
            let (launch, read) = FileLaunch::prepare("note".into());
            let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
            let pending = pending.expect("launch");
            let signal = Arc::new(Signal(Default::default()));
            let waker = Waker::from(signal.clone());
            let mut cx = Context::from_waker(&waker);
            let mut delivery = std::pin::pin!(pending.delivery.receive());
            assert!(delivery.as_mut().poll(&mut cx).is_pending());
            if lost {
                drop(read);
            } else {
                read(files());
            }
            assert!(signal.0.load(std::sync::atomic::Ordering::Acquire));
            let Poll::Ready(reply) = delivery.poll(&mut cx) else {
                panic!("missing wake")
            };
            if lost {
                assert!(reply.is_none());
                let result = sessions.fail_open(pending.flow.generation(), pending.path);
                assert!(
                    matches!(result, OpenResult::Failed(path, FileError::Read) if path == std::path::Path::new("note"))
                );
            } else {
                assert!(matches!(
                    sessions.finish_open(reply.expect("reply")),
                    OpenResult::Opened(_, true)
                ));
            }
            assert!(!sessions.opening());
        }
    }

    #[test]
    fn window_failure_drops_the_receiver_without_waiting_for_a_read() {
        let (launch, read) = FileLaunch::prepare("note".into());
        let slot = Arc::downgrade(&launch.pending.delivery.0);
        drop(launch);
        assert!(slot.upgrade().is_none());
        read(Files {
            inspect: |_| panic!("window already gone"),
            ..files()
        });
    }
}
