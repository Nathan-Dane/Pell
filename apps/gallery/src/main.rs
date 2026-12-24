use pell_views::presentation::{Gallery, Presenter};

fn main() {
    let resources = pell_actions::DocumentResources::start().expect("start document disposal");
    run();
    resources.shutdown().expect("drain document disposal");
}

fn run() {
    let arg = std::env::args_os().nth(1);
    if arg.as_deref().is_some_and(|arg| arg == "--table") {
        let mut preset = pell_ui::TablePreset::default();
        for flag in std::env::args_os().skip(2) {
            if flag == "--large" {
                preset.large = true;
            } else if flag == "--header" {
                preset.header = true;
            } else if flag == "--pin" {
                preset.pin = true;
            } else if flag == "--compact" {
                preset.compact = true;
            }
        }
        pell_ui::run_table(preset);
        return;
    }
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
