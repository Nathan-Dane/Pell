mod source;

fn main() {
    let resources = pell_actions::DocumentResources::start().expect("start document disposal");
    run();
    resources.shutdown().expect("drain document disposal");
}

fn run() {
    let mut paths = std::env::args_os().skip(1);
    let files = source::files();
    match (paths.next(), paths.next()) {
        (None, _) => pell_ui::desktop(files, None),
        (Some(path), None) => pell_ui::desktop(
            files,
            Some(std::path::absolute(&path).unwrap_or_else(|_| path.into())),
        ),
        _ => {
            eprintln!("Usage: pell-desktop [PATH]");
            std::process::exit(2);
        }
    }
}
