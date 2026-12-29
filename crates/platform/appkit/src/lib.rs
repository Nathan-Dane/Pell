//! Add native focus forwarding before the application starts.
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
    reason = "The bridge takes a by-value flag and returns an integer status. No objects cross the ABI."
)]
unsafe extern "C" {
    safe fn pell_install_focus(panel: bool) -> i32;
    #[cfg(test)]
    safe fn pell_test_focus() -> i32;
}

#[cfg(target_os = "macos")]
pub fn install_focus(class: WindowClass) -> Result<(), InstallError> {
    match pell_install_focus(matches!(class, WindowClass::Panel)) {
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
