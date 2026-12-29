// Release builds open from Explorer without a console window. Debug keeps one.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod profile;

fn main() {
    let resources = pell_actions::DocumentResources::start().expect("start document disposal");
    pell_ui::desktop(
        pell_desktop::files(),
        pell_ui::DesktopProfile {
            read: profile::read,
            change: profile::change,
        },
        profile::styles_directory,
        launch_paths(std::env::args_os().skip(1)),
    );
    resources.shutdown().expect("drain document disposal");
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
