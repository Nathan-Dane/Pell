//! Bind the portable appearance controls to native buttons and surface recipes.
use super::patterns::{self, Key};
use crate::{ButtonKind, Host, Palette, Screen, button, controls::keyboard_cue, modal};
use gpui::{Context, Div, ElementId, Role, ScrollHandle, Stateful, div, prelude::*, px, rgb};
use pell_design::appearance::{BorderPolicy, ColorScheme, ElevationPolicy, ShapeProfile, Theme};
use pell_views::presentation::gallery_appearance::{
    Appearance, Borders, Elevation, Group, OPAQUE_FALLBACK, Profile, Shape,
};

pub(crate) fn theme(profile: Profile) -> Theme {
    Theme {
        scheme: if profile.dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        },
        borders: match profile.borders {
            Borders::Subtle => BorderPolicy::Subtle,
            Borders::Defined => BorderPolicy::Defined,
            Borders::Minimal => BorderPolicy::Minimal,
            Borders::HighContrast => BorderPolicy::HighContrast,
        },
        shape: match profile.shape {
            Shape::Rounded => ShapeProfile::default(),
            Shape::Square => ShapeProfile {
                control_radius: 0.,
                surface_radius: 0.,
                dialog_radius: 0.,
            },
        },
        elevation: match profile.elevation {
            Elevation::Raised => ElevationPolicy::Raised,
            Elevation::Flat => ElevationPolicy::Flat,
        },
        ..Theme::default()
    }
}

impl Host {
    pub(super) fn gallery_appearance(
        &mut self,
        p: Palette,
        appearance: Appearance,
        reveal: Option<Key>,
        scroll: &ScrollHandle,
        serial: u64,
        cx: &Context<Self>,
    ) -> Div {
        let reset_target = appearance.schemes.controls[0].id;
        let schemes = self.appearance_group(p, appearance.schemes, reveal, scroll, cx);
        let borders = self.appearance_group(p, appearance.borders, reveal, scroll, cx);
        let shapes = self.appearance_group(p, appearance.shapes, reveal, scroll, cx);
        let elevations = self.appearance_group(p, appearance.elevations, reveal, scroll, cx);
        let item = appearance.reset;
        let reset_key = (item.id.0, appearance.revision);
        let reset = button(
            false,
            cx,
            p,
            reset_key,
            item.label,
            if item.activation.is_some() {
                ButtonKind::Normal
            } else {
                ButtonKind::Disabled
            },
        )
        .max_w_full()
        .whitespace_normal()
        .child(item.label);
        let reset = if let Some(intent) = item.activation {
            let focus = self.button_focus(item.id, cx).clone();
            let current = move |host: &Host| {
                host.dialog.is_none()
                    && host.panel.is_none()
                    && !host.showing_pattern()
                    && matches!(host.sessions.active(), Some(Screen::Example(p)) if p.accepts_appearance_reset(intent))
            };
            let reset = reset.capture_any_mouse_down(cx.listener(move |host, _, window, _| {
                if !current(host) {
                    window.prevent_default();
                }
            }));
            let reset = keyboard_cue(reset, self.tab_navigation, p, ButtonKind::Normal, &focus);
            self.guarded_action(
                reset,
                modal::Target::Gallery(serial, Key::Control(reset_key)),
                &focus,
                cx,
                move |host, window, cx| {
                    if current(host) {
                        host.activate(item.id, intent, window, cx);
                        if let Some(focus) = host.buttons.get(&reset_target) {
                            window.focus(focus, cx);
                        }
                    }
                },
            )
        } else {
            reset
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .child(schemes)
            .child(borders)
            .child(shapes)
            .child(elevations)
            .child(appearance_label(p).child(material_status()))
            .child(
                div()
                    .flex()
                    .child(reset)
                    .when(reveal == Some(Key::Control(item.id)), |row| {
                        patterns::reveal_control(row, 0, scroll)
                    }),
            )
    }

    fn appearance_group<const N: usize>(
        &mut self,
        p: Palette,
        group: Group<N>,
        reveal: Option<Key>,
        scroll: &ScrollHandle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = (ElementId::from("appearance-group"), group.controls[0].id.0);
        use crate::controls::{Face, panel};
        let mut row = panel::choice(p).flex_wrap().max_w_full();
        let radius = (p.theme.shape.control_radius - panel::INSET).max(0.);
        for (index, item) in group.controls.into_iter().enumerate() {
            if reveal == Some(Key::Control(item.id)) {
                row = patterns::reveal_control(row, index, scroll);
            }
            let selected = matches!(item.state, pell_views::presentation::State::Selected(true));
            let face = self
                .tracked_button(p, item, Face::Label, cx)
                .rounded(px(radius))
                .max_w_full()
                .whitespace_normal()
                .when(selected, |face| {
                    panel::indicator(face, p).text_color(rgb(panel::chosen(p)))
                });
            row = row.child(face);
        }
        div()
            .id(id)
            .role(Role::Group)
            .aria_label(group.label)
            .flex()
            .flex_col()
            .gap_1()
            .child(appearance_label(p).child(group.label))
            .child(div().flex().child(row))
    }
}

fn appearance_label(p: Palette) -> Div {
    div()
        .whitespace_normal()
        .text_size(px(pell_design::LABEL_SIZE))
        .text_color(rgb(p.quiet))
}

fn material_status() -> gpui::Text {
    gpui::text!(id = "appearance-material-status", OPAQUE_FALLBACK)
}

#[test]
fn gallery_material_status_exposes_the_fallback_as_a_named_label() {
    use gpui::{Element, accesskit};

    let text = material_status();
    assert_eq!(
        text.id(),
        Some(&ElementId::from("appearance-material-status"))
    );
    assert_eq!(text.a11y_role(), Some(Role::Label));
    let mut node = accesskit::Node::new(Role::Label);
    text.write_a11y_info(&mut node);
    assert_eq!(node.value(), Some(OPAQUE_FALLBACK));
}

#[test]
fn gallery_profile_reaches_islands_and_decisions_through_the_shared_recipes() {
    use crate::{effective_palette, surfaces};
    use pell_design::appearance::SurfaceRole;
    use pell_views::presentation::{Content, Gallery, Presenter};

    fn appearance(presenter: &Presenter) -> Box<Appearance> {
        let Content::Gallery { appearance, .. } = presenter.present().content else {
            unreachable!()
        };
        appearance
    }

    let mut presenter = Presenter::gallery(Gallery::default());
    let controls = appearance(&presenter);
    for item in [
        &controls.schemes.controls[1],
        &controls.borders.controls[3],
        &controls.shapes.controls[1],
        &controls.elevations.controls[1],
    ] {
        presenter.activate(item.activation.expect("available appearance choice"));
    }
    let native = Palette::for_scheme(ColorScheme::Light);
    let p = effective_palette(native, &presenter.present());
    assert_eq!(p.theme.scheme, ColorScheme::Dark);
    assert_eq!(p.theme.borders, BorderPolicy::HighContrast);
    assert_eq!(p.theme.shape.control_radius, 0.);
    assert_eq!(p.theme.elevation, ElevationPolicy::Flat);
    let selected = p.theme.control(ButtonKind::Selected);
    assert_eq!(selected.radius, 0.);
    assert_eq!(
        selected,
        Theme {
            elevation: ElevationPolicy::Raised,
            ..p.theme
        }
        .control(ButtonKind::Selected)
    );
    let mut painted = surfaces::paint_control(div(), selected);
    let shadows = painted
        .style()
        .box_shadow
        .as_deref()
        .expect("selected contour");
    assert!(matches!(shadows, [edge] if edge.inset));

    let default = Palette::for_scheme(ColorScheme::Dark);
    for role in [
        SurfaceRole::Island,
        SurfaceRole::Space,
        SurfaceRole::Menu,
        SurfaceRole::Dialog,
    ] {
        let recipe = surfaces::recipe(p, role);
        let baseline = surfaces::recipe(default, role);
        assert_eq!(recipe.fill, baseline.fill);
        assert_eq!(recipe.geometry.inset, baseline.geometry.inset);
        assert_eq!(recipe.geometry.radius, 0.);
        assert_ne!(recipe.border, baseline.border);
        assert!(recipe.shadow.is_none());
        assert!(recipe.backdrop.is_none());
    }
    presenter.activate(appearance(&presenter).reset.activation.expect("reset"));
    assert_eq!(
        effective_palette(native, &presenter.present()).theme,
        Theme::default()
    );
}
