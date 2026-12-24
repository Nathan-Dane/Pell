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
        (Some(path), None) => {
            let path = std::path::absolute(&path).unwrap_or_else(|_| path.into());
            let (launch, read) = pell_ui::FileLaunch::prepare(path);
            // Dropping the worker on spawn failure reports a failed Open.
            let _ = std::thread::Builder::new()
                .name("pell-open".into())
                .spawn(move || read(files));
            pell_ui::desktop(files, Some(launch));
        }
        _ => {
            eprintln!("Usage: pell-desktop [PATH]");
            std::process::exit(2);
        }
    }
}
