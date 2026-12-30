//! Check the stock classes in a fresh main-thread process without running the app.
fn main() {
    #[cfg(target_os = "macos")]
    {
        use pell_appkit::{InstallError, install_quit};
        extern "C" fn cancel() -> i32 {
            -1
        }
        extern "C" fn fallback() {}
        extern "C" fn close(_: bool) -> bool {
            true
        }
        let _ = std::hint::black_box(
            gpui_platform::current_platform as fn(bool) -> std::rc::Rc<dyn gpui::Platform>,
        );
        #[cfg(feature = "native-checks")]
        assert_eq!(pell_appkit::quit_methods(), 0);
        assert_eq!(
            install_quit(cancel, cancel, fallback, close, fallback),
            Ok(())
        );
        #[cfg(feature = "native-checks")]
        assert_eq!(pell_appkit::quit_methods(), 15);
        assert_eq!(
            install_quit(cancel, cancel, fallback, close, fallback),
            Err(InstallError::AlreadyDefined)
        );
    }
}
