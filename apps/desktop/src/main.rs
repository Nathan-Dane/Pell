use pell_actions::Session;
use pell_views::{SAMPLE, presentation::Presenter};

fn main() {
    pell_ui::run(Presenter::sample(Session::new(SAMPLE.into())));
}
