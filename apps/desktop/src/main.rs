mod source;

fn main() {
    let mut paths = std::env::args_os().skip(1);
    let files = source::files();
    match (paths.next(), paths.next()) {
        (None, _) => pell_ui::desktop(files, None),
        (Some(path), None) => {
            let path = std::path::absolute(&path).unwrap_or_else(|_| path.into());
            let opened = files.open(path.clone()).unwrap_or_else(|| {
                pell_views::presentation::files::Opened::ReadOnly(source::inspect(path))
            });
            pell_ui::desktop(files, Some(opened));
        }
        _ => {
            eprintln!("Usage: pell-desktop [PATH]");
            std::process::exit(2);
        }
    }
}
