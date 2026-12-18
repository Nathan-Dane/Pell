//! The kit can project content and return an activation, without access to the session.
mod clipboard;
mod close;
mod editor;
pub mod files;
mod input;
mod inspection;
mod lines;
mod viewport;
pub use super::en::UNAVAILABLE;
pub use super::source::{Affinity, Anchor, CommandError, Direction, Selection, Viewport, Zoom};
use super::{EditIntent, SAMPLE, en, gallery_en as gallery, task_marker};
pub use clipboard::{ClipboardCommand, ClipboardReply, ClipboardRequest};
pub use close::{CloseAnswer, CloseRequest};
use editor::Editor;
pub use input::{SourceCommand, SourceInput};
pub use inspection::{
    Delivery, Inspection, InspectionView, ReadEffect, ReadError, SourcePage, SourceSpan,
};
pub use lines::{SourceRow, source_rows};
pub use pell_actions::Rejection;
use pell_actions::{HistoryCommand, Snapshot};
pub use viewport::SourceBinding;

#[derive(Default)]
pub struct Gallery {
    pub dark: bool,
    pub source: bool,
    pub done: bool,
}

pub struct Presenter(Model);

enum Model {
    Editor(Box<Editor>),
    Gallery(Gallery),
}

#[derive(Clone, Copy)]
pub struct Intent(Action);

impl Intent {
    pub fn is_new(self) -> bool {
        matches!(self.0, Action::New(_) | Action::NewInspection(_))
    }
    pub fn is_document(self) -> bool {
        matches!(
            self.0,
            Action::New(_) | Action::Edit(..) | Action::Source(Some(_), _)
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
    Source(Option<(Snapshot, u64)>, bool),
    Edit(editor::EditTarget, EditIntent),
    Dark(bool),
    ExampleTask,
    DiscardExample,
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
    pub state: State,
    pub activation: Option<Intent>,
}

impl Control {
    fn new(id: &'static str, label: &'static str, state: State, action: Option<Action>) -> Self {
        Self {
            id: (id, 0),
            label,
            state,
            activation: action.map(Intent),
        }
    }
}

pub struct NoteIdentity {
    pub name: String,
    pub title: String,
    pub modified: bool,
}

pub struct Presentation {
    pub dark: bool,
    pub modes: Vec<Control>,
    pub new_note: Option<Control>,
    pub identity: Option<NoteIdentity>,
    /// Persistent disclosure, independent of status messages and command availability.
    pub notice: Option<&'static str>,
    /// Whether the current status explains a refused action.
    pub status_is_refusal: bool,
    pub undo: Control,
    pub content: Content,
}

pub enum Content {
    Note {
        lines: Vec<Line>,
        redo: Control,
        status: &'static str,
    },
    Source {
        redo: Control,
        status: &'static str,
    },
    Gallery {
        title: &'static str,
        themes: Box<[Control; 2]>,
        help: &'static str,
        commands: &'static str,
        example: &'static str,
        task: Control,
        discard: Control,
    },
}

impl Presentation {
    /// The other representation, retaining its original identity and availability.
    pub fn view_destination(&self) -> Option<Control> {
        let label = match self.content {
            Content::Note { .. } => en::VIEW_SOURCE,
            Content::Source { .. } => en::VIEW_NOTE,
            Content::Gallery { .. } => return None,
        };
        let mode = self
            .modes
            .iter()
            .find(|mode| matches!(mode.state, State::Selected(false)))?;
        Some(Control {
            id: mode.id,
            label,
            activation: mode.activation,
            state: State::Normal,
        })
    }
}

pub enum Line {
    Heading(&'static str),
    Paragraph(usize, &'static str),
    Task(Control),
}

impl Presenter {
    pub fn source_fixture() -> Self {
        let mut presenter = Self::sample(pell_actions::Session::new(SAMPLE.into()));
        let view = presenter
            .present()
            .view_destination()
            .expect("sample source");
        presenter.activate(view.activation.expect("available source"));
        presenter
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
            Action::Source(Some(target), source) => {
                source != editor.pane.in_source() && target == editor.view_target()
            }
            Action::Edit(target, edit) => editor.check_edit(target, edit).is_ok(),
            Action::New(target) => target == editor.view_target(),
            _ => false,
        }
    }

    pub fn gallery(state: Gallery) -> Self {
        Self(Model::Gallery(state))
    }

    pub fn title(&self) -> &'static str {
        match &self.0 {
            Model::Editor(editor) if editor.session.is_untitled() => {
                if editor.session.modified() {
                    en::MODIFIED
                } else {
                    en::UNTITLED
                }
            }
            Model::Editor(editor) if editor.session.source_only() => en::COPY_TITLE,
            Model::Editor(_) => en::TITLE,
            Model::Gallery(_) => gallery::TITLE,
        }
    }

    pub fn activate(&mut self, Intent(action): Intent) {
        match (&mut self.0, action) {
            (Model::Editor(editor), Action::Source(Some(target), value))
                if editor.close.is_none() && target == editor.view_target() =>
            {
                editor.switch(value)
            }
            (Model::Editor(editor), Action::Edit(target, edit)) => {
                if editor.close.is_some() || editor.edit(target, edit).is_err() {
                    editor.pane.message = Some(en::CONFLICT);
                }
            }
            (Model::Gallery(state), Action::Source(None, value)) => state.source = value,
            (Model::Gallery(state), Action::Dark(value)) => state.dark = value,
            (Model::Gallery(state), Action::ExampleTask) => state.done = !state.done,
            (Model::Gallery(state), Action::DiscardExample) => {
                state.source = false;
                state.done = false;
            }
            _ => {}
        }
    }

    pub fn present(&self) -> Presentation {
        let modes = |source: bool, target| {
            vec![
                Control::new(
                    "note",
                    en::NOTE,
                    State::Selected(!source),
                    Some(Action::Source(target, false)),
                ),
                Control::new(
                    "source",
                    en::SOURCE,
                    State::Selected(source),
                    Some(Action::Source(target, true)),
                ),
            ]
        };
        match &self.0 {
            Model::Gallery(state) => Presentation {
                new_note: None,
                identity: None,
                status_is_refusal: false,
                notice: None,
                dark: state.dark,
                modes: modes(state.source, None),
                undo: Control::new("undo", en::UNDO, State::Normal, None),
                content: Content::Gallery {
                    title: gallery::CONTROLS,
                    themes: Box::new([
                        Control::new(
                            "light",
                            gallery::LIGHT,
                            State::Selected(!state.dark),
                            Some(Action::Dark(false)),
                        ),
                        Control::new(
                            "dark",
                            gallery::DARK,
                            State::Selected(state.dark),
                            Some(Action::Dark(true)),
                        ),
                    ]),
                    help: gallery::HELP,
                    commands: gallery::ISLAND,
                    example: gallery::CHECKBOX,
                    discard: Control::new(
                        "discard-example",
                        gallery::DISCARD,
                        State::Normal,
                        (state.source || state.done).then_some(Action::DiscardExample),
                    ),
                    task: Control::new(
                        "task",
                        gallery::TASK,
                        State::Checked(state.done),
                        Some(Action::ExampleTask),
                    ),
                },
            },
            Model::Editor(editor) => {
                let sample_text = (!editor.session.source_only()).then(|| editor.session.text());
                let available = sample_text.as_deref().is_some_and(editor::note_available);
                let modes = if sample_text.is_some() {
                    let mut controls = modes(editor.pane.in_source(), Some(editor.view_target()));
                    if !available {
                        controls[0].activation = None;
                    }
                    controls
                } else {
                    Vec::new()
                };
                let target = editor.edit_target();
                let history = |id, label, command| {
                    let action = Action::Edit(target, EditIntent::History(command));
                    Control::new(
                        id,
                        label,
                        State::Normal,
                        self.accepts_document_intent(Intent(action))
                            .then_some(action),
                    )
                };
                let redo = history("redo", en::REDO, HistoryCommand::Redo);
                let status = editor.status(available);
                Presentation {
                    dark: false,
                    new_note: Some(Control::new(
                        "new-note",
                        en::NEW,
                        State::Normal,
                        Some(Action::New(editor.view_target())),
                    )),
                    identity: self.file_identity(),
                    status_is_refusal: editor.pane.message.is_some(),
                    notice: Some(if editor.session.saved.is_some() {
                        en::SAVED_NOTICE
                    } else if editor.session.source_only() {
                        en::COPY_NOTICE
                    } else {
                        en::SAMPLE_NOTICE
                    }),
                    modes,
                    undo: history("undo", en::UNDO, HistoryCommand::Undo),
                    content: if editor.pane.in_source() {
                        Content::Source { redo, status }
                    } else {
                        Content::Note {
                            lines: lines(
                                sample_text.as_deref().expect("Note requires a sample"),
                                target,
                            ),
                            redo,
                            status,
                        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use pell_actions::Session;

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
                status: en::CONFLICT,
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

    #[test]
    fn gallery_actions_are_independent_of_labels() {
        let mut presenter = Presenter::gallery(Gallery::default());
        let view = presenter.present();
        assert!(view.undo.activation.is_none());
        let Content::Gallery {
            mut themes,
            task,
            discard,
            ..
        } = view.content
        else {
            unreachable!()
        };
        assert!(discard.activation.is_none());
        presenter.activate(view.modes[1].activation.expect("source"));
        themes[1].label = themes[0].label;
        assert_ne!(themes[0].id, themes[1].id);
        presenter.activate(themes[1].activation.expect("dark"));
        presenter.activate(task.activation.expect("example"));
        let updated = presenter.present();
        let Content::Gallery {
            themes,
            task,
            discard,
            ..
        } = updated.content
        else {
            unreachable!()
        };
        assert!(updated.dark);
        assert!(matches!(themes[1].state, State::Selected(true)));
        assert!(matches!(task.state, State::Checked(true)));
        presenter.activate(discard.activation.expect("discard example"));
        let reset = presenter.present();
        assert!(reset.dark);
        assert!(matches!(reset.modes[0].state, State::Selected(true)));
        let Content::Gallery { task, discard, .. } = reset.content else {
            unreachable!()
        };
        assert!(matches!(task.state, State::Checked(false)));
        assert!(discard.activation.is_none());
    }
}
