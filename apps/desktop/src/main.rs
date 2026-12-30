// Release builds open from Explorer without a console window. Debug keeps one.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod profile;

#[cfg(not(windows))]
fn main() {
    let resources = pell_actions::DocumentResources::start().expect("start document disposal");
    let _ = open_desktop();
    resources.shutdown().expect("drain document disposal");
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    windows_startup::run(
        pell_actions::DocumentResources::start(),
        open_desktop,
        pell_actions::DocumentResources::shutdown,
        pell_ui::show_startup_error,
    )
}

fn open_desktop() -> Result<(), pell_ui::WindowOpenFailed> {
    pell_ui::desktop(
        pell_desktop::files(),
        pell_ui::DesktopProfile {
            read: profile::read,
            change: profile::change,
        },
        profile::styles_directory,
        launch_paths(std::env::args_os().skip(1)),
    )
}

#[cfg(any(windows, test))]
mod windows_startup {
    use pell_views::presentation::files::labels::EMPTY_WINDOW;
    use std::{io, process::ExitCode};

    const RESOURCES_FAILED: &str = "Pell couldn’t prepare the editor. Try starting Pell again.";
    const WINDOW_FAILED: &str = "Pell couldn’t open its window. Try starting Pell again.";

    pub(super) fn run<R>(
        resources: io::Result<R>,
        open: impl FnOnce() -> Result<(), pell_ui::WindowOpenFailed>,
        shutdown: impl FnOnce(R) -> io::Result<()>,
        report: impl FnOnce(&str, &str) -> bool,
    ) -> ExitCode {
        let message = match resources {
            Err(_) => RESOURCES_FAILED,
            Ok(resources) => {
                let opened = open();
                let drained = shutdown(resources);
                if opened.is_ok() {
                    drained.expect("drain document disposal");
                    return ExitCode::SUCCESS;
                }
                // A secondary drain error must not mask the startup failure.
                WINDOW_FAILED
            }
        };
        let _ = report(EMPTY_WINDOW, message);
        ExitCode::FAILURE
    }

    #[test]
    fn resource_failure_reports_once_without_launching() {
        let mut reported = false;
        let status = run(
            Err(io::Error::other("private detail")),
            || panic!("cannot open without resources"),
            |()| panic!("no resources to drain"),
            |title, message| {
                assert_eq!((title, message), (EMPTY_WINDOW, RESOURCES_FAILED));
                reported = true;
                true
            },
        );
        assert!(reported);
        assert_eq!(status, ExitCode::FAILURE);
    }

    #[test]
    fn window_failure_drains_before_reporting_even_if_display_fails() {
        for shown in [true, false] {
            let events = std::cell::RefCell::new(Vec::new());
            let status = run(
                Ok(()),
                || {
                    events.borrow_mut().push("open");
                    Err(pell_ui::WindowOpenFailed)
                },
                |()| {
                    events.borrow_mut().push("drain");
                    Ok(())
                },
                |title, message| {
                    assert_eq!((title, message), (EMPTY_WINDOW, WINDOW_FAILED));
                    events.borrow_mut().push("report");
                    shown
                },
            );
            assert_eq!(events.into_inner(), ["open", "drain", "report"]);
            assert_eq!(status, ExitCode::FAILURE);
        }
    }

    #[test]
    fn success_drains_without_reporting() {
        let mut drained = false;
        let status = run(
            Ok(()),
            || Ok(()),
            |()| {
                drained = true;
                Ok(())
            },
            |_, _| panic!("unexpected dialog"),
        );
        assert!(drained);
        assert_eq!(status, ExitCode::SUCCESS);
    }
}

fn launch_paths(
    paths: impl Iterator<Item = std::ffi::OsString>,
) -> impl Iterator<Item = std::path::PathBuf> {
    paths.map(|path| std::path::absolute(&path).unwrap_or_else(|_| path.into()))
}

#[test]
fn launch_paths_are_native_names_in_argument_order() {
    let names = ["Blå %20", "日本", "a\u{30a}", "same", "same"];
    let paths = launch_paths(names.into_iter().map(Into::into)).collect::<Vec<_>>();
    assert_eq!(
        paths,
        names.map(|name| std::env::current_dir()
            .expect("working directory")
            .join(name))
    );
}
