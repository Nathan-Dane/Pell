//! One guarded desktop window. Only its removal can authorize termination.
use gpui::{Context, Render, Window};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CloseOrigin {
    Window,
    Quit,
}

#[derive(Clone, Copy)]
pub enum CloseProgress<C> {
    Dismissed,
    Checking(C),
    Stopped,
}

pub trait QuitHost: Render + Sized + 'static {
    type Check: Copy + 'static;
    const SESSION_BUSY: &'static str;
    const SESSION_INSTALL_FAILED: fn(&mut Self);
    fn query_session_end(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str>;
    fn session_continues(&mut self, cx: &mut Context<Self>);
    fn poll_quit(&mut self, check: Self::Check, cx: &mut Context<Self>) -> bool;
    fn stop_quit(&mut self, check: Self::Check, cx: &mut Context<Self>);
    fn abort_quit(&mut self, cx: &mut Context<Self>);
}

pub(super) type Request<V> =
    fn(&mut V, &mut Window, &mut Context<V>, CloseOrigin) -> CloseProgress<<V as QuitHost>::Check>;

#[cfg(any(target_os = "macos", windows, test))]
pub(super) mod host {
    // GPUI takes both the window and its entity out of their stores during
    // update. Return normally to GPUI even if the host or cleanup panics.
    pub fn with_host<H, C, T>(
        host: &mut H,
        cx: &mut C,
        run: impl FnOnce(&mut H, &mut C) -> T,
        abort: fn(&mut H, &mut C),
    ) -> Option<T> {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        match catch_unwind(AssertUnwindSafe(|| run(host, cx))) {
            Ok(result) => Some(result),
            Err(_) => {
                let _ = catch_unwind(AssertUnwindSafe(|| abort(host, cx)));
                None
            }
        }
    }

    pub fn borrowed(error: &str) -> bool {
        error.starts_with("RefCell already borrowed:")
    }
}

#[cfg(any(target_os = "macos", test))]
mod state {
    use super::CloseProgress;
    use std::time::{Duration, Instant};

    // The task owns its ticket. Cancelling it releases the queue even
    // when it is waiting for GPUI to return the window.
    #[derive(Default)]
    pub struct CloseQueue(std::cell::RefCell<std::rc::Weak<Instant>>);

    impl CloseQueue {
        pub fn enqueue(&self) -> Option<std::rc::Rc<Instant>> {
            let mut slot = self.0.borrow_mut();
            let now = Instant::now();
            if slot.upgrade().is_some_and(|deadline| now < *deadline) {
                return None;
            }
            let ticket = std::rc::Rc::new(now + limit());
            *slot = std::rc::Rc::downgrade(&ticket);
            Some(ticket)
        }

        pub fn current(&self, ticket: &std::rc::Rc<Instant>, now: Instant) -> bool {
            now < **ticket
                && self
                    .0
                    .borrow()
                    .upgrade()
                    .is_some_and(|active| std::rc::Rc::ptr_eq(&active, ticket))
        }

        pub fn clear(&self) {
            self.0.take();
        }
    }

    pub fn limit() -> Duration {
        Duration::from_millis(2500)
    }

    // After No, ordinary close is available again, but its last-window
    // quit must wait until AppKit can accept a new request.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Phase {
        Idle,
        Checking,
        Refused,
    }

    impl Phase {
        pub fn allows_close(self) -> bool {
            self != Self::Checking
        }

        pub fn defers_quit(self) -> bool {
            self != Self::Idle
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Action<C> {
        ConfirmRemoval,
        Begin,
        Poll(C),
        Stop(Option<C>),
    }

    pub enum Update<C> {
        Busy,
        Removed,
        Failed,
        Live(CloseProgress<C>),
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Reply {
        Wait,
        Yes,
        No,
    }

    #[derive(Clone, Copy)]
    pub struct Attempt<C> {
        deadline: Instant,
        calls: u8,
        check: Option<C>,
    }

    impl<C: Copy> Attempt<C> {
        pub fn new(now: Instant) -> Self {
            Self {
                deadline: now + limit(),
                calls: 0,
                check: None,
            }
        }

        // A busy app consumes neither a dismissal nor the deadline stop.
        // Removal can run the observer inside update. Confirm it on the next
        // tick, after the enclosing GPUI update has unwound.
        pub fn tick(
            slot: &std::cell::Cell<Option<Self>>,
            now: Instant,
            gone: impl Fn() -> bool,
            update: impl FnOnce(Action<C>) -> Update<C>,
        ) -> Reply {
            let Some(mut current) = slot.take() else {
                return Reply::Wait;
            };
            let action = if gone() {
                Action::ConfirmRemoval
            } else if now >= current.deadline {
                Action::Stop(current.check)
            } else if let Some(check) = current.check {
                Action::Poll(check)
            } else {
                Action::Begin
            };
            match update(action) {
                Update::Busy => {}
                Update::Removed if matches!(action, Action::ConfirmRemoval) => {
                    return Reply::Yes;
                }
                Update::Live(_) if gone() && !matches!(action, Action::ConfirmRemoval) => {}
                Update::Live(CloseProgress::Dismissed)
                    if matches!(action, Action::Begin) && current.calls < 2 =>
                {
                    current.calls += 1;
                }
                Update::Live(CloseProgress::Checking(check))
                    if matches!(action, Action::Begin | Action::Poll(_)) =>
                {
                    current.check = Some(check);
                }
                _ => return Reply::No,
            }
            slot.set(Some(current));
            Reply::Wait
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) mod mac {
    use super::{CloseOrigin, CloseProgress, QuitHost, Request, host::*, state::*};
    use gpui::{AsyncApp, WindowHandle};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Instant,
    };

    type LastWindowQuit = fn(&mut gpui::App);

    struct Guard {
        start: Box<dyn Fn()>,
        tick: Box<dyn Fn() -> Reply>,
        close: Box<dyn Fn(Rc<Instant>)>,
        queue: CloseQueue,
        last_window: Cell<Option<LastWindowQuit>>,
        app: AsyncApp,
    }

    thread_local! {
        static GUARD: RefCell<Option<Rc<Guard>>> = const { RefCell::new(None) };
        static GONE: Cell<bool> = const { Cell::new(false) };
        #[cfg(feature = "native-checks")]
        static UPDATE_DEPTH: Cell<u32> = const { Cell::new(0) };
        static PHASE: Cell<Phase> = const { Cell::new(Phase::Idle) };
    }

    #[cfg(feature = "native-checks")]
    struct UpdateDepth;
    #[cfg(feature = "native-checks")]
    impl Drop for UpdateDepth {
        fn drop(&mut self) {
            UPDATE_DEPTH.set(UPDATE_DEPTH.get() - 1);
        }
    }

    #[cfg(feature = "native-checks")]
    pub fn send_test_quit() -> bool {
        extern "C" fn depth() -> u32 {
            UPDATE_DEPTH.get()
        }
        pell_appkit::send_test_quit(depth)
    }

    // Host unwinds are caught while the entity is leased. An unwind from
    // GPUI itself may already have lost the window. Never continue in that state.
    fn update_or_abort<T>(run: impl FnOnce() -> T) -> T {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or_else(|_| {
            eprintln!("GPUI failed while updating the guarded window");
            std::process::abort()
        })
    }

    pub fn register<V: QuitHost>(handle: WindowHandle<V>, app: AsyncApp, request: Request<V>) {
        let attempt = Rc::new(Cell::new(None));
        let start = attempt.clone();
        let fallback = app.clone();
        let ui = app.clone();
        let guard = Guard {
            app,
            start: Box::new(move || start.set(Some(Attempt::new(Instant::now())))),
            queue: CloseQueue::default(),
            last_window: Cell::new(None),
            close: Box::new(move |ticket| {
                fallback
                    .spawn(async move |cx| {
                        loop {
                            let Some(guard) = guard() else { return };
                            if !PHASE.get().allows_close()
                                || GONE.get()
                                || !guard.queue.current(&ticket, Instant::now())
                            {
                                return;
                            }
                            let result = update_or_abort(|| {
                                handle.update(cx, |host, window, cx| {
                                    with_host(
                                        host,
                                        cx,
                                        |host, cx| request(host, window, cx, CloseOrigin::Window),
                                        V::abort_quit,
                                    )
                                })
                            });
                            let Err(error) = result else { return };
                            if !borrowed(&error.to_string()) {
                                return;
                            }
                            drop(guard);
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(20))
                                .await;
                        }
                    })
                    .detach();
            }),
            tick: Box::new(move || {
                Attempt::tick(
                    &attempt,
                    Instant::now(),
                    || GONE.get(),
                    |action| {
                        #[cfg(feature = "native-checks")]
                        UPDATE_DEPTH.set(UPDATE_DEPTH.get() + 1);
                        #[cfg(feature = "native-checks")]
                        let depth = UpdateDepth;
                        let result = update_or_abort(|| {
                            handle.update(&mut ui.clone(), |host, window, cx| {
                                with_host(
                                    host,
                                    cx,
                                    |host, cx| match action {
                                        Action::Begin => {
                                            request(host, window, cx, CloseOrigin::Quit)
                                        }
                                        Action::Poll(check) if host.poll_quit(check, cx) => {
                                            CloseProgress::Checking(check)
                                        }
                                        Action::Stop(Some(check)) => {
                                            host.stop_quit(check, cx);
                                            CloseProgress::Stopped
                                        }
                                        _ => CloseProgress::Stopped,
                                    },
                                    V::abort_quit,
                                )
                            })
                        });
                        #[cfg(feature = "native-checks")]
                        drop(depth);
                        match result {
                            Ok(Some(progress)) => Update::Live(progress),
                            Ok(None) => Update::Failed,
                            // GPUI 0.3.0 has a private AppBorrowError. A missing
                            // window is reported only after try_borrow_mut succeeds.
                            Err(error) if error.to_string() == "window not found" => {
                                Update::Removed
                            }
                            Err(error) if borrowed(&error.to_string()) => Update::Busy,
                            Err(_) => Update::Failed,
                        }
                    },
                )
            }),
        };
        GONE.set(false);
        GUARD.set(Some(Rc::new(guard)));
    }

    pub fn closed(quit: LastWindowQuit) -> bool {
        GONE.set(true);
        if PHASE.get().defers_quit()
            && let Some(guard) = guard()
        {
            #[cfg(feature = "native-checks")]
            eprintln!("Deferring last-window quit in {:?}", PHASE.get());
            guard.last_window.set(Some(quit));
            return true;
        }
        GUARD.take();
        false
    }

    fn guard() -> Option<Rc<Guard>> {
        GUARD.with_borrow(Clone::clone)
    }

    extern "C" fn window_close(panel: bool) -> bool {
        std::panic::catch_unwind(|| {
            // Normal desktop windows use GPUIWindow. A panel cannot own
            // this single-window guard, even when its parent is guarded.
            if panel {
                return false;
            }
            let Some(guard) = guard() else { return false };
            if !GONE.get()
                && let Some(ticket) = guard.queue.enqueue()
            {
                (guard.close)(ticket);
            }
            true
        })
        .unwrap_or(true)
    }

    extern "C" fn start() -> i32 {
        std::panic::catch_unwind(|| {
            let Some(guard) = guard() else { return 0 };
            guard.queue.clear();
            (guard.start)();
            PHASE.set(Phase::Checking);
            1
        })
        .unwrap_or(-1)
    }

    extern "C" fn fallback() {
        let _ = std::panic::catch_unwind(|| {
            PHASE.set(Phase::Idle);
            window_close(false);
        });
    }

    extern "C" fn tick() -> i32 {
        std::panic::catch_unwind(|| {
            let guard = guard();
            let result = guard.as_ref().map_or(Reply::No, |guard| (guard.tick)());
            if result == Reply::Wait {
                return 0;
            }
            if let Some(guard) = guard {
                guard.queue.clear();
            }
            if result == Reply::Yes {
                PHASE.set(Phase::Idle);
                GUARD.take();
                return 1;
            }
            PHASE.set(Phase::Refused);
            -1
        })
        .unwrap_or_else(|_| {
            PHASE.set(Phase::Refused);
            -1
        })
    }

    extern "C" fn released() {
        let _ = std::panic::catch_unwind(|| {
            if PHASE.get() != Phase::Refused {
                return;
            }
            PHASE.set(Phase::Idle);
            let Some(guard) = guard() else { return };
            if GONE.get() {
                GUARD.take();
            }
            // Do not clear the close queue here. A new ticket may have
            // arrived between the refusal and the default-mode callback.
            let quit = guard.last_window.take();
            guard
                .app
                .spawn(async move |cx| {
                    cx.update(|cx| {
                        if let Some(quit) = quit {
                            if cx.windows().is_empty() {
                                #[cfg(feature = "native-checks")]
                                eprintln!("Running deferred last-window quit");
                                quit(cx);
                            }
                        } else {
                            cx.activate(true);
                        }
                    })
                })
                .detach();
        });
    }

    pub fn install() {
        if let Err(error) = pell_appkit::install_quit(start, tick, fallback, window_close, released)
        {
            eprintln!("Could not install the macOS quit guard: {error:?}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CloseProgress::*, host::*, state::Action::*, state::Reply::*, state::Update::*, state::*,
    };
    use std::{cell::Cell, time::Instant};

    #[test]
    fn refusal_allows_window_close_but_defers_last_window_quit_until_release() {
        assert!(!Phase::Checking.allows_close());
        assert!(Phase::Checking.defers_quit());
        assert!(Phase::Refused.allows_close());
        assert!(Phase::Refused.defers_quit());
        assert!(Phase::Idle.allows_close());
        assert!(!Phase::Idle.defers_quit());
    }

    struct Fake {
        slot: Cell<Option<Attempt<u32>>>,
        now: Instant,
        gone: Cell<bool>,
        actions: Vec<Action<u32>>,
    }

    impl Fake {
        fn new() -> Self {
            let now = Instant::now();
            Self {
                slot: Cell::new(Some(Attempt::new(now))),
                now,
                gone: Cell::new(false),
                actions: Vec::new(),
            }
        }

        fn tick(&mut self, result: Update<u32>) -> Reply {
            Attempt::tick(
                &self.slot,
                self.now,
                || self.gone.get(),
                |action| {
                    self.actions.push(action);
                    result
                },
            )
        }
    }

    #[test]
    fn edited_quit_asks_once_and_a_second_quit_can_ask_again() {
        let mut host = Fake::new();
        assert_eq!(host.tick(Live(Stopped)), No);
        assert_eq!(host.tick(Removed), Wait);
        host.slot.set(Some(Attempt::new(host.now)));
        assert_eq!(host.tick(Live(Stopped)), No);
        assert_eq!(host.actions, [Begin, Begin]);
    }

    #[test]
    fn adopted_tab_check_ends_without_another_window_close() {
        let mut host = Fake::new();
        assert_eq!(host.tick(Live(Checking(9))), Wait);
        assert_eq!(host.tick(Live(Stopped)), No);
        assert_eq!(host.actions, [Begin, Poll(9)]);
        assert!(host.slot.get().is_none());
    }

    #[test]
    fn settings_and_menu_retry_at_most_three_times() {
        let mut host = Fake::new();
        assert_eq!(host.tick(Busy), Wait);
        assert_eq!(host.tick(Live(Dismissed)), Wait);
        assert_eq!(host.tick(Live(Dismissed)), Wait);
        assert_eq!(host.tick(Live(Dismissed)), No);
        assert!(host.slot.get().is_none());
    }

    #[test]
    fn dismiss_then_check_cannot_restart_after_cancel_or_adopt_a_new_check() {
        let mut host = Fake::new();
        assert_eq!(host.tick(Live(Dismissed)), Wait);
        assert_eq!(host.tick(Live(Checking(7))), Wait);
        assert_eq!(host.tick(Live(Checking(7))), Wait);
        assert_eq!(host.tick(Live(Stopped)), No);
        assert_eq!(host.actions, [Begin, Begin, Poll(7), Poll(7)]);
        host.slot.set(Some(Attempt::new(host.now)));
        assert_eq!(host.tick(Live(Checking(8))), Wait);
        assert_eq!(host.tick(Live(Stopped)), No);
        assert_eq!(host.actions.last(), Some(&Poll(8)));
    }

    #[test]
    fn timeout_waits_for_a_successful_stop_of_its_own_check() {
        for check in [None, Some(12)] {
            let mut host = Fake::new();
            if let Some(id) = check {
                assert_eq!(host.tick(Live(Checking(id))), Wait);
            }
            host.now += limit();
            assert_eq!(host.tick(Busy), Wait);
            assert_eq!(host.tick(Live(Stopped)), No);
            assert!(host.actions.ends_with(&[Stop(check), Stop(check)]));
            assert!(host.slot.get().is_none());
        }
    }

    #[test]
    fn only_observed_removal_with_a_free_app_can_reply_yes() {
        for before in [true, false] {
            let mut host = Fake::new();
            if !before {
                let reply = Attempt::tick(
                    &host.slot,
                    host.now,
                    || host.gone.get(),
                    |_| {
                        host.gone.set(true);
                        Live(Stopped)
                    },
                );
                assert_eq!(reply, Wait);
            }
            host.gone.set(true);
            host.now += limit();
            assert_eq!(host.tick(Busy), Wait);
            assert_eq!(host.tick(Removed), Yes);
            assert_eq!(host.actions, [ConfirmRemoval, ConfirmRemoval]);
            assert_eq!(host.tick(Removed), Wait);
        }
    }

    #[test]
    fn panicking_begin_returns_the_host_and_retires_its_check_before_no() {
        let mut attempt = Fake::new();
        // Like GPUI, take the entity before calling the host and only put it
        // back on normal return. Catching at the tick boundary is too late.
        let mut entity = Some(None::<u32>);
        let mut repainted = false;
        let reply = Attempt::tick(
            &attempt.slot,
            attempt.now,
            || false,
            |_| {
                let mut checking = entity.take().expect("host");
                let result = with_host(
                    &mut checking,
                    &mut repainted,
                    |check, _| {
                        *check = Some(7);
                        panic!("after starting a read");
                    },
                    |check, repaint| {
                        *check = None;
                        *repaint = true;
                    },
                );
                entity = Some(checking);
                result.map_or(Failed, Live)
            },
        );
        assert_eq!(reply, No);
        assert_eq!(entity, Some(None));
        assert!(repainted);
        assert_eq!(attempt.tick(Removed), Wait);
    }

    #[test]
    fn failed_removal_confirmation_replies_no_once() {
        let mut host = Fake::new();
        host.gone.set(true);
        assert_eq!(host.tick(Failed), No);
        assert_eq!(host.tick(Removed), Wait);
        assert_eq!(host.actions, [ConfirmRemoval]);
    }

    #[test]
    fn stopped_and_failed_updates_cannot_authorize_quit() {
        // The host gives the same answer for a question, comparison, file
        // work, composition, a submitted cell and a preference write.
        for result in [Live(Stopped), Removed, Failed] {
            let mut host = Fake::new();
            assert_eq!(host.tick(result), No);
            assert!(host.slot.get().is_none());
        }
    }

    #[test]
    fn nested_close_is_coalesced_and_a_stale_task_cannot_consume_a_new_request() {
        let queue = CloseQueue::default();
        let stale = queue.enqueue().expect("first");
        assert!(queue.enqueue().is_none());
        queue.clear();
        let current = queue.enqueue().expect("new request");
        assert!(!queue.current(&stale, Instant::now()));
        assert!(queue.current(&current, Instant::now()));
        assert!(!CloseQueue::default().current(&current, Instant::now()));
    }

    #[test]
    fn borrowed_close_retries_only_with_a_live_ticket() {
        let queue = CloseQueue::default();
        let ticket = queue.enqueue().expect("queued");
        assert!(borrowed(
            "RefCell already borrowed: attempted mutable App borrow"
        ));
        assert!(!borrowed("window not found"));
        assert!(queue.current(&ticket, Instant::now()));
        assert!(queue.enqueue().is_none());
        assert!(!queue.current(&ticket, *ticket));
        drop(ticket);
        assert!(
            queue.enqueue().is_some(),
            "cancelled task released its ticket"
        );
    }

    #[test]
    #[should_panic(expected = "GPUI unwind")]
    fn outer_update_panic_is_not_a_normal_refusal() {
        let host = Fake::new();
        Attempt::tick(&host.slot, host.now, || false, |_| panic!("GPUI unwind"));
    }
}
