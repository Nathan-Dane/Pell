use super::{BorderPolicy, BorderRole, Color, ColorScheme, Stroke, SurfaceRole, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlRole {
    Normal,
    Selected,
    Affirmative,
    Destructive,
    Discard,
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
    pub hover_foreground: Option<Color>,
    pub pressed_foreground: Option<Color>,
    pub border: Option<Stroke>,
    /// Painted inside the control's reserved border.
    pub focus: Option<Stroke>,
}

impl Theme {
    pub fn menu_row(self, role: ControlRole) -> ControlRecipe {
        use ControlRole::*;

        let mut face = self.control(match role {
            Normal => Quiet,
            _ => role,
        });
        face.radius = self.surface(SurfaceRole::Menu).geometry.inner_radius();
        if role == Destructive {
            face.hover = face.fill;
            face.fill.alpha = 0.;
            face.hover_foreground = None;
        }
        face
    }

    pub fn control(self, role: ControlRole) -> ControlRecipe {
        use ControlRole::*;

        let p = self.palette();
        let opaque = Color::opaque;
        let white = opaque(0xffffff);
        let transparent = Color::new(p.ink, 0.);
        let mut recipe = ControlRecipe {
            radius: self.shape.control_radius,
            fill: transparent,
            hover: self.themed_color(0x0000000d, 0xffffff12),
            pressed: self.themed_color(0x00000019, 0xffffff21),
            foreground: opaque(p.ink),
            hover_foreground: None,
            pressed_foreground: None,
            border: None,
            focus: Some(self.focus_ring().stroke),
        };
        match role {
            Checkbox => {
                recipe.hover = opaque(p.hover);
                recipe.pressed = opaque(p.pressed);
                return recipe;
            }
            Quiet => return recipe,
            InlineAffirmative => {
                recipe.foreground = opaque(p.accent);
                recipe.pressed_foreground = Some(self.strong());
                recipe.hover_foreground = Some(self.strong());
                recipe.hover = self.current();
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
                recipe.fill = self.themed_color(0x00000005, 0xffffff0d);
                recipe.hover = self.themed_color(0x0000000f, 0xffffff1a);
            }
            Selected => {
                recipe.fill = self.current();
                recipe.foreground = opaque(p.accent);
                recipe.pressed_foreground = Some(self.strong());
                recipe.hover_foreground = Some(self.strong());
            }
            Destructive => {
                recipe.fill = self.themed_color(0xac243b10, 0xf8698124);
                recipe.foreground = opaque(p.danger);
                recipe.hover = self.themed_color(0xb1274123, 0x9e243cff);
                if self.scheme == ColorScheme::Dark {
                    recipe.hover_foreground = Some(white);
                }
                recipe.pressed = opaque(0x8b192e);
                recipe.pressed_foreground = Some(white);
            }
            Discard => {
                recipe.fill = self.themed_color(0xa0243aff, 0xae2943ff);
                recipe.foreground = white;
                recipe.hover = opaque(0x8b192e);
                recipe.pressed = recipe.hover;
            }
            Affirmative => {
                recipe.fill = opaque(p.accent_solid);
                recipe.hover = opaque(p.accent_solid_over);
                recipe.pressed = Color::hex(0x00000019).over(p.accent_solid_over);
                recipe.foreground = opaque(p.on_accent_solid);
            }
        }
        if matches!(role, Affirmative | Discard) {
            recipe.focus = recipe.focus.map(|stroke| Stroke {
                color: white,
                ..stroke
            });
        }
        recipe.border = match (self.borders, role) {
            (BorderPolicy::Subtle, Normal)
            | (BorderPolicy::Defined | BorderPolicy::HighContrast, _) => {
                self.border(BorderRole::Control)
            }
            _ => None,
        };
        if self.borders == BorderPolicy::HighContrast && matches!(role, Affirmative | Discard) {
            recipe.border = recipe.border.map(|stroke| Stroke {
                color: white,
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
    fn standalone_edges_and_focus_follow_policy_without_changing_shape() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for role in [
                ControlRole::Normal,
                ControlRole::Selected,
                ControlRole::Affirmative,
                ControlRole::Destructive,
                ControlRole::Discard,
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
                    (
                        BorderPolicy::Subtle,
                        (role == ControlRole::Normal)
                            .then_some(theme.themed_color(0x00000021, 0xffffff24).alpha),
                    ),
                    (BorderPolicy::Defined, Some(0.40)),
                    (BorderPolicy::Minimal, None),
                    (BorderPolicy::HighContrast, Some(1.)),
                ] {
                    let face = Theme { borders, ..theme }.control(role);
                    assert_eq!(face.border.map(|edge| edge.color.alpha), alpha);
                    if borders == BorderPolicy::HighContrast
                        && !matches!(role, ControlRole::Affirmative | ControlRole::Discard)
                    {
                        assert_eq!(
                            face.focus,
                            Some(Stroke {
                                color: theme.strong(),
                                width: 2.
                            })
                        );
                    } else {
                        assert_eq!(face.focus, baseline.focus);
                    }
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
        for (scheme, underlay) in [
            (ColorScheme::Light, 0xfdfdfd),
            (ColorScheme::Dark, 0x2b2b2b),
        ] {
            let theme = Theme {
                scheme,
                borders: BorderPolicy::HighContrast,
                ..Theme::default()
            };
            let selected = theme.control(ControlRole::Selected);
            assert_eq!(selected.fill, theme.current());
            contrast(
                selected.foreground.rgb,
                super::super::tests::composite(selected.fill, underlay),
                4.5,
            );
            for role in [ControlRole::Quiet, ControlRole::InlineAffirmative] {
                let face = theme.control(role);
                assert_eq!(face.fill.alpha, 0.);
                assert_eq!(face.border, None);
                assert!(face.focus.is_some());
            }
        }
    }

    #[test]
    fn neutral_quiet_and_action_faces_use_the_final_tokens() {
        for (scheme, neutral, neutral_over, rule, hover, press, current, action, affirmative) in [
            (
                ColorScheme::Light,
                0x00000005,
                0x0000000f,
                0x00000021,
                0x0000000d,
                0x00000019,
                0x0078701c,
                0x00655fff,
                [0x007870ff, 0x006861ff, 0x005e57ff],
            ),
            (
                ColorScheme::Dark,
                0xffffff0d,
                0xffffff1a,
                0xffffff24,
                0xffffff12,
                0xffffff21,
                0x2fc4b62b,
                0x66dbcdff,
                [0x00766eff, 0x007f76ff, 0x00736aff],
            ),
        ] {
            let theme = Theme {
                scheme,
                ..Theme::default()
            };
            let normal = theme.control(ControlRole::Normal);
            assert_eq!(normal.fill, Color::hex(neutral));
            assert_eq!(normal.hover, Color::hex(neutral_over));
            assert_eq!(normal.pressed, Color::hex(press));
            assert_eq!(
                normal.border.expect("normal contour").color,
                Color::hex(rule)
            );

            let quiet = theme.menu_row(ControlRole::Normal);
            assert_eq!(quiet.radius, 7.);
            assert_eq!(quiet.fill.alpha, 0.);
            assert_eq!(quiet.hover, Color::hex(hover));
            assert_eq!(quiet.pressed, Color::hex(press));
            assert_eq!(quiet.border, None);

            let inline = theme.menu_row(ControlRole::InlineAffirmative);
            assert_eq!(inline.foreground, Color::hex(action));
            assert_eq!(inline.hover, Color::hex(current));
            assert_eq!(inline.fill.alpha, 0.);
            assert_eq!(inline.border, None);

            let selected = theme.menu_row(ControlRole::Selected);
            assert_eq!(selected.fill, Color::hex(current));
            assert_eq!(selected.foreground, Color::hex(action));
            assert_eq!(selected.border, None);

            let primary = theme.control(ControlRole::Affirmative);
            assert_eq!(
                [primary.fill, primary.hover, primary.pressed],
                affirmative.map(Color::hex)
            );
            assert_eq!(primary.border, None);

            let loss = theme.menu_row(ControlRole::Destructive);
            assert_eq!(loss.fill.alpha, 0.);
            assert_eq!(loss.pressed, Color::opaque(0x8b192e));
            assert_eq!(loss.pressed_foreground, Some(Color::opaque(0xffffff)));

            let checkbox = theme.control(ControlRole::Checkbox);
            assert_eq!(checkbox.hover, Color::opaque(theme.palette().hover));
            assert_eq!(checkbox.pressed, Color::opaque(theme.palette().pressed));
            assert_eq!(checkbox.border, None);
        }
    }
}
