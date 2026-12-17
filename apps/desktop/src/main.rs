mod source;

use pell_views::presentation::Presenter;

fn main() {
    let mut paths = std::env::args_os().skip(1);
    match (paths.next(), paths.next()) {
        (None, _) => pell_ui::run(Presenter::untitled()),
        (Some(path), None) => pell_ui::inspect(source::inspect(path.into())),
        _ => {
            eprintln!("Usage: pell-desktop [PATH]");
            std::process::exit(2);
        }
    }
}
