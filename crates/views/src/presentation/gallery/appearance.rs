//! Portable state and controls for the gallery's appearance lab.
use crate::{
    presentation::{Action, Control, State},
    tool::Tool,
};

mod labels {
    pub(super) use super::super::en::{DARK, LIGHT};
    pub(super) const COLOR_SCHEME: &str = "Color scheme";
    pub(super) const BORDERS: &str = "Borders";
    pub(super) const SUBTLE: &str = "Subtle";
    pub(super) const DEFINED: &str = "Defined";
    pub(super) const MINIMAL: &str = "Minimal";
    pub(super) const HIGH_CONTRAST: &str = "High contrast";
    pub(super) const SHAPE: &str = "Shape";
    pub(super) const ROUNDED: &str = "Rounded";
    pub(super) const SQUARE: &str = "Square";
    pub(super) const ELEVATION: &str = "Elevation";
    pub(super) const RAISED: &str = "Raised";
    pub(super) const FLAT: &str = "Flat";
    pub(super) const RESET: &str = "Restore default appearance";
    pub const OPAQUE_FALLBACK: &str = "Material: opaque fallback";
}

pub use labels::OPAQUE_FALLBACK;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Borders {
    #[default]
    Subtle,
    Defined,
    Minimal,
    HighContrast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Rounded,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Elevation {
    #[default]
    Raised,
    Flat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub dark: bool,
    pub borders: Borders,
    pub shape: Shape,
    pub elevation: Elevation,
}

pub struct Appearance {
    pub profile: Profile,
    /// Retires a held reset when any appearance choice changes.
    pub revision: usize,
    pub schemes: Group<2>,
    pub borders: Group<4>,
    pub shapes: Group<2>,
    pub elevations: Group<2>,
    pub reset: Control,
}

pub struct Group<const N: usize> {
    pub label: &'static str,
    pub controls: [Control; N],
}

#[derive(Clone, Copy)]
pub(in crate::presentation) enum Change {
    Dark(bool),
    Borders(Borders),
    Shape(Shape),
    Elevation(Elevation),
    Reset(usize),
}

#[derive(Default)]
pub(in crate::presentation) struct Lab {
    profile: Profile,
    revision: usize,
}

impl Lab {
    pub(in crate::presentation) fn accepts_reset(&self, revision: usize) -> bool {
        self.revision == revision && self.profile != Profile::default()
    }

    pub(super) fn activate(&mut self, change: Change) {
        let before = self.profile;
        match change {
            Change::Dark(value) => self.profile.dark = value,
            Change::Borders(value) => self.profile.borders = value,
            Change::Shape(value) => self.profile.shape = value,
            Change::Elevation(value) => self.profile.elevation = value,
            Change::Reset(revision) if self.accepts_reset(revision) => {
                self.profile = Profile::default();
            }
            Change::Reset(_) => {}
        }
        if self.profile != before {
            self.revision += 1;
        }
    }

    pub(super) fn present(&self) -> Appearance {
        use Borders::*;
        use Elevation::*;
        use Shape::*;

        let profile = self.profile;
        Appearance {
            profile,
            revision: self.revision,
            schemes: with_tools(
                [Tool::Light, Tool::Dark],
                choices(
                    labels::COLOR_SCHEME,
                    profile.dark,
                    Change::Dark,
                    [
                        ("light", labels::LIGHT, false),
                        ("dark", labels::DARK, true),
                    ],
                ),
            ),
            borders: choices(
                labels::BORDERS,
                profile.borders,
                Change::Borders,
                [
                    ("border-subtle", labels::SUBTLE, Subtle),
                    ("border-defined", labels::DEFINED, Defined),
                    ("border-minimal", labels::MINIMAL, Minimal),
                    ("border-high-contrast", labels::HIGH_CONTRAST, HighContrast),
                ],
            ),
            shapes: choices(
                labels::SHAPE,
                profile.shape,
                Change::Shape,
                [
                    ("shape-rounded", labels::ROUNDED, Rounded),
                    ("shape-square", labels::SQUARE, Square),
                ],
            ),
            elevations: choices(
                labels::ELEVATION,
                profile.elevation,
                Change::Elevation,
                [
                    ("elevation-raised", labels::RAISED, Raised),
                    ("elevation-flat", labels::FLAT, Flat),
                ],
            ),
            reset: Control::new(
                "reset-appearance",
                labels::RESET,
                State::Normal,
                self.accepts_reset(self.revision)
                    .then_some(Action::Appearance(Change::Reset(self.revision))),
            ),
        }
    }
}

fn with_tools<const N: usize>(tools: [Tool; N], mut group: Group<N>) -> Group<N> {
    for (control, tool) in group.controls.iter_mut().zip(tools) {
        control.tool = Some(tool);
    }
    group
}

fn choices<T: PartialEq, const N: usize>(
    label: &'static str,
    selected: T,
    change: impl Fn(T) -> Change,
    items: [(&'static str, &'static str, T); N],
) -> Group<N> {
    Group {
        label,
        controls: items.map(|(id, label, value)| {
            Control::new(
                id,
                label,
                State::Selected(value == selected),
                Some(Action::Appearance(change(value))),
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{Content, Gallery, Presenter};

    fn gallery(presenter: &Presenter) -> (Box<Appearance>, Control, Control) {
        let Content::Gallery {
            appearance,
            task,
            discard,
            ..
        } = presenter.present().content
        else {
            unreachable!()
        };
        (appearance, task, discard)
    }

    #[test]
    fn gallery_appearance_composes_and_survives_example_reset() {
        let mut presenter = Presenter::gallery(Gallery::default());
        let (initial, task, _) = gallery(&presenter);
        assert!(initial.reset.activation.is_none());

        for item in [
            &initial.schemes.controls[1],
            &initial.borders.controls[2],
            &initial.shapes.controls[1],
            &initial.elevations.controls[1],
            &task,
        ] {
            presenter.activate(item.activation.expect("available choice"));
        }
        let (selected, _, discard) = gallery(&presenter);
        assert_eq!(
            selected.profile,
            Profile {
                dark: true,
                borders: Borders::Minimal,
                shape: Shape::Square,
                elevation: Elevation::Flat,
            }
        );
        for (items, selected_index) in [
            (selected.schemes.controls.as_slice(), 1),
            (selected.borders.controls.as_slice(), 2),
            (selected.shapes.controls.as_slice(), 1),
            (selected.elevations.controls.as_slice(), 1),
        ] {
            for (index, item) in items.iter().enumerate() {
                assert!(
                    matches!(item.state, State::Selected(value) if value == (index == selected_index))
                );
                assert!(item.activation.is_some());
            }
        }

        let reset = selected.reset.activation.expect("appearance reset");
        presenter.activate(discard.activation.expect("discard example"));
        let (retained, task, discard) = gallery(&presenter);
        assert_eq!(retained.profile, selected.profile);
        assert!(matches!(task.state, State::Checked(false)));
        assert!(discard.activation.is_none());

        presenter.activate(task.activation.expect("toggle task"));
        assert!(presenter.accepts_appearance_reset(reset));
        presenter.activate(reset);
        let (restored, task, discard) = gallery(&presenter);
        assert_eq!(restored.profile, Profile::default());
        assert!(restored.reset.activation.is_none());
        assert!(matches!(task.state, State::Checked(true)));
        assert!(discard.activation.is_some());
    }

    #[test]
    fn gallery_appearance_reset_rejects_a_stale_intent_even_after_returning_to_the_same_profile() {
        let mut presenter = Presenter::gallery(Gallery::default());
        let (initial, _, _) = gallery(&presenter);
        let dark = initial.schemes.controls[1].activation.expect("dark");
        let light = initial.schemes.controls[0].activation.expect("light");
        presenter.activate(dark);
        let (changed, _, _) = gallery(&presenter);
        let stale = changed.reset.activation.expect("appearance reset");

        presenter.activate(light);
        presenter.activate(dark);
        assert!(!presenter.accepts_appearance_reset(stale));
        presenter.activate(stale);
        let (current, _, _) = gallery(&presenter);
        assert_eq!(current.profile, changed.profile);
        assert!(presenter.accepts_appearance_reset(current.reset.activation.expect("fresh reset")));
    }
}
