//! Commands offered by the current document in More and All actions.
use crate::{
    operations::FileCommand,
    presentation::{Content, Intent},
    tool::Tool,
    window::Screen,
};

/// Where a command normally appears before the header folds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    Plus,
    File,
    More,
    /// Elsewhere in the window, whatever its width.
    Window,
}

/// Background file work that makes some commands wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Nothing,
    Opens,
    Save,
}

/// A control carries the activation for the snapshot that offered it.
#[derive(Clone, Copy)]
pub enum Command {
    File(FileCommand),
    Control((&'static str, usize), Intent),
    FileDetails,
    Close,
    Recent,
    OpenTabs,
    UnsavedTabs,
    Overview,
    DocumentDetails,
}

impl Pending {
    /// Whether an action could run now. Running it checks again.
    fn allows(self, action: &Command) -> bool {
        match action {
            Command::File(FileCommand::New | FileCommand::Open) => self != Self::Save,
            Command::File(FileCommand::Save | FileCommand::SaveAs) | Command::Close => {
                self == Self::Nothing
            }
            _ => true,
        }
    }
}

/// The one list behind More and All actions. It holds only what the document
/// supports now, so neither menu offers a command that cannot run.
pub fn offers(screen: &Screen, pending: Pending) -> Vec<(Home, Tool, Command)> {
    let command = |home, command: FileCommand| (home, command.tool(), Command::File(command));
    let mut list = vec![
        command(Home::Plus, FileCommand::New),
        command(Home::Plus, FileCommand::Open),
        (Home::Plus, Tool::Recent, Command::Recent),
    ];
    if let Screen::Example(presenter) = screen {
        if presenter.can_save() {
            list.push(command(Home::File, FileCommand::Save));
        }
        list.push(command(Home::File, FileCommand::SaveAs));
    }
    if screen.details().is_some() {
        list.push((Home::File, Tool::FileDetails, Command::FileDetails));
    }
    list.push((Home::File, Tool::CloseTab, Command::Close));
    let mut controls = Vec::new();
    match screen {
        Screen::Example(presenter) => {
            let view = presenter.present();
            controls.extend(view.view_destination().map(|item| (Home::More, item)));
            controls.push((Home::Window, view.undo));
            if let Content::Note { redo, .. } | Content::Source { redo, .. } = view.content {
                controls.push((Home::Window, redo));
            }
        }
        Screen::Inspection(reader) => {
            let view = reader.present();
            controls.extend(view.edit_copy.map(|(item, _)| (Home::Window, item)));
            controls.extend(view.navigation.map(|item| (Home::Window, item)));
        }
    }
    list.extend(controls.into_iter().filter_map(|(home, item)| {
        let intent = item.activation?;
        let tool = item.tool.expect("a document control is a tool");
        Some((home, tool, Command::Control(item.id, intent)))
    }));
    list.push((Home::Window, Tool::OpenTabs, Command::OpenTabs));
    list.push((Home::Window, Tool::UnsavedTabs, Command::UnsavedTabs));
    if matches!(screen, Screen::Example(_)) {
        list.push((Home::More, Tool::Outline, Command::Overview));
        list.push((
            Home::Window,
            Tool::DocumentDetails,
            Command::DocumentDetails,
        ));
    }
    list.retain(|(.., action)| pending.allows(action));
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon::Icon;
    use crate::presentation::{
        Inspection, Presenter, SourcePage, SourceSpan, files::DiskVersion, gallery_table,
    };

    // The full order before file work starts, including each command's usual home.
    fn check(screen: &Screen, expected: &[(Home, Tool)]) {
        for (pending, hidden) in [
            (Pending::Nothing, &[][..]),
            (
                Pending::Opens,
                &[Tool::Save, Tool::SaveAs, Tool::CloseTab][..],
            ),
            (
                Pending::Save,
                &[
                    Tool::New,
                    Tool::Open,
                    Tool::Save,
                    Tool::SaveAs,
                    Tool::CloseTab,
                ][..],
            ),
        ] {
            let actual: Vec<_> = offers(screen, pending)
                .into_iter()
                .map(|(home, tool, _)| (home, tool))
                .collect();
            let wanted: Vec<_> = expected
                .iter()
                .copied()
                .filter(|(_, tool)| !hidden.contains(tool))
                .collect();
            assert_eq!(actual, wanted, "{pending:?}");
        }
    }

    use Home::{File, More, Plus, Window};

    #[test]
    fn untitled_and_saved_have_distinct_save_commands() {
        let mut expected = vec![
            (Plus, Tool::New),
            (Plus, Tool::Open),
            (Plus, Tool::Recent),
            (File, Tool::SaveAs),
            (File, Tool::FileDetails),
            (File, Tool::CloseTab),
            (Window, Tool::OpenTabs),
            (Window, Tool::UnsavedTabs),
            (More, Tool::Outline),
            (Window, Tool::DocumentDetails),
        ];
        let mut screen = Screen::Example(Presenter::untitled());
        check(&screen, &expected);
        let Screen::Example(presenter) = &mut screen else {
            panic!("editor")
        };
        let version = DiskVersion::fixture("", 0);
        let mut draft = presenter.draft().expect("draft");
        assert!(draft.verify_write(&version));
        assert!(presenter.record_save(draft, "note.txt".into(), Some(version), &[], false));
        expected.insert(3, (File, Tool::Save));
        check(&screen, &expected);
    }

    #[test]
    fn history_commands_appear_only_when_enabled() {
        let mut screen = Screen::Example(Presenter::untitled());
        let all = |screen: &Screen| {
            offers(screen, Pending::Nothing)
                .into_iter()
                .map(|(_, tool, _)| tool)
                .collect::<Vec<_>>()
        };
        let listed = all(&screen);
        // Undo appears only while it can run.
        assert!(!listed.contains(&Tool::Undo));
        let Screen::Example(presenter) = &mut screen else {
            panic!("editor")
        };
        let input = presenter.source_input().expect("input");
        presenter.replace_source(&input, "text").expect("edit");
        let listed = all(&screen);
        assert!(listed.contains(&Tool::Undo) && !listed.contains(&Tool::Redo));
    }

    #[test]
    fn a_source_view_with_a_table_lists_the_way_back_to_it() {
        let mut sample = gallery_table::small_session();
        let screen = sample.active_mut().expect("sample");
        let Screen::Example(presenter) = screen else {
            panic!("editor")
        };
        let source = presenter.present().view_destination().expect("source");
        presenter.activate(source.activation.expect("enabled"));
        check(
            screen,
            &[
                (Plus, Tool::New),
                (Plus, Tool::Open),
                (Plus, Tool::Recent),
                (File, Tool::SaveAs),
                (File, Tool::FileDetails),
                (File, Tool::CloseTab),
                (More, Tool::ViewTable),
                (Window, Tool::OpenTabs),
                (Window, Tool::UnsavedTabs),
                (More, Tool::Outline),
                (Window, Tool::DocumentDetails),
            ],
        );
        assert_eq!(Tool::ViewTable.label(), "View Table");
        assert_eq!(Tool::ViewTable.icon(), Icon::Table);
    }

    #[test]
    fn a_read_only_tab_offers_no_editing_actions() {
        let mut reader = Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                editable: None,
                spans: vec![SourceSpan::Raw(vec![255])],
                more: true,
            })
        })
        .with_path("data.bin".into());
        let reply = reader.take_read().expect("page").execute();
        assert!(reader.deliver(reply));
        let screen = Screen::Inspection(reader);
        check(
            &screen,
            &[
                (Plus, Tool::New),
                (Plus, Tool::Open),
                (Plus, Tool::Recent),
                (File, Tool::FileDetails),
                (File, Tool::CloseTab),
                (Window, Tool::NextPage),
                (Window, Tool::OpenTabs),
                (Window, Tool::UnsavedTabs),
            ],
        );
    }
}
