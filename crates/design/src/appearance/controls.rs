use super::{BorderPolicy, BorderRole, Color, ColorScheme, Stroke, SurfaceRole, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlRole {
    Normal,
    Selected,
    Affirmative,
    Destructive,
    Disabled,
    Checkbox,
    Quiet,
    InlineAffirmative,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlRecipe {
    pub radius: f32,
    pub fill: Color,
    pub hover: Color,
    pub pressed: Color,
    pub foreground: Color,
    pub border: Option<Stroke>,
    /// Painted inside the control's reserved border.
    pub focus: Option<Stroke>,
}

impl Theme {
    pub fn menu_row(self, role: ControlRole) -> ControlRecipe {
        ControlRecipe {
            radius: self.surface(SurfaceRole::Menu).geometry.inner_radius(),
            ..self.control(role)
        }
    }

    pub fn control(self, role: ControlRole) -> ControlRecipe {
        use ControlRole::*;

        let p = self.palette();
        let opaque = Color::opaque;
        let transparent = Color::new(p.ink, 0.);
        let mut recipe = ControlRecipe {
            radius: self.shape.control_radius,
            fill: transparent,
            hover: opaque(p.hover),
            pressed: opaque(p.pressed),
            foreground: opaque(p.ink),
            border: None,
            focus: Some(self.focus_ring().stroke),
        };
        match role {
            Checkbox | Quiet => return recipe,
            InlineAffirmative => {
                recipe.foreground = opaque(p.accent);
                return recipe;
            }
            Disabled => {
                recipe.foreground = opaque(p.disabled);
                recipe.hover = transparent;
                recipe.pressed = transparent;
                recipe.focus = None;
                return recipe;
            }
            Normal => {
                recipe.fill = match self.scheme {
                    ColorScheme::Light => opaque(p.card),
                    ColorScheme::Dark => Color::new(p.ink, 0.08),
                };
            }
            Selected => {
                recipe.fill = opaque(p.selection);
                recipe.foreground = opaque(p.accent);
            }
            Destructive => {
                recipe.fill = Color::new(p.danger, 0.08);
                recipe.foreground = opaque(p.danger);
            }
            Affirmative => {
                let [fill, hover, pressed] = match self.scheme {
                    ColorScheme::Light => [0x315cbc, p.accent, 0x1c428f],
                    ColorScheme::Dark => [0x345fbc, 0x3968cb, 0x294f9f],
                };
                recipe.fill = opaque(fill);
                recipe.hover = opaque(hover);
                recipe.pressed = opaque(pressed);
                recipe.foreground = opaque(crate::LIGHT.on_accent);
                recipe.focus = recipe.focus.map(|stroke| Stroke {
                    color: recipe.foreground,
                    ..stroke
                });
            }
        }
        recipe.border = self.border(BorderRole::Control);
        if role == Affirmative && self.borders == BorderPolicy::HighContrast {
            recipe.border = recipe.border.map(|stroke| Stroke {
                color: recipe.foreground,
                ..stroke
            });
        }
        recipe
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{appearance::ShapeProfile, tests::contrast};

    #[test]
    fn standalone_edges_follow_policy_without_changing_focus_or_shape() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for role in [
                ControlRole::Normal,
                ControlRole::Selected,
                ControlRole::Affirmative,
                ControlRole::Destructive,
            ] {
                let theme = Theme {
                    scheme,
                    shape: ShapeProfile {
                        control_radius: 11.,
                        ..ShapeProfile::default()
                    },
                    ..Theme::default()
                };
                let baseline = theme.control(role);
                for (borders, alpha) in [
                    (BorderPolicy::Subtle, Some(0.14)),
                    (BorderPolicy::Defined, Some(0.40)),
                    (BorderPolicy::Minimal, None),
                    (BorderPolicy::HighContrast, Some(1.)),
                ] {
                    let face = Theme { borders, ..theme }.control(role);
                    assert_eq!(face.border.map(|edge| edge.color.alpha), alpha);
                    assert_eq!(face.focus, baseline.focus);
                    assert_eq!(face.fill, baseline.fill);
                    assert_eq!(face.radius, 11.);
                }
            }
        }
    }

    #[test]
    fn affirmative_foreground_and_focus_contrast_in_each_press_state() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let face = Theme {
                scheme,
                ..Theme::default()
            }
            .control(ControlRole::Affirmative);
            let focus = face.focus.expect("enabled focus");
            for fill in [face.fill, face.hover, face.pressed] {
                contrast(face.foreground.rgb, fill.rgb, 4.5);
                contrast(focus.color.rgb, fill.rgb, 3.);
            }
        }
    }

    #[test]
    fn selected_tint_has_readable_labels_and_quiet_faces_have_no_idle_chrome() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let theme = Theme {
                scheme,
                borders: BorderPolicy::HighContrast,
                ..Theme::default()
            };
            let selected = theme.control(ControlRole::Selected);
            assert_ne!(selected.fill.rgb, theme.palette().card);
            contrast(selected.foreground.rgb, selected.fill.rgb, 4.5);
            for role in [ControlRole::Quiet, ControlRole::InlineAffirmative] {
                let face = theme.control(role);
                assert_eq!(face.fill.alpha, 0.);
                assert_eq!(face.border, None);
                assert!(face.focus.is_some());
            }
        }
    }
}
