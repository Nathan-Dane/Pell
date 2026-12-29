//! Separate pell-platform process so registration runs on the main thread
//! and never changes GPUI classes for another test.
fn main() {
    #[cfg(target_os = "macos")]
    {
        // Link the stock backend and its class constructors without starting it.
        let _ = std::hint::black_box(
            gpui_platform::current_platform as fn(bool) -> std::rc::Rc<dyn gpui::Platform>,
        );
    }
    for class in [
        pell_appkit::WindowClass::Window,
        pell_appkit::WindowClass::Panel,
    ] {
        assert_eq!(pell_appkit::install_focus(class), Ok(()), "{class:?}");
        #[cfg(target_os = "macos")]
        assert_eq!(
            pell_appkit::install_focus(class),
            Err(pell_appkit::InstallError::AlreadyDefined),
            "{class:?}"
        );
    }
}
