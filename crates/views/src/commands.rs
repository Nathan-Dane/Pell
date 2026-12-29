//! Commands offered by the current document in More and All actions.
use crate::{
    operations::{FileCommand, OpenId},
    presentation::{
        Content, Control, Intent, Presentation,
        table_tools::{self, TableTool},
    },
    surface::{
        SurfaceKey,
        table::{GridState, TablePane},
    },
    tool::Tool,
    window::Screen,
};

pub use crate::en::{LOADING, UNAVAILABLE};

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
    Table(SurfaceKey, TableTool),
    FileDetails,
    Close,
    Recent,
    OpenTabs,
    UnsavedTabs,
    Overview,
    DocumentDetails,
    Settings,
}

impl Pending {
    /// Settings also belongs to the empty window, which has no screen to query.
    pub fn settings(self) -> Option<(Home, Tool, Command)> {
        self.allows(&Command::Settings)
            .then_some((Home::More, Tool::Settings, Command::Settings))
    }

    /// Whether an action could run now. Running it checks again.
    fn allows(self, action: &Command) -> bool {
        match action {
            Command::File(FileCommand::New | FileCommand::Open) => self != Self::Save,
            Command::File(FileCommand::Save | FileCommand::SaveAs)
            | Command::Close
            | Command::Settings => self == Self::Nothing,
            _ => true,
        }
    }
}

impl Screen {
    pub fn table(&self, open: OpenId) -> Option<GridState<'_, &TablePane>> {
        match self {
            Self::Example(p) => p.table(open),
            Self::Inspection(i) => i.table(open),
        }
    }
}

fn view_commands(view: &Presentation) -> impl Iterator<Item = (Home, Control)> + '_ {
    view.view_destinations()
        .filter(|item| item.activation.is_some())
        .map(|item| (Home::More, item))
}

/// The one list behind More and All actions. It holds only what the document
/// supports now, so neither menu offers a command that cannot run.
pub fn offers(screen: &Screen, pending: Pending, open: OpenId) -> Vec<(Home, Tool, Command)> {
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
            controls.extend(view_commands(&view));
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
    if let Some(grid) = screen.table(open)
        && let Ok(buttons) = table_tools::read_only(&grid, 0)
    {
        list.extend(
            buttons
                .into_iter()
                .filter(|button| button.enabled)
                .map(|button| {
                    (
                        Home::Window,
                        button.tool.tool(),
                        Command::Table(grid.surface_key(), button.tool),
                    )
                }),
        );
    }
    list.push((Home::Window, Tool::OpenTabs, Command::OpenTabs));
    list.push((Home::Window, Tool::UnsavedTabs, Command::UnsavedTabs));
    if let Screen::Example(p) = screen {
        if p.source_capture().is_some() {
            list.push((Home::More, Tool::Outline, Command::Overview));
        }
        list.push((
            Home::Window,
            Tool::DocumentDetails,
            Command::DocumentDetails,
        ));
    }
    list.retain(|(.., action)| pending.allows(action));
    list.extend(pending.settings());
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
                &[Tool::Save, Tool::SaveAs, Tool::CloseTab, Tool::Settings][..],
            ),
            (
                Pending::Save,
                &[
                    Tool::New,
                    Tool::Open,
                    Tool::Save,
                    Tool::SaveAs,
                    Tool::CloseTab,
                    Tool::Settings,
                ][..],
            ),
        ] {
            let actual: Vec<_> = offers(screen, pending, OpenId::new())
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
            (More, Tool::Settings),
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
            offers(screen, Pending::Nothing, OpenId::new())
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
    fn extra_destination_keeps_its_order_and_disabled_identity() {
        let mut sample = Presenter::source_fixture();
        let mut view = sample.present();
        let mut window = gallery_table::small_session();
        let Some(Screen::Example(table)) = window.active_mut() else {
            panic!("table")
        };
        let stale = table
            .present()
            .view_destination()
            .expect("source")
            .activation
            .expect("switch");
        table.activate(stale);
        assert!(!table.accepts_document_intent(stale));
        table.activate(stale);
        let mut table_mode = table
            .present()
            .modes
            .into_iter()
            .find(|mode| mode.tool == Some(Tool::ViewTable))
            .expect("table choice");
        table.activate(table_mode.activation.expect("back to table"));
        assert!(!table.accepts_document_intent(stale));
        table.activate(stale);
        assert_eq!(
            table.header_destination().expect("still in table").tool,
            Some(Tool::ViewSource)
        );
        // A synthetic third choice with the same caption as Note.
        table_mode.label = view.modes[0].label;
        view.modes.push(table_mode);
        let commands = |view: &Presentation| {
            view_commands(view)
                .map(|(home, item)| (home, item.tool.expect("tool")))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            commands(&view),
            [(More, Tool::ViewNote), (More, Tool::ViewTable)]
        );
        view.modes.reverse();
        assert_eq!(
            view.view_destination().expect("primary").tool,
            Some(Tool::ViewTable)
        );
        assert_eq!(
            commands(&view),
            [(More, Tool::ViewTable), (More, Tool::ViewNote)]
        );
        view.modes[0].activation = None;
        let disabled = view.view_destination().expect("disabled table");
        assert_eq!(disabled.tool, Some(Tool::ViewTable));
        assert!(disabled.activation.is_none());
        assert_eq!(commands(&view), [(More, Tool::ViewNote)]);

        let note = sample
            .present()
            .view_destination()
            .expect("note")
            .activation
            .expect("enabled");
        sample
            .replace_source(&sample.source_input().expect("input"), "!")
            .expect("edit");
        assert!(!sample.accepts_document_intent(note));
        sample.activate(note);
        let changed = sample.present();
        assert_eq!(
            changed.view_destination().expect("disabled").tool,
            Some(Tool::ViewNote)
        );
        assert!(commands(&changed).is_empty());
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
                (More, Tool::Settings),
            ],
        );
        assert_eq!(Tool::ViewTable.label(), "View Table");
        assert_eq!(Tool::ViewTable.icon(), Icon::Table);
    }

    #[test]
    fn read_only_table_offers_projection_without_writes_or_history() {
        use crate::{operations::FileScope, surface::Builtin, window::WindowSessions};
        use pell_format_core::Format;
        use pell_format_tabular::Delimited;
        const TYPES: &[Builtin] = &[Builtin::Delimited(&Delimited {
            format: Format {
                id: "csv",
                extensions: &["csv"],
            },
            delimiter: b',',
            quote: Some(b'"'),
            alternates: b";",
        })];
        const TEXT: &str = "Plant,Pot\nMint,Clay\nThyme,Steel\n";
        let script = pell_actions::files::Script::new(TEXT.len() as u64, |_, _| {
            Ok(TEXT.as_bytes().to_vec())
        });
        let mut reader = Inspection::scripted(script)
            .with_path("plants.csv".into())
            .with_formats(TYPES);
        let reply = reader.take_read().expect("page").execute();
        assert!(reader.deliver(reply));
        let mut sessions = WindowSessions::new(Screen::Inspection(reader));
        let open = sessions.active_id().expect("open");
        let screen = sessions.active().expect("inspection");
        let grid = screen.table(open).expect("table");
        let key = grid.surface_key();
        let list = offers(screen, Pending::Nothing, open);
        let tools: Vec<_> = list
            .iter()
            .filter_map(|(home, tool, command)| {
                if let Command::Table(surface, action) = command {
                    assert_eq!((*home, *surface, *tool), (Window, key, action.tool()));
                    Some(*tool)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            tools,
            [
                Tool::HeaderRow,
                Tool::PinColumns,
                Tool::TotalRow,
                Tool::CompactSpacing,
                Tool::SortRows,
                Tool::FilterRows
            ]
        );
        assert!(!list.iter().any(|(_, t, _)| matches!(
            t,
            Tool::Save | Tool::SaveAs | Tool::Undo | Tool::Redo | Tool::ViewSource
        )));
        for command in [FileCommand::Save, FileCommand::SaveAs] {
            let origin = sessions.file_source().target(FileScope::Background);
            assert!(!origin.allows(command, sessions.file_source(), FileScope::Background));
        }
        assert!(sessions.capture_table_move(key).is_err());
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
                (More, Tool::Settings),
            ],
        );
    }
}
