//! Windows caption, startup dialog and accessibility boundaries.
//! Caption arguments cross by value. Zero leaves the native frame in charge.
#[cfg(windows)]
mod session;
#[cfg(windows)]
pub use session::{
    SessionAnswer, SessionHost, SessionInstallError, clear_session_reason, install_session_guard,
};

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Metrics {
    pub right: i32,
    pub height: i32,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Band {
    pub top: i32,
    pub bottom: i32,
    pub leading_start: i32,
    pub leading_end: i32,
    pub gap_start: i32,
    pub gap_end: i32,
    pub trailing_start: i32,
    pub trailing_end: i32,
}

#[cfg(app_window)]
#[expect(
    unsafe_code,
    reason = "The single C++ ABI declaration is audited here. No unsafe call sites."
)]
unsafe extern "C" {
    // The bridge accepts arbitrary integers, checks the HWND against the
    // current UI thread, validates lengths and contains every exception.
    safe fn pell_caption(hwnd: isize, band: Band) -> Metrics;
}

pub fn extend(hwnd: isize, band: Band) -> Metrics {
    #[cfg(app_window)]
    {
        pell_caption(hwnd, band)
    }
    #[cfg(not(app_window))]
    {
        let _ = (hwnd, band);
        Metrics::default()
    }
}

#[cfg(windows)]
#[link(name = "user32")]
#[expect(
    unsafe_code,
    reason = "MessageBoxW uses the Win32 system ABI with HWND, two LPCWSTRs and UINT"
)]
unsafe extern "system" {
    fn MessageBoxW(
        owner: *mut std::ffi::c_void,
        text: *const u16,
        caption: *const u16,
        flags: u32,
    ) -> i32;
}

/// Show localized startup text when there is no application window.
/// Returns false for invalid strings or if Windows cannot show the dialog.
#[cfg(windows)]
#[must_use]
pub fn show_startup_error(title: &str, message: &str) -> bool {
    const MB_OK: u32 = 0;
    const MB_ICONERROR: u32 = 0x10;

    show_with(title, message, |text, caption| {
        #[expect(
            unsafe_code,
            reason = "Null owner is allowed and both terminated buffers live through the synchronous call"
        )]
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONERROR,
            )
        }
    })
}

#[cfg(any(windows, test))]
fn show_with(title: &str, message: &str, show: impl FnOnce(&[u16], &[u16]) -> i32) -> bool {
    if title.contains('\0') || message.contains('\0') {
        return false;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let caption = wide(title);
    let text = wide(message);
    show(&text, &caption) != 0
}

#[test]
fn startup_dialog_passes_complete_utf16_once_and_checks_display() {
    assert!(show_with("Å", "📄", |text, caption| {
        assert_eq!(text, &[0xd83d, 0xdcc4, 0]);
        assert_eq!(caption, &[0xc5, 0]);
        1
    }));
    assert!(!show_with("Title", "Message", |_, _| 0));
    for (title, message) in [("A\0B", "C"), ("A", "B\0C")] {
        assert!(!show_with(title, message, |_, _| panic!("invalid text")));
    }
}

/// Raw inversion interval in milliseconds, including the zero and INFINITE sentinels.
#[cfg(windows)]
pub fn caret_blink_time() -> u32 {
    #[expect(
        unsafe_code,
        reason = "GetCaretBlinkTime takes no arguments and returns a scalar without retaining state"
    )]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetCaretBlinkTime()
    }
}

/// A failed query says nothing about whether animations are enabled.
#[cfg(windows)]
pub fn client_area_animation() -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };

    let mut enabled: windows_sys::core::BOOL = 0;
    #[expect(
        unsafe_code,
        reason = "SPI_GETCLIENTAREAANIMATION synchronously writes one BOOL into the live output slot"
    )]
    let success = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            std::ptr::from_mut(&mut enabled).cast(),
            0,
        )
    };
    animation_result(success, enabled)
}

#[cfg(any(windows, test))]
fn animation_result(success: i32, enabled: i32) -> Option<bool> {
    (success != 0).then_some(enabled != 0)
}

#[test]
fn client_animation_requires_success_and_accepts_nonzero_bool() {
    assert_eq!(animation_result(0, 0), None);
    assert_eq!(animation_result(0, 1), None);
    assert_eq!(animation_result(1, 0), Some(false));
    assert_eq!(animation_result(-1, -1), Some(true));
}
