//! Narrow Windows App SDK boundary. All arguments cross by value.
//! Zero means the native frame remains in charge of the entire caption.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Metrics {
    pub right: i32,
    pub height: i32,
}

#[cfg(app_window)]
#[expect(
    unsafe_code,
    reason = "The single C++ ABI declaration is audited here. No unsafe call sites."
)]
unsafe extern "C" {
    // The bridge accepts arbitrary integers, checks the HWND against the
    // current UI thread, validates lengths and contains every exception.
    safe fn pell_caption(hwnd: isize, width: i32, height: i32, clearance: i32) -> Metrics;
}

pub fn extend(hwnd: isize, width: i32, height: i32, clearance: i32) -> Metrics {
    #[cfg(app_window)]
    {
        pell_caption(hwnd, width, height, clearance)
    }
    #[cfg(not(app_window))]
    {
        let _ = (hwnd, width, height, clearance);
        Metrics::default()
    }
}
