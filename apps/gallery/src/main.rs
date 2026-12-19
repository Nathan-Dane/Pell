use pell_views::presentation::{Gallery, Presenter};

fn main() {
    let arg = std::env::args_os().nth(1);
    if arg.as_deref().is_some_and(|arg| arg == "--review") {
        pell_ui::run_review();
        return;
    }
    if arg.as_deref().is_some_and(|arg| arg == "--workspace") {
        pell_ui::run_workspace();
        return;
    }
    let presenter = if arg.as_deref().is_some_and(|arg| arg == "--source") {
        Presenter::source_fixture()
    } else {
        Presenter::gallery(Gallery::default())
    };
    pell_ui::run(presenter);
}
