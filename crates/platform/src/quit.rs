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
    fn poll_quit(&mut self, check: Self::Check, cx: &mut Context<Self>) -> bool;
    fn stop_quit(&mut self, check: Self::Check, cx: &mut Context<Self>);
    fn abort_quit(&mut self);
}

pub(super) type Request<V> =
    fn(&mut V, &mut Window, &mut Context<V>, CloseOrigin) -> CloseProgress<<V as QuitHost>::Check>;

#[cfg(any(target_os = "macos", test))]
mod state {
    use super::CloseProgress;
    use std::time::{Duration, Instant};

    // GPUI takes both the window and its entity out of their stores during
    // update. Return normally to GPUI even if the host or cleanup panics.
    pub fn with_host<H, T>(
        host: &mut H,
        run: impl FnOnce(&mut H) -> T,
        abort: fn(&mut H),
    ) -> Option<T> {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        match catch_unwind(AssertUnwindSafe(|| run(host))) {
            Ok(result) => Some(result),
            Err(_) => {
                let _ = catch_unwind(AssertUnwindSafe(|| abort(host)));
                None
            }
        }
    }

    pub fn limit() -> Duration {
        Duration::from_millis(2500)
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
            use std::panic::{AssertUnwindSafe, catch_unwind};
            match catch_unwind(AssertUnwindSafe(|| update(action))) {
                Ok(Update::Busy) => {}
                Ok(Update::Removed) if matches!(action, Action::ConfirmRemoval) => {
                    return Reply::Yes;
                }
                Ok(Update::Live(_)) if gone() && !matches!(action, Action::ConfirmRemoval) => {}
                Ok(Update::Live(CloseProgress::Dismissed))
                    if matches!(action, Action::Begin) && current.calls < 2 =>
                {
                    current.calls += 1;
                }
                Ok(Update::Live(CloseProgress::Checking(check)))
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
    use super::{CloseOrigin, CloseProgress, QuitHost, Request, state::*};
    use gpui::{AsyncApp, WindowHandle};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::Instant,
    };

    struct Guard {
        start: Box<dyn Fn()>,
        tick: Box<dyn Fn() -> Reply>,
        fallback: Box<dyn Fn()>,
        app: AsyncApp,
    }

    thread_local! {
        static GUARD: RefCell<Option<Rc<Guard>>> = const { RefCell::new(None) };
        static GONE: Cell<bool> = const { Cell::new(false) };
        static UPDATE_DEPTH: Cell<u32> = const { Cell::new(0) };
        static PENDING: Cell<bool> = const { Cell::new(false) };
    }

    struct UpdateDepth;
    impl Drop for UpdateDepth {
        fn drop(&mut self) {
            UPDATE_DEPTH.set(UPDATE_DEPTH.get() - 1);
        }
    }

    pub fn send_test_quit() -> bool {
        extern "C" fn depth() -> u32 {
            UPDATE_DEPTH.get()
        }
        pell_appkit::send_test_quit(depth)
    }

    pub fn register<V: QuitHost>(handle: WindowHandle<V>, app: AsyncApp, request: Request<V>) {
        let attempt = Rc::new(Cell::new(None));
        let start = attempt.clone();
        let fallback = app.clone();
        let ui = app.clone();
        let guard = Guard {
            app,
            start: Box::new(move || start.set(Some(Attempt::new(Instant::now())))),
            fallback: Box::new(move || {
                fallback
                    .spawn(async move |cx| {
                        let _ = handle.update(cx, |host, window, cx| {
                            with_host(
                                host,
                                |host| request(host, window, cx, CloseOrigin::Window),
                                V::abort_quit,
                            )
                        });
                    })
                    .detach();
            }),
            tick: Box::new(move || {
                Attempt::tick(
                    &attempt,
                    Instant::now(),
                    || GONE.get(),
                    |action| {
                        UPDATE_DEPTH.set(UPDATE_DEPTH.get() + 1);
                        let depth = UpdateDepth;
                        let result = handle.update(&mut ui.clone(), |host, window, cx| {
                            with_host(
                                host,
                                |host| match action {
                                    Action::Begin => request(host, window, cx, CloseOrigin::Quit),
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
                        });
                        drop(depth);
                        match result {
                            Ok(Some(progress)) => Update::Live(progress),
                            Ok(None) => Update::Failed,
                            // GPUI 0.3.0 has a private AppBorrowError. A missing
                            // window is reported only after try_borrow_mut succeeds.
                            Err(error) if error.to_string() == "window not found" => {
                                Update::Removed
                            }
                            Err(error)
                                if error.to_string().starts_with("RefCell already borrowed:") =>
                            {
                                Update::Busy
                            }
                            Err(_) => Update::Failed,
                        }
                    },
                )
            }),
        };
        GONE.set(false);
        GUARD.set(Some(Rc::new(guard)));
    }

    pub fn closed() -> bool {
        GONE.set(true);
        if PENDING.get() {
            return true;
        }
        GUARD.take();
        false
    }

    fn guard() -> Option<Rc<Guard>> {
        GUARD.with_borrow(Clone::clone)
    }

    extern "C" fn start() -> i32 {
        std::panic::catch_unwind(|| {
            let Some(guard) = guard() else { return 0 };
            (guard.start)();
            PENDING.set(true);
            1
        })
        .unwrap_or(-1)
    }

    extern "C" fn fallback() {
        let _ = std::panic::catch_unwind(|| {
            PENDING.set(false);
            if let Some(guard) = guard() {
                (guard.fallback)();
            }
        });
    }

    extern "C" fn tick() -> i32 {
        std::panic::catch_unwind(|| {
            let guard = guard();
            let result = guard.as_ref().map_or(Reply::No, |guard| (guard.tick)());
            if result == Reply::Wait {
                return 0;
            }
            PENDING.set(false);
            if GONE.get() {
                GUARD.take();
            }
            if result == Reply::Yes {
                return 1;
            }
            if let Some(guard) = guard {
                guard
                    .app
                    .spawn(async |cx| cx.update(|cx| cx.activate(true)))
                    .detach();
            }
            -1
        })
        .unwrap_or_else(|_| {
            PENDING.set(false);
            -1
        })
    }

    pub fn install() {
        if let Err(error) = pell_appkit::install_quit(start, tick, fallback) {
            eprintln!("Could not install the macOS quit guard: {error:?}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CloseProgress::*, state::Action::*, state::Reply::*, state::Update::*, state::*};
    use std::{cell::Cell, time::Instant};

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
        let reply = Attempt::tick(
            &attempt.slot,
            attempt.now,
            || false,
            |_| {
                let mut checking = entity.take().expect("host");
                let result = with_host(
                    &mut checking,
                    |check| {
                        *check = Some(7);
                        panic!("after starting a read");
                    },
                    |check| *check = None,
                );
                entity = Some(checking);
                result.map_or(Failed, Live)
            },
        );
        assert_eq!(reply, No);
        assert_eq!(entity, Some(None));
        assert_eq!(attempt.tick(Removed), Wait);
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
        let host = Fake::new();
        assert_eq!(
            Attempt::tick(&host.slot, host.now, || false, |_| panic!("host")),
            No
        );
        assert!(host.slot.get().is_none());
    }
}
