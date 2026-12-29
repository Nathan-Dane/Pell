use pell_appkit::{WindowClass, install_focus};
use std::io::Write;

pub(super) fn install() {
    for class in [WindowClass::Window, WindowClass::Panel] {
        if let Err(error) = install_focus(class) {
            let _ = writeln!(
                std::io::stderr(),
                "Could not install macOS accessibility focus for GPUI{class:?}: {error:?}"
            );
        }
    }
}
