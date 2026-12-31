use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            ENDSESSION_CRITICAL, GA_ROOT, GetAncestor, GetWindowThreadProcessId, WM_ENDSESSION,
            WM_NCDESTROY, WM_QUERYENDSESSION,
        },
    },
};

/// Answer synchronously, without waiting or opening UI.
pub trait SessionHost {
    fn query(&self) -> SessionAnswer;
    fn cancelled(&self);
}

pub enum SessionAnswer {
    Ready,
    NotReady(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionInstallError {
    InvalidWindow,
    WrongOwner,
    AlreadyGuarded,
    SubclassFailed,
}

const SUBCLASS_ID: usize = 1;

struct Guard {
    host: Box<dyn SessionHost>,
    fallback: String,
    calling: Cell<bool>,
    destroyed: Cell<bool>,
    registered: Cell<bool>,
}

// Keep ownership in Rust. GetWindowSubclass requires newer common controls
// for a named import. No pointer to a host crosses the native boundary.
thread_local! {
    static GUARDS: RefCell<BTreeMap<HWND, Rc<Guard>>> = const { RefCell::new(BTreeMap::new()) };
}

fn check_window(hwnd: HWND) -> Result<(), SessionInstallError> {
    let mut process = 0;
    #[expect(
        unsafe_code,
        reason = "Windows validates the opaque handle, and process is a writable DWORD"
    )]
    unsafe {
        let thread = GetWindowThreadProcessId(hwnd, &mut process);
        if thread == 0 {
            return Err(SessionInstallError::InvalidWindow);
        }
        if thread != GetCurrentThreadId() || process != GetCurrentProcessId() {
            return Err(SessionInstallError::WrongOwner);
        }
        // Require the canonical top-level handle used in the callback.
        if GetAncestor(hwnd, GA_ROOT) != hwnd {
            return Err(SessionInstallError::InvalidWindow);
        }
    }
    Ok(())
}

fn guard(hwnd: HWND) -> Option<Rc<Guard>> {
    GUARDS.with_borrow(|guards| guards.get(&hwnd).cloned())
}

/// Install on the owning thread of one top-level window. Supply localized
/// fallback text for a panicking host or a reentrant query.
pub fn install_session_guard(
    handle: isize,
    host: impl SessionHost + 'static,
    fallback: String,
) -> Result<(), SessionInstallError> {
    let hwnd = handle as HWND;
    check_window(hwnd)?;
    if guard(hwnd).is_some() {
        return Err(SessionInstallError::AlreadyGuarded);
    }
    let state = Rc::new(Guard {
        host: Box::new(host),
        fallback,
        calling: Cell::new(false),
        destroyed: Cell::new(false),
        registered: Cell::new(false),
    });
    #[expect(
        unsafe_code,
        reason = "The window belongs to this thread and the static callback needs no borrowed data"
    )]
    let installed = unsafe { SetWindowSubclass(hwnd, Some(session_proc), SUBCLASS_ID, 0) };
    if installed == 0 {
        return Err(SessionInstallError::SubclassFailed);
    }
    GUARDS.with_borrow_mut(|guards| guards.insert(hwnd, state));
    Ok(())
}

/// Clear this guard's last refusal on the owning thread, even if Windows
/// never sent WM_ENDSESSION.
pub fn clear_session_reason(handle: isize) {
    let hwnd = handle as HWND;
    if check_window(hwnd).is_ok()
        && let Some(state) = guard(hwnd)
    {
        state.clear(hwnd);
    }
}

impl Guard {
    fn clear(&self, hwnd: HWND) {
        if self.registered.replace(false) {
            #[expect(
                unsafe_code,
                reason = "Only the creating thread clears its own window's registered reason"
            )]
            unsafe {
                ShutdownBlockReasonDestroy(hwnd);
            }
        }
    }

    fn refuse(&self, hwnd: HWND, reason: &str) -> LRESULT {
        if !self.destroyed.get() && !reason.contains('\0') {
            let wide: Vec<_> = reason.encode_utf16().chain([0]).collect();
            #[expect(
                unsafe_code,
                reason = "The live window is ours and the terminated UTF-16 buffer outlives the call"
            )]
            let created = unsafe { ShutdownBlockReasonCreate(hwnd, wide.as_ptr()) };
            self.registered.set(created != 0);
        }
        0
    }

    fn query(&self, hwnd: HWND, flags: LPARAM) -> LRESULT {
        self.clear(hwnd);
        if flags as u32 & ENDSESSION_CRITICAL != 0 {
            return 1;
        }
        if self.calling.replace(true) {
            return self.refuse(hwnd, &self.fallback);
        }
        let answer = contain(|| self.host.query());
        self.calling.set(false);
        // A nested refusal may have installed a reason during the call.
        self.clear(hwnd);
        match answer {
            Some(SessionAnswer::Ready) => 1,
            Some(SessionAnswer::NotReady(reason)) => self.refuse(hwnd, &reason),
            None => self.refuse(hwnd, &self.fallback),
        }
    }
}

// A panic payload can itself panic on drop. Never unwind into comctl32.
fn contain<T>(call: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(value) => Some(value),
        Err(payload) => {
            if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                std::mem::forget(second);
            }
            None
        }
    }
}

extern "system" fn session_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_QUERYENDSESSION => {
            return contain(|| guard(hwnd).map_or(0, |state| state.query(hwnd, lparam)))
                .unwrap_or(0);
        }
        WM_ENDSESSION => {
            contain(|| {
                if let Some(state) = guard(hwnd) {
                    state.clear(hwnd);
                    if wparam == 0 {
                        let calling = state.calling.replace(true);
                        contain(|| state.host.cancelled());
                        state.calling.set(calling);
                    }
                }
            });
            return 0;
        }
        WM_NCDESTROY => {
            contain(|| {
                let state = GUARDS.with_borrow_mut(|guards| guards.remove(&hwnd));
                if let Some(state) = &state {
                    state.destroyed.set(true);
                    state.clear(hwnd);
                }
                #[expect(
                    unsafe_code,
                    reason = "Remove our exact callback and ID during its final window message"
                )]
                unsafe {
                    RemoveWindowSubclass(hwnd, Some(session_proc), SUBCLASS_ID);
                }
                // An in-flight query or cancellation holds its own strong reference.
                drop(state);
            });
        }
        _ => {}
    }
    #[expect(
        unsafe_code,
        reason = "Forward the original parameters within the active subclass invocation"
    )]
    unsafe {
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::{
        Win32::{
            System::Shutdown::ShutdownBlockReasonQuery,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, ENDSESSION_CLOSEAPP, ENDSESSION_LOGOFF,
                SendMessageW, WM_GETTEXTLENGTH, WS_OVERLAPPED,
            },
        },
        core::w,
    };

    const FALLBACK: &str = "fallback";
    const REASON: &str = "Å📄";

    struct Window(Cell<HWND>);

    impl Window {
        fn new() -> Rc<Self> {
            #[expect(
                unsafe_code,
                reason = "Stock class and title are terminated, with no parent, menu or creation data"
            )]
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    w!("STATIC"),
                    w!("test"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    10,
                    10,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(!hwnd.is_null());
            check_window(hwnd).expect("our hidden top-level window");
            Rc::new(Self(Cell::new(hwnd)))
        }

        fn handle(&self) -> isize {
            self.0.get() as isize
        }

        fn install(&self, host: Host) {
            install_session_guard(self.handle(), host, FALLBACK.into()).expect("install");
        }

        fn send(&self, message: u32, param: usize, flags: u32) -> LRESULT {
            let hwnd = self.0.get();
            check_window(hwnd).expect("send only to our window");
            #[expect(
                unsafe_code,
                reason = "Only scalar session and text-length messages target this live test window"
            )]
            unsafe {
                SendMessageW(hwnd, message, param, flags as LPARAM)
            }
        }

        fn query(&self, flags: u32) -> LRESULT {
            self.send(WM_QUERYENDSESSION, 0, flags)
        }

        fn refuse(&self) {
            assert_eq!(self.query(0), 0);
            assert_eq!(reason(self.0.get()).as_deref(), Some(REASON));
        }

        fn destroy(&self) -> bool {
            let hwnd = self.0.replace(null_mut());
            if hwnd.is_null() {
                return false;
            }
            #[expect(
                unsafe_code,
                reason = "Take the test window once and destroy it on its creating thread"
            )]
            unsafe {
                DestroyWindow(hwnd) != 0
            }
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            self.destroy();
        }
    }

    fn reason(hwnd: HWND) -> Option<String> {
        let mut buffer = [0; 512];
        let mut length = buffer.len() as u32;
        #[expect(
            unsafe_code,
            reason = "Buffer and character capacity are writable throughout the synchronous query"
        )]
        let result = unsafe { ShutdownBlockReasonQuery(hwnd, buffer.as_mut_ptr(), &mut length) };
        if result == 0 || buffer[0] == 0 {
            return None;
        }
        let end = buffer.iter().position(|&c| c == 0).expect("terminated");
        Some(String::from_utf16(&buffer[..end]).expect("reason"))
    }

    #[derive(Default)]
    struct Counts {
        queries: Cell<u32>,
        cancellations: Cell<u32>,
        drops: Cell<u32>,
    }

    struct Host {
        counts: Rc<Counts>,
        query: Box<dyn Fn(u32) -> SessionAnswer>,
        cancelled: Box<dyn Fn()>,
        dropped: Box<dyn Fn()>,
    }

    impl Host {
        fn new(query: impl Fn(u32) -> SessionAnswer + 'static) -> Self {
            Self {
                counts: Rc::default(),
                query: Box::new(query),
                cancelled: Box::new(|| {}),
                dropped: Box::new(|| {}),
            }
        }

        fn refusing() -> Self {
            Self::new(|_| SessionAnswer::NotReady(REASON.into()))
        }
    }

    impl SessionHost for Host {
        fn query(&self) -> SessionAnswer {
            let count = self.counts.queries.get() + 1;
            self.counts.queries.set(count);
            (self.query)(count)
        }

        fn cancelled(&self) {
            let count = &self.counts.cancellations;
            count.set(count.get() + 1);
            (self.cancelled)();
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            self.counts.drops.set(self.counts.drops.get() + 1);
            (self.dropped)();
        }
    }

    #[test]
    fn ready_and_explicit_clear_remove_a_refusal() {
        let window = Window::new();
        let hwnd = window.0.get();
        let clean_at_entry = Rc::new(Cell::new(false));
        let observed = clean_at_entry.clone();
        window.install(Host::new(move |count| {
            if count == 2 {
                observed.set(reason(hwnd).is_none());
                SessionAnswer::Ready
            } else {
                SessionAnswer::NotReady(REASON.into())
            }
        }));
        window.refuse();
        assert_eq!(window.query(0), 1);
        assert!(clean_at_entry.get());
        assert_eq!(reason(hwnd), None);
        window.refuse();
        clear_session_reason(window.handle());
        assert_eq!(reason(hwnd), None);
        assert_eq!(window.send(WM_GETTEXTLENGTH, 0, 0), 4);
    }

    #[test]
    fn only_the_critical_bit_bypasses_the_host() {
        let window = Window::new();
        let host = Host::refusing();
        let counts = host.counts.clone();
        window.install(host);
        for (index, flag) in [ENDSESSION_LOGOFF, ENDSESSION_CLOSEAPP]
            .into_iter()
            .enumerate()
        {
            assert_eq!(window.query(flag), 0);
            assert_eq!(counts.queries.get(), index as u32 + 1);
            assert_eq!(reason(window.0.get()).as_deref(), Some(REASON));
            let extra = if index == 0 { 0 } else { ENDSESSION_LOGOFF };
            assert_eq!(window.query(ENDSESSION_CRITICAL | extra), 1);
            assert_eq!(counts.queries.get(), index as u32 + 1);
            assert_eq!(reason(window.0.get()), None);
        }
    }

    #[test]
    fn either_end_clears_and_only_false_cancels_even_without_a_query() {
        let window = Window::new();
        let host = Host::refusing();
        let counts = host.counts.clone();
        window.install(host);
        assert_eq!(window.send(WM_ENDSESSION, 0, 0), 0);
        assert_eq!(counts.cancellations.get(), 1);
        for ended in [0, 1] {
            window.refuse();
            assert_eq!(window.send(WM_ENDSESSION, ended, 0), 0);
            assert_eq!(reason(window.0.get()), None);
            assert_eq!(counts.cancellations.get(), 2);
        }
        assert_eq!(counts.queries.get(), 2);
    }

    #[test]
    fn host_panics_stay_inside_the_callback() {
        let window = Window::new();
        let mut host = Host::new(|count| {
            assert_ne!(count, 1, "query panic");
            SessionAnswer::Ready
        });
        let counts = host.counts.clone();
        host.cancelled = Box::new(|| panic!("cancel panic"));
        host.dropped = Box::new(|| panic!("drop panic"));
        window.install(host);
        assert_eq!(window.query(0), 0);
        assert_eq!(reason(window.0.get()).as_deref(), Some(FALLBACK));
        assert_eq!(window.query(0), 1);
        assert_eq!(window.send(WM_ENDSESSION, 0, 0), 0);
        assert_eq!(counts.cancellations.get(), 1);
        assert_eq!(window.query(0), 1);
        assert!(window.destroy());
        assert_eq!(counts.drops.get(), 1);
    }

    #[test]
    fn nested_query_refuses_without_reentering_the_host() {
        let window = Window::new();
        let weak = Rc::downgrade(&window);
        let nested = Rc::new(RefCell::new(None));
        let result = nested.clone();
        let host = Host::new(move |count| {
            if count == 1 {
                let window = weak.upgrade().expect("live");
                let answer = window.query(0);
                result.replace(Some((answer, reason(window.0.get()))));
            }
            SessionAnswer::Ready
        });
        let counts = host.counts.clone();
        window.install(host);
        assert_eq!(window.query(0), 1);
        assert_eq!(counts.queries.get(), 1);
        assert_eq!(nested.take(), Some((0, Some(FALLBACK.into()))));
        assert_eq!(reason(window.0.get()), None);
    }

    #[test]
    fn destruction_clears_before_releasing_the_host() {
        let window = Window::new();
        let hwnd = window.0.get();
        let mut host = Host::refusing();
        let counts = host.counts.clone();
        let cleared = Rc::new(Cell::new(false));
        let observed = cleared.clone();
        host.dropped = Box::new(move || observed.set(reason(hwnd).is_none()));
        window.install(host);
        window.refuse();
        assert!(window.destroy());
        assert!(cleared.get());
        assert_eq!(counts.drops.get(), 1);
        assert!(guard(hwnd).is_none());
    }

    #[test]
    fn destruction_inside_query_keeps_host_alive_until_return() {
        let window = Window::new();
        let hwnd = window.0.get();
        let weak = Rc::downgrade(&window);
        let counts = Rc::<Counts>::default();
        let during = counts.clone();
        let survived = Rc::new(Cell::new(false));
        let observed = survived.clone();
        let mut host = Host::new(move |_| {
            let destroyed = weak.upgrade().expect("live").destroy();
            observed.set(destroyed && during.drops.get() == 0);
            SessionAnswer::NotReady(REASON.into())
        });
        host.counts = counts.clone();
        window.install(host);
        assert_eq!(window.query(0), 0);
        assert!(survived.get());
        assert_eq!(counts.drops.get(), 1);
        assert!(guard(hwnd).is_none());
    }

    #[test]
    fn embedded_nul_refuses_without_registering_partial_text() {
        let window = Window::new();
        window.install(Host::new(|_| SessionAnswer::NotReady("a\0b".into())));
        assert_eq!(window.query(0), 0);
        assert_eq!(reason(window.0.get()), None);
    }

    fn reject(handle: isize, error: SessionInstallError) {
        let host = Host::new(|_| SessionAnswer::Ready);
        let counts = host.counts.clone();
        assert_eq!(
            install_session_guard(handle, host, FALLBACK.into()),
            Err(error)
        );
        assert_eq!(counts.drops.get(), 1);
    }

    #[test]
    fn failed_install_releases_only_the_rejected_host() {
        let window = Window::new();
        let handle = window.handle();
        reject(0, SessionInstallError::InvalidWindow);
        std::thread::spawn(move || reject(handle, SessionInstallError::WrongOwner))
            .join()
            .expect("other thread");
        let host = Host::refusing();
        let counts = host.counts.clone();
        window.install(host);
        reject(handle, SessionInstallError::AlreadyGuarded);
        window.refuse();
        assert_eq!(counts.drops.get(), 0);
        assert!(window.destroy());
        assert_eq!(counts.drops.get(), 1);
        reject(handle, SessionInstallError::InvalidWindow);
    }
}
