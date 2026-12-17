mod source;

fn main() {
    let mut paths = std::env::args_os().skip(1);
    let files = pell_views::presentation::files::Files {
        inspect: source::inspect,
        save_new: pell_storage::save::save_new,
    };
    match (paths.next(), paths.next()) {
        (None, _) => pell_ui::desktop(files, None),
        (Some(path), None) => pell_ui::desktop(files, Some(source::inspect(path.into()))),
        _ => {
            eprintln!("Usage: pell-desktop [PATH]");
            std::process::exit(2);
        }
    }
}
