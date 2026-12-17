//! The kit can project content and return an activation, without access to the session.
mod inspection;
pub use super::en::UNAVAILABLE;
use super::{EditIntent, SAMPLE, dispatch, en, gallery_en as gallery, task_marker};
pub use inspection::{
    Delivery, Inspection, InspectionView, ReadEffect, ReadError, SourcePage, SourceSpan,
};
use pell_actions::{Session, Snapshot};

#[derive(Default)]
pub struct Gallery {
    pub dark: bool,
    pub source: bool,
    pub done: bool,
}

pub struct Presenter(Model);

enum Model {
    Sample {
        session: Session,
        source: bool,
        conflict: bool,
    },
    Gallery(Gallery),
}

#[derive(Clone, Copy)]
pub struct Intent(Action);

#[derive(Clone, Copy)]
enum Action {
    Source(bool),
    Edit(Snapshot, EditIntent),
    Dark(bool),
    ExampleTask,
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

pub struct Presentation {
    pub dark: bool,
    pub modes: [Control; 2],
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
        text: String,
        redo: Control,
        status: &'static str,
    },
    Gallery {
        title: &'static str,
        themes: [Control; 2],
        help: &'static str,
        commands: &'static str,
        example: &'static str,
        task: Control,
    },
}

pub enum Line {
    Heading(&'static str),
    Paragraph(usize, &'static str),
    Task(Control),
}

impl Presenter {
    /// This projection is specific to the bundled fixture.
    pub fn sample(session: Session) -> Self {
        assert!(
            session.document().text() == SAMPLE
                && !session.document().can_undo()
                && !session.document().can_redo(),
            "expected a fresh sample session"
        );
        Self(Model::Sample {
            session,
            source: false,
            conflict: false,
        })
    }

    pub fn gallery(state: Gallery) -> Self {
        Self(Model::Gallery(state))
    }

    pub fn title(&self) -> &'static str {
        match self.0 {
            Model::Sample { .. } => en::TITLE,
            Model::Gallery(_) => gallery::TITLE,
        }
    }

    pub fn activate(&mut self, Intent(action): Intent) {
        match (&mut self.0, action) {
            (Model::Sample { source, .. }, Action::Source(value)) => *source = value,
            (
                Model::Sample {
                    session, conflict, ..
                },
                Action::Edit(snapshot, edit),
            ) => {
                *conflict = dispatch(session, snapshot, edit).is_err();
            }
            (Model::Gallery(state), Action::Source(value)) => state.source = value,
            (Model::Gallery(state), Action::Dark(value)) => state.dark = value,
            (Model::Gallery(state), Action::ExampleTask) => state.done = !state.done,
            _ => {}
        }
    }

    pub fn present(&self) -> Presentation {
        let modes = |source: bool| {
            [
                Control::new(
                    "note",
                    en::NOTE,
                    State::Selected(!source),
                    Some(Action::Source(false)),
                ),
                Control::new(
                    "source",
                    en::SOURCE,
                    State::Selected(source),
                    Some(Action::Source(true)),
                ),
            ]
        };
        match &self.0 {
            Model::Gallery(state) => Presentation {
                dark: state.dark,
                modes: modes(state.source),
                undo: Control::new("undo", en::UNDO, State::Normal, None),
                content: Content::Gallery {
                    title: gallery::CONTROLS,
                    themes: [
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
                    ],
                    help: gallery::HELP,
                    commands: gallery::ISLAND,
                    example: gallery::CHECKBOX,
                    task: Control::new(
                        "task",
                        gallery::TASK,
                        State::Checked(state.done),
                        Some(Action::ExampleTask),
                    ),
                },
            },
            Model::Sample {
                session,
                source,
                conflict,
            } => {
                let snapshot = session.snapshot();
                let doc = session.document();
                let history = |id, label, available: bool, edit| {
                    Control::new(
                        id,
                        label,
                        State::Normal,
                        available.then_some(Action::Edit(snapshot, edit)),
                    )
                };
                let redo = history("redo", en::REDO, doc.can_redo(), EditIntent::Redo);
                let status = if *conflict { en::CONFLICT } else { en::SAMPLE };
                Presentation {
                    dark: false,
                    modes: modes(*source),
                    undo: history("undo", en::UNDO, doc.can_undo(), EditIntent::Undo),
                    content: if *source {
                        Content::Source {
                            text: doc.text().to_owned(),
                            redo,
                            status,
                        }
                    } else {
                        Content::Note {
                            lines: lines(doc.text(), snapshot),
                            redo,
                            status,
                        }
                    },
                }
            }
        }
    }
}

fn lines(text: &str, snapshot: Snapshot) -> Vec<Line> {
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
                        .map(|_| Intent(Action::Edit(snapshot, EditIntent::Toggle(label)))),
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
    use pell_actions::Edit;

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

        let Model::Sample { session, .. } = &mut presenter.0 else {
            unreachable!()
        };
        session
            .apply(
                session.snapshot(),
                Edit::Replace {
                    range: 0..0,
                    value: "🌱",
                },
            )
            .expect("prefix");
        presenter.activate(stale);
        assert!(matches!(
            presenter.present().content,
            Content::Note {
                status: en::CONFLICT,
                ..
            }
        ));
        let fresh = first_task(&presenter);
        assert!(matches!(fresh.state, State::Checked(false)));
        presenter.activate(fresh.activation.expect("refreshed"));
        assert!(matches!(first_task(&presenter).state, State::Checked(true)));
        presenter.activate(presenter.present().modes[1].activation.expect("source"));
        let Content::Source { text, .. } = presenter.present().content else {
            unreachable!()
        };
        assert_eq!(text, format!("🌱{SAMPLE}").replacen("- [ ]", "- [x]", 1));
        presenter.activate(presenter.present().undo.activation.expect("undo"));
        let Content::Source { text, redo, .. } = presenter.present().content else {
            unreachable!()
        };
        assert_eq!(text, format!("🌱{SAMPLE}"));
        assert!(redo.activation.is_some());
    }

    #[test]
    fn gallery_actions_are_independent_of_labels() {
        let mut presenter = Presenter::gallery(Gallery::default());
        let view = presenter.present();
        assert!(view.undo.activation.is_none());
        let Content::Gallery {
            mut themes, task, ..
        } = view.content
        else {
            unreachable!()
        };
        themes[1].label = themes[0].label;
        assert_ne!(themes[0].id, themes[1].id);
        presenter.activate(themes[1].activation.expect("dark"));
        presenter.activate(task.activation.expect("example"));
        let updated = presenter.present();
        let Content::Gallery { themes, task, .. } = updated.content else {
            unreachable!()
        };
        assert!(updated.dark);
        assert!(matches!(themes[1].state, State::Selected(true)));
        assert!(matches!(task.state, State::Checked(true)));
    }
}
