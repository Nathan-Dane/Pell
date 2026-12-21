//! Narrow Windows App SDK boundary. All arguments cross by value.
//! Zero means the native frame remains in charge of the entire caption.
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
