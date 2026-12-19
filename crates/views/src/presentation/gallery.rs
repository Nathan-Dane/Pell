pub mod appearance;
pub mod documents;
mod en;
pub mod find;
pub mod library;
pub(crate) mod patterns;
pub(crate) mod review;

use super::{Action, Content, Control, Presentation, State, modes};

#[derive(Default)]
pub struct Gallery {
    pub(super) appearance: appearance::Lab,
    pub source: bool,
    pub done: bool,
}

impl Gallery {
    pub(super) const TITLE: &str = en::TITLE;

    pub(super) fn activate(&mut self, action: Action) {
        match action {
            Action::Source(None, value) => self.source = value,
            Action::Appearance(change) => self.appearance.activate(change),
            Action::ExampleTask => self.done = !self.done,
            Action::DiscardExample => {
                self.source = false;
                self.done = false;
            }
            _ => {}
        }
    }

    pub(super) fn present(&self) -> Presentation {
        Presentation {
            new_note: None,
            identity: None,
            status_is_refusal: false,
            notice: None,
            modes: modes(self.source, None),
            undo: Control::new("undo", crate::en::UNDO, State::Normal, None),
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
                    (self.source || self.done).then_some(Action::DiscardExample),
                ),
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
