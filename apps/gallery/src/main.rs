use pell_views::presentation::{Gallery, Presenter};

fn main() {
    pell_ui::run(Presenter::gallery(Gallery::default()));
}
