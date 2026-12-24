pub mod appearance;
pub mod documents;
pub(crate) mod en;
pub mod find;
pub mod git;
pub mod library;
pub mod markdown;
pub(crate) mod patterns;
pub(crate) mod review;
pub mod table;
pub mod tree;

use super::{Action, Content, Control, Display, PaneView, Presentation, State, modes};
use crate::tool::Tool;

pub struct Gallery {
    pub(super) appearance: appearance::Lab,
    pub source: bool,
    pub done: bool,
    generation: Option<usize>,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            appearance: appearance::Lab::default(),
            source: false,
            done: false,
            generation: Some(0),
        }
    }
}

impl Gallery {
    pub(super) const TITLE: &str = en::TITLE;

    pub(super) fn discard_generation(&self) -> Option<usize> {
        self.generation.filter(|_| self.source || self.done)
    }

    pub(super) fn activate(&mut self, action: Action) {
        let before = (self.source, self.done);
        match action {
            Action::View(None, Display::Text) => self.source = true,
            Action::SampleNote(None) => self.source = false,
            Action::Appearance(change) => self.appearance.activate(change),
            Action::ExampleTask => self.done = !self.done,
            Action::DiscardExample(generation) if self.discard_generation() == Some(generation) => {
                self.source = false;
                self.done = false;
            }
            _ => {}
        }
        if (self.source, self.done) != before {
            // Exhaustion retires reset intents without making an old generation current again.
            self.generation = self
                .generation
                .and_then(|generation| generation.checked_add(1));
        }
    }

    pub(super) fn present(&self) -> Presentation {
        let discard_generation = self.discard_generation();
        Presentation {
            new_note: None,
            identity: None,
            status_is_refusal: false,
            near_limit: false,
            notice: None,
            modes: modes(
                if self.source {
                    PaneView::SOURCE
                } else {
                    PaneView::SampleNote
                },
                None,
            ),
            undo: Control::tool("undo", Tool::Undo, None),
            content: Content::Gallery {
                title: en::CONTROLS,
                appearance: Box::new(self.appearance.present()),
                help: en::HELP,
                commands: en::ISLAND,
                example: en::CHECKBOX,
                discard: Control::new(
                    "discard-example",
                    en::DISCARD,
                    State::Normal,
                    discard_generation.map(Action::DiscardExample),
                ),
                discard_generation,
                task: Control::new(
                    "task",
                    en::TASK,
                    State::Checked(self.done),
                    Some(Action::ExampleTask),
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::Presenter;

    #[test]
    fn gallery_discard_rejects_delayed_intents_after_reenable() {
        fn controls(presenter: &Presenter) -> (Control, Control, Box<appearance::Appearance>) {
            let Content::Gallery {
                task,
                discard,
                appearance,
                ..
            } = presenter.present().content
            else {
                unreachable!("expected Controls gallery");
            };
            (task, discard, appearance)
        }

        let mut presenter = Presenter::gallery(Gallery::default());
        let toggle = controls(&presenter).0.activation.expect("toggle task");
        presenter.activate(toggle);
        let held = controls(&presenter).1.activation.expect("discard changes");
        assert!(presenter.accepts_example_reset(held));

        presenter.activate(toggle);
        assert!(controls(&presenter).1.activation.is_none());
        assert!(!presenter.accepts_example_reset(held));
        presenter.activate(presenter.present().modes[1].activation.expect("source"));
        presenter.activate(toggle);
        let (_, discard, appearance) = controls(&presenter);
        let fresh = discard.activation.expect("discard fresh edits");
        presenter.activate(appearance.schemes.controls[1].activation.expect("dark"));

        assert!(!presenter.accepts_example_reset(held));
        presenter.activate(held);
        assert!(matches!(controls(&presenter).0.state, State::Checked(true)));
        assert!(matches!(
            presenter.present().modes[1].state,
            State::Selected(true)
        ));

        assert!(presenter.accepts_example_reset(fresh));
        presenter.activate(fresh);
        let (task, discard, appearance) = controls(&presenter);
        assert!(matches!(task.state, State::Checked(false)));
        assert!(task.activation.is_some());
        assert!(discard.activation.is_none());
        assert!(!presenter.accepts_example_reset(fresh));
        assert!(matches!(
            presenter.present().modes[0].state,
            State::Selected(true)
        ));
        assert!(appearance.profile.dark);
    }

    #[test]
    fn gallery_actions_are_independent_of_labels() {
        let mut presenter = Presenter::gallery(Gallery::default());
        let view = presenter.present();
        assert!(view.undo.activation.is_none());
        let Content::Gallery {
            mut appearance,
            task,
            discard,
            ..
        } = view.content
        else {
            unreachable!()
        };
        assert!(discard.activation.is_none());
        presenter.activate(view.modes[1].activation.expect("source"));
        let themes = &mut appearance.schemes.controls;
        themes[1].label = themes[0].label;
        assert_ne!(themes[0].id, themes[1].id);
        presenter.activate(themes[1].activation.expect("dark"));
        presenter.activate(task.activation.expect("example"));
        let updated = presenter.present();
        let Content::Gallery {
            appearance,
            task,
            discard,
            ..
        } = updated.content
        else {
            unreachable!()
        };
        assert!(appearance.profile.dark);
        assert!(matches!(
            appearance.schemes.controls[1].state,
            State::Selected(true)
        ));
        assert!(matches!(task.state, State::Checked(true)));
        presenter.activate(discard.activation.expect("discard example"));
        let reset = presenter.present();
        assert!(matches!(reset.modes[0].state, State::Selected(true)));
        let Content::Gallery {
            task,
            discard,
            appearance,
            ..
        } = reset.content
        else {
            unreachable!()
        };
        assert!(appearance.profile.dark);
        assert!(matches!(task.state, State::Checked(false)));
        assert!(discard.activation.is_none());
    }
}
