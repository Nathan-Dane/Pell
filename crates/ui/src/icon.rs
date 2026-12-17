use super::Palette;
use gpui::{
    Context, Div, LineCap, LineJoin, PathBuilder, PathStyle, Render, Stateful, StrokeOptions,
    Window, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::CONTROL_HEIGHT;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Note,
    Source,
    Undo,
    Redo,
}

struct Hint(Palette, &'static str);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(self.0.ink))
            .text_color(rgb(self.0.paper))
            .text_size(px(pell_design::LABEL_SIZE))
            .rounded(px(pell_design::CONTROL_RADIUS))
            .px_2()
            .py_1()
            .child(self.1)
    }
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
        const SIDE: f32 = 18.;
        const SCALE: f32 = SIDE / 24.;
        let glyph = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |x: f32, y: f32| {
                    let x = if matches!(self, Self::Redo) {
                        24. - x
                    } else {
                        x
                    };
                    bounds.origin + point(px(x * SCALE), px(y * SCALE))
                };
                let mut path = PathBuilder::stroke(px(1.6 * SCALE)).with_style(PathStyle::Stroke(
                    StrokeOptions {
                        line_width: 1.6 * SCALE,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Default::default()
                    },
                ));
                match self {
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
                let color = if enabled { p.ink } else { p.disabled };
                window.paint_path(path.build().expect("fixed control icon"), rgb(color));
            },
        )
        .size(px(SIDE));
        button
            .px_0()
            .size(px(CONTROL_HEIGHT))
            .flex_none()
            .tooltip(move |_, cx| cx.new(|_| Hint(p, label)).into())
            .child(glyph)
    }
}
