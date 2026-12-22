use super::Palette;
use gpui::{
    Context, Div, LineCap, LineJoin, PathBuilder, PathStyle, Render, Stateful, StrokeOptions,
    Window, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::CONTROL_HEIGHT;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    New,
    Note,
    Source,
    Undo,
    Redo,
}

struct Hint(Palette, &'static str);

impl Render for Hint {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        pointer_hint(self.0, Some(self.1), window)
    }
}

/// The widest a hint can be before its text wraps.
pub(super) const HINT_WIDTH: f32 = 280.;

/// A tooltip's face, hidden while the keyboard is in use. GPUI keeps the
/// tooltip under a resting pointer, where it could cover a focused row's hint.
pub(super) fn pointer_hint(p: Palette, text: Option<impl IntoElement>, window: &Window) -> Div {
    let text = text.filter(|_| !window.last_input_was_keyboard());
    div().children(text.map(|text| hint_face(p, text)))
}

pub(super) fn hint_face(p: Palette, text: impl IntoElement) -> Div {
    div()
        .bg(rgb(p.ink))
        .text_color(rgb(p.paper))
        .text_size(px(pell_design::LABEL_SIZE))
        .rounded(px(pell_design::CONTROL_RADIUS))
        .max_w(px(HINT_WIDTH))
        .whitespace_normal()
        .px_2()
        .py_1()
        .child(text)
}

impl Icon {
    // The existing button owns focus, input and the accessible action name.
    pub(super) fn decorate(
        self,
        button: Stateful<Div>,
        p: Palette,
        label: &'static str,
        enabled: bool,
    ) -> Stateful<Div> {
        self.face(button, p, enabled)
            .tooltip(move |_, cx| cx.new(|_| Hint(p, label)).into())
    }

    /// Size the button and draw its glyph without adding any interaction.
    pub(super) fn face(self, button: Stateful<Div>, p: Palette, enabled: bool) -> Stateful<Div> {
        let side = if matches!(self, Self::New) { 20. } else { 18. };
        let scale = side / 24.;
        let glyph = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |x: f32, y: f32| {
                    let x = if matches!(self, Self::Redo) {
                        24. - x
                    } else {
                        x
                    };
                    bounds.origin + point(px(x * scale), px(y * scale))
                };
                let mut path = PathBuilder::stroke(px(1.6 * scale)).with_style(PathStyle::Stroke(
                    StrokeOptions {
                        line_width: 1.6 * scale,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Default::default()
                    },
                ));
                match self {
                    Self::New => {
                        path.move_to(at(4., 12.));
                        path.line_to(at(20., 12.));
                        path.move_to(at(12., 4.));
                        path.line_to(at(12., 20.));
                    }
                    Self::Note => {
                        path.move_to(at(3., 21.));
                        path.line_to(at(4., 16.));
                        path.line_to(at(17., 3.));
                        path.curve_to(at(19., 3.), at(18., 2.));
                        path.line_to(at(21., 5.));
                        path.curve_to(at(21., 7.), at(22., 6.));
                        path.line_to(at(8., 20.));
                        path.line_to(at(3., 21.));
                        path.move_to(at(15., 5.));
                        path.line_to(at(19., 9.));
                    }
                    Self::Source => {
                        for (y, end) in [(5., 21.), (12., 21.), (19., 15.)] {
                            path.move_to(at(3., y));
                            path.line_to(at(end, y));
                        }
                    }
                    Self::Undo | Self::Redo => {
                        path.move_to(at(9., 5.));
                        path.line_to(at(3., 11.));
                        path.line_to(at(9., 17.));
                        path.move_to(at(4., 11.));
                        path.line_to(at(14., 11.));
                        path.curve_to(at(21., 19.), at(21., 11.));
                    }
                }
                let color = if !enabled {
                    p.disabled
                } else if matches!(self, Self::New) {
                    p.accent
                } else {
                    p.ink
                };
                window.paint_path(path.build().expect("fixed control icon"), rgb(color));
            },
        )
        .size(px(side));
        button
            .px_0()
            .size(px(CONTROL_HEIGHT))
            .flex_none()
            .child(glyph)
    }
}
