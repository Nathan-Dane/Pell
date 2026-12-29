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
        let started = Instant::now();
        let mut sessions = WindowSessions::empty();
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
        presentation::{Inspection, SourcePage},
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
    fn new_during_launch_keeps_the_first_generation_ahead_through_retry() {
        use pell_views::{presentation::Presenter, window::Screen};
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
