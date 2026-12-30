//! The kit can project content and return an activation, without access to the session.
mod clipboard;
mod close;
pub mod desktop;
mod document_facts;
mod editor;
pub mod field;
mod file_facts;
pub mod files;
pub mod find;
pub(crate) mod gallery;
mod goto;
mod input;
mod inspection;
mod lines;
mod recovery;
pub mod shell;
pub mod sidebar;
mod status;
pub mod styles;
pub mod table_tools;
mod viewport;
pub use super::en::UNAVAILABLE;
pub use super::source::{Affinity, Anchor, CommandError, Direction, Selection, Viewport, Zoom};
use super::{EditIntent, SAMPLE, en, task_marker};
use crate::surface::{
    ContentKey, Display, Shown, SurfaceKey, ViewState,
    table::{Accepted, GridState, TablePane, TableReply, TableWork},
};
use crate::{file_type::FileType, icon::Icon, tool::Tool};
pub use clipboard::{ClipboardCommand, ClipboardReply, ClipboardRequest};
pub use close::{CloseAnswer, CloseRequest};
pub use document_facts::FactGroup;
use editor::Editor;
pub use editor::{TableMove, TableMoveReply, TableMoveWork};
pub use file_facts::{FileFact, FileFacts};
pub use gallery::Gallery;
pub use gallery::appearance as gallery_appearance;
pub use gallery::documents as gallery_documents;
pub use gallery::find as gallery_find;
pub use gallery::library as gallery_library;
pub use gallery::markdown as gallery_markdown;
pub use gallery::patterns::{COPY_NAME_BYTES, COPY_NAME_EMPTY, COPY_NAME_ERROR, COPY_NAME_LABEL};
pub use gallery::table as gallery_table;
pub use input::{SourceCapture, SourceChange, SourceCommand, SourceInput, SourceWindow};
pub use inspection::{
    Delivery, Inspection, InspectionView, ReadEffect, ReadError, SourcePage, SourceSpan,
};
pub use lines::{SourceRow, source_rows};
pub use pell_actions::Rejection;
use pell_actions::{HistoryCommand, Snapshot};
pub use pell_format_tabular::TableEdit;
pub use status::{StatusMetrics, TextMetrics};
pub use viewport::SourceBinding;

pub struct Presenter(Model);

// Only the bundled sample can show Note instead of a document surface.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneView {
    SampleNote,
    Surface(ViewState),
}

impl PaneView {
    const TABLE: Self = Self::Surface(ViewState {
        active: Display::Table,
    });
    const SOURCE: Self = Self::Surface(ViewState {
        active: Display::Text,
    });
}

enum Model {
    Editor(Box<Editor>),
    Gallery(Gallery),
}

#[derive(Clone, Copy)]
pub struct Intent(Action);

impl Intent {
    pub(crate) fn is_history(self) -> bool {
        self.history().is_some()
    }

    pub(crate) fn history(self) -> Option<HistoryCommand> {
        match self.0 {
            Action::Edit(_, EditIntent::History(command)) => Some(command),
            _ => None,
        }
    }

    pub fn is_new(self) -> bool {
        matches!(self.0, Action::New(_) | Action::NewInspection(_))
    }
    pub fn is_document(self) -> bool {
        matches!(
            self.0,
            Action::New(_)
                | Action::Edit(..)
                | Action::View(Some(_), _)
                | Action::SampleNote(Some(_))
        )
    }

    /// Late inspection clicks must not interrupt the editor's live composition.
    pub fn is_inspection(self) -> bool {
        matches!(self.0, Action::EditCopy(_) | Action::Page { .. })
    }
}

#[derive(Clone, Copy)]
enum Action {
    New((Snapshot, u64)),
    NewInspection(u64),
    View(Option<(Snapshot, u64)>, Display),
    SampleNote(Option<(Snapshot, u64)>),
    Edit(editor::EditTarget, EditIntent),
    Appearance(gallery_appearance::Change),
    ExampleTask,
    DiscardExample(usize),
    EditCopy(u64),
    Page { ticket: u64, index: u64 },
}

pub enum State {
    Normal,
    Selected(bool),
    Checked(bool),
}

pub struct Control {
    pub id: (&'static str, usize),
    pub label: &'static str,
    /// What the control stands for, when Pell has an icon for it.
    pub tool: Option<Tool>,
    pub state: State,
    pub activation: Option<Intent>,
}

impl Control {
    fn new(id: &'static str, label: &'static str, state: State, action: Option<Action>) -> Self {
        Self {
            id: (id, 0),
            label,
            tool: None,
            state,
            activation: action.map(Intent),
        }
    }

    fn tool(id: &'static str, tool: Tool, action: Option<Action>) -> Self {
        let mut control = Self::new(id, tool.label(), State::Normal, action);
        control.tool = Some(tool);
        control
    }
}

pub struct NoteIdentity {
    pub name: String,
    pub title: String,
    pub modified: bool,
}

impl NoteIdentity {
    /// The File button's icon. It shows the file's state, which each shape
    /// tells apart without color. Lists and headings show its type instead.
    pub fn state_icon(&self, changed_on_disk: bool) -> Icon {
        if changed_on_disk {
            Icon::FileChanged
        } else if self.modified {
            Icon::FileMarked
        } else {
            Icon::File
        }
    }

    pub fn file_type(&self) -> FileType {
        FileType::of(&self.name)
    }
}

pub struct Presentation {
    pub modes: Vec<Control>,
    pub new_note: Option<Control>,
    pub identity: Option<NoteIdentity>,
    /// Persistent disclosure, independent of status messages and command availability.
    pub notice: Option<&'static str>,
    /// Whether the current status explains a refused action.
    pub status_is_refusal: bool,
    /// Whether little room remains before edits are refused for size.
    pub near_limit: bool,
    pub undo: Control,
    pub content: Content,
}

pub enum Content {
    Note {
        lines: Vec<Line>,
        redo: Control,
        status: Option<&'static str>,
    },
    Source {
        redo: Control,
        status: Option<&'static str>,
    },
    Gallery {
        title: &'static str,
        appearance: Box<gallery_appearance::Appearance>,
        help: &'static str,
        commands: &'static str,
        example: &'static str,
        task: Control,
        discard: Control,
        discard_generation: Option<usize>,
    },
}

impl Presentation {
    /// Alternatives in pane order, including disabled choices with their own tool.
    pub fn view_destinations(&self) -> impl Iterator<Item = Control> + '_ {
        self.modes.iter().filter_map(|mode| {
            if !matches!(mode.state, State::Selected(false)) {
                return None;
            }
            let tool = mode.tool?;
            Some(Control {
                id: mode.id,
                label: tool.label(),
                tool: Some(tool),
                activation: mode.activation,
                state: State::Normal,
            })
        })
    }

    pub fn view_destination(&self) -> Option<Control> {
        self.view_destinations().next()
    }
}

pub enum Line {
    Heading(&'static str),
    Paragraph(usize, &'static str),
    Task(Control),
}

impl Presenter {
    pub fn shown(&self) -> Option<Shown> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        let PaneView::Surface(view) = e.pane.view else {
            return None;
        };
        let mut shown = e.pane.opened.unwrap_or_else(|| Shown::text(None));
        shown.display = view.active;
        shown.recognized = e.session.saved.as_ref().and_then(|saved| saved.recognized);
        Some(shown)
    }

    pub fn table(&self, open: pell_actions::OpenId) -> Option<GridState<'_, &TablePane>> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        e.pane.table.as_ref()?.grid(self.surface_key(open)?)
    }

    pub fn table_mut(
        &mut self,
        open: pell_actions::OpenId,
    ) -> Option<GridState<'_, &mut TablePane>> {
        let surface = self.surface_key(open)?;
        let Model::Editor(e) = &mut self.0 else {
            return None;
        };
        e.pane.table.as_mut()?.grid_mut(surface)
    }

    pub(crate) fn table_work(
        &mut self,
        open: pell_actions::OpenId,
    ) -> Result<Option<TableWork>, Rejection> {
        let Some(surface) = self.surface_key(open) else {
            return Ok(None);
        };
        let Model::Editor(e) = &mut self.0 else {
            return Ok(None);
        };
        let Some(table) = &mut e.pane.table else {
            return Ok(None);
        };
        table.start(surface, || {
            Ok((e.session.actions.capture()?, e.session.prefix().as_bytes()))
        })
    }

    pub(crate) fn cancel_table(&mut self) {
        if let Model::Editor(e) = &mut self.0
            && let Some(table) = &mut e.pane.table
        {
            table.cancel();
        }
    }

    pub(crate) fn deliver_table(&mut self, reply: TableReply, visible: bool) -> Accepted {
        let Some(surface) = self.surface_key(reply.open()) else {
            return Accepted::Dropped;
        };
        let Model::Editor(e) = &mut self.0 else {
            return Accepted::Dropped;
        };
        let Some(table) = &mut e.pane.table else {
            return Accepted::Dropped;
        };
        let accepted = table.accept(surface, reply, visible);
        if matches!(accepted, Accepted::Visible | Accepted::Hidden)
            && e.pane.view == PaneView::TABLE
            && table.needs_source_mapping()
        {
            e.follow_source();
        }
        accepted
    }

    /// The sample note and gallery do not present document surfaces.
    pub fn surface_key(&self, open: pell_actions::OpenId) -> Option<SurfaceKey> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        let PaneView::Surface(view) = editor.pane.view else {
            return None;
        };
        let (snapshot, generation) = editor.view_target();
        Some(SurfaceKey {
            open,
            content: ContentKey::Session(snapshot),
            display: view.active,
            settings: editor
                .pane
                .table
                .as_ref()
                .map_or(editor.pane.settings, |t| t.settings(editor.pane.settings)),
            generation,
        })
    }

    pub fn source_fixture() -> Self {
        let mut presenter = Self::sample(pell_actions::Session::new(SAMPLE.into()));
        let view = presenter
            .present()
            .view_destination()
            .expect("sample source");
        presenter.activate(view.activation.expect("available source"));
        presenter
    }

    /// Sample and gallery switches belong to their own controls.
    pub fn header_destination(&self) -> Option<Control> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        editor.pane.table.as_ref()?;
        self.present().view_destination()
    }

    /// Validate a displayed action before transferring native input or focus.
    pub fn accepts_document_intent(&self, Intent(action): Intent) -> bool {
        let Model::Editor(editor) = &self.0 else {
            return false;
        };
        if editor.close.is_some() {
            return false;
        }
        match action {
            Action::View(..) | Action::SampleNote(_) => editor.destination(action).is_some(),
            Action::Edit(target, edit) => editor.check_edit(target, edit).is_ok(),
            Action::New(target) => target == editor.view_target(),
            _ => false,
        }
    }

    pub fn gallery(state: Gallery) -> Self {
        Self(Model::Gallery(state))
    }

    /// Validate a displayed appearance reset before moving native focus.
    pub fn accepts_appearance_reset(&self, Intent(action): Intent) -> bool {
        matches!((&self.0, action),
            (Model::Gallery(state), Action::Appearance(gallery_appearance::Change::Reset(revision)))
                if state.appearance.accepts_reset(revision))
    }

    /// Validate a displayed example reset before moving native focus or discarding edits.
    pub fn accepts_example_reset(&self, Intent(action): Intent) -> bool {
        matches!((&self.0, action),
            (Model::Gallery(state), Action::DiscardExample(generation))
                if state.discard_generation() == Some(generation))
    }

    pub fn title(&self) -> &'static str {
        match &self.0 {
            Model::Editor(editor) if editor.session.is_untitled() => {
                if editor.modified() {
                    en::MODIFIED
                } else {
                    en::UNTITLED
                }
            }
            Model::Editor(editor) if editor.session.source_only() => en::COPY_TITLE,
            Model::Editor(_) => en::TITLE,
            Model::Gallery(_) => Gallery::TITLE,
        }
    }

    pub fn activate(&mut self, Intent(action): Intent) {
        match (&mut self.0, action) {
            (Model::Editor(editor), Action::View(..) | Action::SampleNote(_)) => {
                if let Some(view) = editor.destination(action) {
                    editor.switch(view);
                }
            }
            (Model::Editor(editor), Action::Edit(target, edit)) => {
                let result = if editor.close.is_some() {
                    Err(Rejection::Stale)
                } else {
                    editor.edit(target, edit)
                };
                if let Err(error) = result {
                    let message = editor.edit_failure_message(error).unwrap_or(en::CONFLICT);
                    editor.pane.refuse(message);
                }
            }
            (Model::Gallery(state), action) => state.activate(action),
            _ => {}
        }
    }

    /// Identifies a new refusal even when consecutive attempts have the same explanation.
    pub fn refusal_serial(&self) -> Option<u64> {
        match &self.0 {
            Model::Editor(editor) => editor.pane.message.map(|_| editor.pane.refusal_serial),
            Model::Gallery(_) => None,
        }
    }

    pub fn present(&self) -> Presentation {
        match &self.0 {
            Model::Gallery(state) => state.present(),
            Model::Editor(editor) => {
                let sample_text = (!editor.session.source_only()).then(|| editor.session.text());
                let available = sample_text.as_deref().is_some_and(editor::note_available);
                let modes = editor
                    .modes(available)
                    .map(|(_, control)| control)
                    .collect();
                let target = editor.edit_target();
                let history = |id, tool, command| {
                    let action = Action::Edit(target, EditIntent::History(command));
                    Control::tool(
                        id,
                        tool,
                        self.accepts_document_intent(Intent(action))
                            .then_some(action),
                    )
                };
                let redo = history("redo", Tool::Redo, HistoryCommand::Redo);
                let status = editor.status(available);
                Presentation {
                    new_note: Some(Control::tool(
                        "new-note",
                        Tool::Start,
                        Some(Action::New(editor.view_target())),
                    )),
                    identity: self.file_identity(),
                    status_is_refusal: editor.pane.message.is_some(),
                    near_limit: editor.session.near_limit(),
                    notice: Some(
                        if editor.session.saved.is_some() || editor.session.is_untitled() {
                            en::SAVED_NOTICE
                        } else if editor.session.source_only() {
                            en::COPY_NOTICE
                        } else {
                            en::SAMPLE_NOTICE
                        },
                    ),
                    modes,
                    undo: history("undo", Tool::Undo, HistoryCommand::Undo),
                    content: match editor.pane.view {
                        PaneView::Surface(_) => Content::Source { redo, status },
                        PaneView::SampleNote => Content::Note {
                            lines: lines(
                                sample_text.as_deref().expect("Note requires a sample"),
                                target,
                            ),
                            redo,
                            status,
                        },
                    },
                }
            }
        }
    }
}

fn lines(text: &str, target: editor::EditTarget) -> Vec<Line> {
    SAMPLE
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            if let Some(title) = line.strip_prefix("# ") {
                Some(Line::Heading(title))
            } else if let Some(label) = line.strip_prefix("- [ ] ") {
                let marker = task_marker(text, label);
                Some(Line::Task(Control {
                    id: ("task", i),
                    label,
                    tool: None,
                    state: State::Checked(marker.is_some_and(|(_, checked)| checked)),
                    activation: marker
                        .map(|_| Intent(Action::Edit(target, EditIntent::Toggle(label)))),
                }))
            } else {
                (!line.is_empty()).then_some(Line::Paragraph(i, line))
            }
        })
        .collect()
}

impl Editor {
    fn modes(&self, note_available: bool) -> impl Iterator<Item = (PaneView, Control)> + '_ {
        let sample = !self.session.source_only();
        let table = self.pane.opened.filter(|_| self.pane.table.is_some());
        let choices = SAMPLE_MODES.into_iter().filter(move |_| sample).chain(
            table
                .into_iter()
                .flat_map(|shown| shown.offered)
                .map(|&active| PaneView::Surface(ViewState { active })),
        );
        choices.filter_map(move |view| {
            let enabled = self.close.is_none() && (view != PaneView::SampleNote || note_available);
            let control = mode(view, self.pane.view, Some(self.view_target()), enabled)?;
            Some((view, control))
        })
    }

    fn destination(&self, action: Action) -> Option<PaneView> {
        let (target, view) = match action {
            Action::View(Some(target), active) => (target, PaneView::Surface(ViewState { active })),
            Action::SampleNote(Some(target)) => (target, PaneView::SampleNote),
            _ => return None,
        };
        if self.close.is_some() || target != self.view_target() || view == self.pane.view {
            return None;
        }
        let note = view == PaneView::SampleNote
            && !self.session.source_only()
            && editor::note_available(&self.session.text());
        self.modes(note).find_map(|(choice, control)| {
            (choice == view && control.activation.is_some()).then_some(view)
        })
    }
}

fn mode(
    view: PaneView,
    current: PaneView,
    target: Option<(Snapshot, u64)>,
    enabled: bool,
) -> Option<Control> {
    let (id, label, tool, action) = match view {
        PaneView::SampleNote => ("note", en::NOTE, Tool::ViewNote, Action::SampleNote(target)),
        PaneView::SOURCE => (
            "source",
            en::SOURCE,
            Tool::ViewSource,
            Action::View(target, Display::Text),
        ),
        PaneView::TABLE => (
            "table",
            en::TABLE,
            Tool::ViewTable,
            Action::View(target, Display::Table),
        ),
        PaneView::Surface(ViewState {
            active: Display::Bytes,
        }) => return None,
    };
    let mut control = Control::new(
        id,
        label,
        State::Selected(current == view),
        enabled.then_some(action),
    );
    // The controls gallery uses plain segmented labels.
    control.tool = target.map(|_| tool);
    Some(control)
}

const SAMPLE_MODES: [PaneView; 2] = [PaneView::SampleNote, PaneView::SOURCE];

fn modes(view: PaneView, target: Option<(Snapshot, u64)>) -> Vec<Control> {
    SAMPLE_MODES
        .into_iter()
        .filter_map(|choice| mode(choice, view, target, true))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_actions::Session;

    #[test]
    fn repeated_clipboard_refusals_advance_only_on_attempts() {
        let mut presenter = Presenter::sample(Session::new(SAMPLE.into()));
        presenter.activate(presenter.present().modes[1].activation.expect("Source"));
        assert_eq!(presenter.refusal_serial(), None);
        for serial in 1..=2 {
            let input = presenter.source_input().expect("source");
            let request = presenter
                .begin_clipboard(&input, ClipboardCommand::Paste)
                .expect("valid input")
                .expect("paste request");
            assert!(
                presenter
                    .finish_clipboard(request, ClipboardReply::Failed)
                    .is_err()
            );
            assert_eq!(presenter.refusal_serial(), Some(serial));
            assert!(presenter.present().status_is_refusal);
            assert_eq!(presenter.refusal_serial(), Some(serial));
        }
    }

    #[test]
    fn edit_refusal_clears_and_recurs_with_a_new_serial() {
        let mut presenter = Presenter::sample(Session::new(SAMPLE.into()));
        presenter.activate(presenter.present().modes[1].activation.expect("Source"));
        for serial in 1..=2 {
            let input = presenter.source_input().expect("source");
            assert_eq!(
                presenter.replace_source(&input, "\0"),
                Err(Rejection::RawControl)
            );
            assert_eq!(presenter.refusal_serial(), Some(serial));
            presenter.replace_source(&input, "a").expect("valid edit");
            assert_eq!(presenter.refusal_serial(), None);
        }
    }

    fn first_task(presenter: &Presenter) -> Control {
        let Content::Note { lines, .. } = presenter.present().content else {
            panic!("expected note");
        };
        lines
            .into_iter()
            .find_map(|line| match line {
                Line::Task(task) => Some(task),
                _ => None,
            })
            .expect("first task")
    }

    #[test]
    fn activation_keeps_its_session_and_snapshot_across_refreshes() {
        let mut presenter = Presenter::sample(Session::new(SAMPLE.into()));
        let stale = first_task(&presenter).activation.expect("available");
        let mut other = Presenter::sample(Session::new(SAMPLE.into()));
        other.activate(stale);
        assert!(other.present().undo.activation.is_none());

        presenter.activate(stale);
        presenter.activate(stale);
        assert!(matches!(
            presenter.present().content,
            Content::Note {
                status: Some(en::CONFLICT),
                ..
            }
        ));
        let fresh = first_task(&presenter);
        assert!(matches!(fresh.state, State::Checked(true)));
        presenter.activate(fresh.activation.expect("refreshed"));
        assert!(matches!(
            first_task(&presenter).state,
            State::Checked(false)
        ));
        presenter.activate(presenter.present().modes[1].activation.expect("source"));
        assert_eq!(presenter.source_input().expect("source").text, SAMPLE);
        presenter.activate(presenter.present().undo.activation.expect("undo"));
        let Content::Source { redo, .. } = presenter.present().content else {
            unreachable!()
        };
        assert_eq!(
            presenter.source_input().expect("source after undo").text,
            SAMPLE.replacen("- [ ]", "- [x]", 1)
        );
        assert!(redo.activation.is_some());
    }
}
