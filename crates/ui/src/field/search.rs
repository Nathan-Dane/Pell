//! The one search face: a magnifier and text on a quiet wash, with a thin edge
//! while it has focus. Files and the lists in header menus share it.
//! The [`TextField`] inside still owns its text, focus, input method and
//! accessible node. File names keep the bordered field.
use super::TextField;
use crate::{ButtonKind, Palette, icon::lead, surfaces};
use gpui::{
    Context, Div, Entity, FocusHandle, MouseButton, RenderOnce, Stateful, Window, div, prelude::*,
    px, rgb,
};
use pell_design::{
    appearance::{BorderPolicy, BorderRole, Stroke, Theme},
    placement::browser::{self, LocationRow, SEARCH_FOCUS_OUTSIDE, TOOL_RADIUS},
};
use pell_views::{presentation::field::Field, tool::Tool};

pub(crate) const TEXT_SIZE: f32 = 12.;

/// Where the parts sit inside the face. The input takes the width between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    height: f32,
    icon_left: f32,
    icon_top: f32,
    input_left: f32,
    input_right: f32,
}

impl Fit {
    /// Follow a search that Design placed, including its room for Clear.
    pub(crate) fn placed(search: &browser::Search) -> Self {
        let field = search.field;
        Self {
            height: field.height,
            icon_left: search.icon.left - field.left,
            icon_top: search.icon.top - field.top,
            input_left: search.input.left - field.left,
            input_right: field.right() - search.input.right(),
        }
    }

    /// The Files search without Clear, at any width.
    pub(crate) fn standard() -> Self {
        let files = browser::place((1000., 1000.), 0., browser::DEFAULT_WIDTH);
        Self::placed(&files.contents(LocationRow::Hidden, false).search)
    }

    pub(crate) fn height(self) -> f32 {
        self.height
    }
}

/// Start the input for a search face, with the text size that the face expects.
pub(crate) fn input(model: Field, window: &mut Window, cx: &mut Context<TextField>) -> TextField {
    TextField::new(model, window, cx).with_text_size(px(TEXT_SIZE))
}

pub(crate) struct Search {
    pub id: &'static str,
    /// The input's accessible name.
    pub label: &'static str,
    /// Shown while there is neither committed nor composed text.
    pub hint: &'static str,
    pub fit: Fit,
}

impl Search {
    /// Fills its parent's width unless the host places it. A face that is not
    /// live keeps its look without focus, input or an accessible node.
    pub(crate) fn face(
        self,
        field: &Entity<TextField>,
        live: bool,
        p: Palette,
        cx: &gpui::App,
    ) -> Stateful<Div> {
        let fit = self.fit;
        let secondary = p.theme.files_secondary().rgb;
        let input = if live {
            let input = TextField::element(field, self.id, self.label, p, false, cx);
            fit.bare(input).into_any_element()
        } else {
            fit.bare(TextField::paint_only(field, p, cx))
                .into_any_element()
        };
        let hint = field.read(cx).blank().then(|| {
            fit.input(div())
                .flex()
                .items_center()
                .text_size(px(TEXT_SIZE))
                .text_color(rgb(secondary))
                .child(
                    div()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(self.hint.into())),
                )
        });
        let target = field.clone();
        div()
            .id((self.id, 0_usize))
            .relative()
            .flex_none()
            .w_full()
            .h(px(fit.height))
            .rounded(px(TOOL_RADIUS))
            .bg(surfaces::color(p.theme.control(ButtonKind::Quiet).hover))
            // The magnifier and padding belong to the input, so a press there
            // starts typing. A press on the text has already taken focus.
            .when(live, |face| {
                face.cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.prevent_default();
                        target.update(cx, |field, cx| {
                            if !field.focus.is_focused(window) {
                                field.begin_input(window, cx);
                            }
                        });
                    })
            })
            .child(
                div()
                    .absolute()
                    .left(px(fit.icon_left))
                    .top(px(fit.icon_top))
                    .child(lead(Tool::SearchFiles.icon(), secondary)),
            )
            .children(hint)
            .child(input)
            .child(Edge {
                focus: live.then(|| field.read(cx).focus.clone()),
                theme: p.theme,
            })
    }
}

impl Fit {
    fn input<E: Styled>(self, element: E) -> E {
        element
            .absolute()
            .left(px(self.input_left))
            .right(px(self.input_right))
            .top_0()
            .w_auto()
            .h(px(self.height))
    }

    /// Strip a text field down to its text, which the face surrounds.
    fn bare<E: Styled>(self, field: E) -> E {
        self.input(field)
            .border_0()
            .px_0()
            .rounded(px(0.))
            .bg(gpui::transparent_black())
            .shadow(Vec::new())
    }
}

/// Reads focus when it renders, so a host needs no window to build the face.
#[derive(IntoElement)]
struct Edge {
    focus: Option<FocusHandle>,
    theme: Theme,
}

impl RenderOnce for Edge {
    fn render(self, window: &mut Window, _: &mut gpui::App) -> impl IntoElement {
        let focused = self.focus.is_some_and(|focus| focus.is_focused(window));
        div().absolute().inset_0().children(
            edge(self.theme, focused).map(|edge| surfaces::outside_edge(TOOL_RADIUS, edge)),
        )
    }
}

/// The line outside the face while it has focus. High contrast keeps one at
/// rest. Otherwise the wash alone marks the field.
fn edge(theme: Theme, focused: bool) -> Option<Stroke> {
    let stroke = if focused {
        theme.focus_ring().stroke
    } else if theme.borders == BorderPolicy::HighContrast {
        theme.border(BorderRole::Field)?
    } else {
        return None;
    };
    Some(Stroke {
        width: SEARCH_FOCUS_OUTSIDE,
        ..stroke
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_design::appearance::ColorScheme;

    #[test]
    fn every_search_has_the_files_measurements_at_any_width() {
        let standard = Fit::standard();
        assert_eq!(standard.height(), 30.);
        assert_eq!((standard.icon_left, standard.icon_top), (8., 7.));
        assert_eq!((standard.input_left, standard.input_right), (30., 8.));
        for client in [430., 735., 5120.] {
            for saved in [210., 274., 420.] {
                let files = browser::place((client, 720.), 0., saved);
                for location in [LocationRow::Hidden, LocationRow::CurrentWithBack] {
                    let place = |clear| Fit::placed(&files.contents(location, clear).search);
                    assert_eq!(place(false), standard);
                    // Clear only takes room from the end of the text.
                    assert_eq!(
                        place(true),
                        Fit {
                            input_right: 42.,
                            ..standard
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn the_search_has_one_thin_edge_when_focused_and_in_high_contrast() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for borders in [
                BorderPolicy::Subtle,
                BorderPolicy::Defined,
                BorderPolicy::Minimal,
                BorderPolicy::HighContrast,
            ] {
                let theme = Theme {
                    scheme,
                    borders,
                    ..Theme::default()
                };
                let focused = edge(theme, true).expect("focus ring");
                assert_eq!(focused.width, 1.);
                assert_eq!(focused.color, theme.focus_ring().stroke.color);
                let rest = edge(theme, false);
                if borders == BorderPolicy::HighContrast {
                    let rest = rest.expect("high contrast edge");
                    assert_eq!(rest.width, 1.);
                    assert_eq!(rest.color.rgb, theme.palette().ink);
                } else {
                    assert_eq!(rest, None);
                }
            }
        }
    }
}
