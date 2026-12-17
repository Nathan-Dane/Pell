mod source;

use pell_actions::Session;
use pell_views::{SAMPLE, presentation::Presenter};

fn main() {
    let mut paths = std::env::args_os().skip(1);
    match (paths.next(), paths.next()) {
        (None, _) => pell_ui::run(Presenter::sample(Session::new(SAMPLE.into()))),
        (Some(path), None) => pell_ui::inspect(source::inspect(path.into())),
        _ => {
            eprintln!("Usage: pell-desktop [PATH]");
            std::process::exit(2);
        }
    }
}
