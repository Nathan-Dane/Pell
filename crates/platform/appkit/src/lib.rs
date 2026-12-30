//! Native focus forwarding, quit handling and accessibility preferences.
#[derive(Clone, Copy, Debug)]
pub enum WindowClass {
    Window,
    Panel,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InstallError {
    MissingClass,
    AlreadyDefined,
    AdditionFailed,
    WrongThread,
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "Only scalar values and process-lifetime C functions cross this ABI."
)]
unsafe extern "C" {
    safe fn pell_prefers_non_blinking_caret() -> i32;
    safe fn pell_install_quit(
        start: extern "C" fn() -> i32,
        tick: extern "C" fn() -> i32,
        fallback: extern "C" fn(),
        close: extern "C" fn(bool) -> bool,
        released: extern "C" fn(),
    ) -> i32;
    #[cfg(feature = "native-checks")]
    safe fn pell_quit_methods() -> i32;
    #[cfg(feature = "native-checks")]
    safe fn pell_send_test_quit(depth: extern "C" fn() -> u32) -> bool;
    #[cfg(feature = "native-checks")]
    safe fn pell_test_quit_reply() -> i32;
    #[cfg(test)]
    safe fn pell_test_quit() -> i32;
    safe fn pell_install_focus(panel: bool) -> i32;
    #[cfg(test)]
    safe fn pell_test_focus() -> i32;
}

/// Whether macOS requests a steady insertion indicator, if available.
#[cfg(target_os = "macos")]
pub fn prefers_non_blinking_caret() -> Option<bool> {
    match pell_prefers_non_blinking_caret() {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
pub fn install_focus(class: WindowClass) -> Result<(), InstallError> {
    installed(pell_install_focus(matches!(class, WindowClass::Panel)))
}

#[cfg(target_os = "macos")]
fn installed(status: i32) -> Result<(), InstallError> {
    match status {
        0 => Ok(()),
        1 => Err(InstallError::MissingClass),
        2 => Err(InstallError::AlreadyDefined),
        4 => Err(InstallError::WrongThread),
        _ => Err(InstallError::AdditionFailed),
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install_focus(_: WindowClass) -> Result<(), InstallError> {
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn focus_forwards_once_and_falls_back_to_the_superclass() {
    assert_eq!(pell_test_focus(), 0, "see numbered cases in tests.m");
}

#[cfg(target_os = "macos")]
pub fn install_quit(
    start: extern "C" fn() -> i32,
    tick: extern "C" fn() -> i32,
    fallback: extern "C" fn(),
    close: extern "C" fn(bool) -> bool,
    released: extern "C" fn(),
) -> Result<(), InstallError> {
    installed(pell_install_quit(start, tick, fallback, close, released))
}

#[cfg(all(target_os = "macos", feature = "native-checks"))]
#[doc(hidden)]
pub fn quit_methods() -> i32 {
    pell_quit_methods()
}

#[cfg(all(target_os = "macos", feature = "native-checks"))]
#[doc(hidden)]
pub fn send_test_quit(depth: extern "C" fn() -> u32) -> bool {
    pell_send_test_quit(depth)
}

#[cfg(all(target_os = "macos", feature = "native-checks"))]
#[doc(hidden)]
pub fn test_quit_refused() -> bool {
    pell_test_quit_reply() == -1
}

#[cfg(target_os = "macos")]
#[test]
fn quit_forwards_only_outside_a_pending_attempt() {
    assert_eq!(pell_test_quit(), 0, "see numbered cases in tests.m");
}
