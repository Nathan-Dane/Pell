//! Windows asks synchronously, sometimes inside another GPUI update.
use crate::{
    QuitHost,
    quit::host::{borrowed, with_host},
};
use gpui::{AsyncApp, Window, WindowHandle};
use pell_windows_caption::{
    SessionAnswer, SessionHost, SessionInstallError, install_session_guard,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

thread_local! {
    // Avoid scanning documents at paint time unless Windows has had a refusal.
    static REFUSED: RefCell<HashSet<isize>> = RefCell::default();
}

fn hwnd(window: &Window) -> Option<isize> {
    let RawWindowHandle::Win32(native) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    Some(native.hwnd.get())
}

pub fn clear_session_reason(window: &Window, settled: impl FnOnce() -> bool) {
    if let Some(id) = hwnd(window)
        && REFUSED.with_borrow(|set| set.contains(&id))
        && settled()
    {
        REFUSED.with_borrow_mut(|set| set.remove(&id));
        pell_windows_caption::clear_session_reason(id);
    }
}

pub(super) fn guard<V: QuitHost>(window: &Window, handle: WindowHandle<V>, app: AsyncApp) {
    if install(window, handle, app.clone()).is_err() {
        // The window root may still be under construction.
        app.spawn(async move |cx| {
            while !deliver(handle, cx, |host, cx| {
                V::SESSION_INSTALL_FAILED(host);
                cx.notify();
            }) {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
        })
        .detach();
    }
}

fn install<V: QuitHost>(
    window: &Window,
    handle: WindowHandle<V>,
    app: AsyncApp,
) -> Result<(), SessionInstallError> {
    let id = hwnd(window).ok_or(SessionInstallError::InvalidWindow)?;
    let bridge = Bridge {
        id,
        handle,
        app,
        queried: Cell::new(false),
        pending: Rc::default(),
    };
    match install_session_guard(id, bridge, V::SESSION_BUSY.into()) {
        Err(SessionInstallError::AlreadyGuarded) => Ok(()),
        result => result,
    }
}

struct Bridge<V> {
    id: isize,
    handle: WindowHandle<V>,
    app: AsyncApp,
    queried: Cell<bool>,
    pending: Rc<Cell<bool>>,
}

impl<V> Drop for Bridge<V> {
    fn drop(&mut self) {
        // An unsuccessful duplicate installation never took a query.
        if self.queried.get() {
            let _ = REFUSED.try_with(|set| {
                if let Ok(mut set) = set.try_borrow_mut() {
                    set.remove(&self.id);
                }
            });
        }
    }
}

impl<V: QuitHost> SessionHost for Bridge<V> {
    fn query(&self) -> SessionAnswer {
        self.queried.set(true);
        let mut app = self.app.clone();
        let result = self.handle.update(&mut app, |host, window, cx| {
            // Only a new yes supersedes an earlier cancellation. A nested
            // cancellation can set pending again during the host call.
            let previous = self.pending.replace(false);
            let answer = with_host(
                host,
                cx,
                |host, cx| host.query_session_end(window, cx),
                V::session_continues,
            );
            if previous && !matches!(answer, Some(None)) {
                self.pending.set(true);
            }
            answer
        });
        let reason = match result {
            Ok(Some(None)) => {
                REFUSED.with_borrow_mut(|set| set.remove(&self.id));
                return SessionAnswer::Ready;
            }
            Ok(Some(Some(reason))) => reason,
            _ => V::SESSION_BUSY,
        };
        REFUSED.with_borrow_mut(|set| set.insert(self.id));
        SessionAnswer::NotReady(reason.into())
    }

    fn cancelled(&self) {
        REFUSED.with_borrow_mut(|set| set.remove(&self.id));
        self.pending.set(false);
        if deliver(self.handle, &mut self.app.clone(), V::session_continues) {
            return;
        }
        let handle = self.handle;
        let pending = self.pending.clone();
        pending.set(true);
        self.app
            .spawn(async move |cx| {
                while pending.replace(false) && !deliver(handle, cx, V::session_continues) {
                    pending.set(true);
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                }
            })
            .detach();
    }
}

// Only a borrow is temporary. WindowHandle::update uses try_borrow_mut.
fn deliver<V: QuitHost>(
    handle: WindowHandle<V>,
    app: &mut AsyncApp,
    notify: fn(&mut V, &mut gpui::Context<V>),
) -> bool {
    match handle.update(app, |host, _, cx| {
        let _ = with_host(host, cx, notify, |_, _| {});
    }) {
        Ok(()) => true,
        Err(error) => !borrowed(&error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Application, Context, IntoElement, Render, WindowOptions};

    #[derive(Default)]
    struct Probe {
        panic: bool,
        resumed: usize,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div()
        }
    }

    impl QuitHost for Probe {
        type Check = ();
        const SESSION_BUSY: &'static str = "busy";
        const SESSION_INSTALL_FAILED: fn(&mut Self) = |_| panic!("install");

        fn query_session_end(
            &mut self,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<&'static str> {
            assert!(!self.panic, "host panic");
            None
        }

        fn session_continues(&mut self, _: &mut Context<Self>) {
            self.resumed += 1;
        }

        fn poll_quit(&mut self, _: (), _: &mut Context<Self>) -> bool {
            unreachable!()
        }

        fn stop_quit(&mut self, _: (), _: &mut Context<Self>) {
            unreachable!()
        }

        fn abort_quit(&mut self, _: &mut Context<Self>) {
            unreachable!()
        }
    }

    #[test]
    fn session_bridge_keeps_the_window_and_retries_a_borrowed_cancellation() {
        // Exercise the same callbacks without sending any system messages.
        let finished = Rc::new(Cell::new(false));
        let done = finished.clone();
        Application::with_platform(gpui_platform::current_platform(false)).run(move |cx| {
            let opening = cx.open_window(
                WindowOptions {
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Probe::default()),
            );
            cx.spawn(async move |cx| {
                let handle = opening.await.expect("test window");
                let id = handle
                    .update(cx, |_, w, cx| {
                        install(w, handle, cx.to_async()).expect("first guard");
                        install(w, handle, cx.to_async()).expect("same guard");
                        hwnd(w).expect("HWND")
                    })
                    .expect("test window");
                let bridge = Bridge {
                    id,
                    handle,
                    app: cx.clone(),
                    queried: Cell::new(false),
                    pending: Rc::default(),
                };
                let busy = || {
                    assert!(matches!(bridge.query(), SessionAnswer::NotReady(s) if s == "busy"));
                };
                cx.update(|_| busy());
                handle
                    .update(cx, |p, window, _| {
                        assert!(REFUSED.with_borrow(|set| set.contains(&id)));
                        clear_session_reason(window, || false);
                        assert!(REFUSED.with_borrow(|set| set.contains(&id)));
                        clear_session_reason(window, || true);
                        clear_session_reason(window, || unreachable!());
                        p.panic = true;
                    })
                    .expect("arm panic");
                busy();
                handle
                    .update(cx, |p, _, _| p.panic = false)
                    .expect("window survived");
                assert!(matches!(bridge.query(), SessionAnswer::Ready));
                handle
                    .update(cx, |p, _, _| {
                        p.resumed = 0;
                        bridge.cancelled();
                        assert_eq!(p.resumed, 0);
                    })
                    .expect("borrowed during cancellation");
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                handle
                    .update(cx, |p, window, _| {
                        assert_eq!(p.resumed, 1);
                        window.remove_window();
                    })
                    .expect("resumed window");
                busy();
                done.set(true);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(finished.get());
    }
}
