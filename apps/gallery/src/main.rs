use pell_views::presentation::{Gallery, Presenter};

fn main() {
    let presenter = if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--source")
    {
        Presenter::source_fixture()
    } else {
        Presenter::gallery(Gallery::default())
    };
    pell_ui::run(presenter);
}
