use super::Palette;
use gpui::{
    App, Context, Div, IndentAdjustment, LineCap, LineFragment, LineJoin, PathBuilder, PathStyle,
    Render, SharedString, Stateful, StrokeOptions, Window, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::CONTROL_HEIGHT;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    New,
    Note,
    Source,
    Undo,
    Redo,
}

/// A control's tooltip.
pub(super) struct Hint(pub Palette, pub SharedString);

impl Render for Hint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        pointer_hint(self.0, Some(self.1.to_string()), window, cx)
    }
}

/// The widest a hint can be before its text wraps.
pub(super) const HINT_WIDTH: f32 = 280.;
const HINT_LINE: f32 = 18.;
const HINT_SIDE: f32 = 8.;
const HINT_END: f32 = 4.;
/// Room for shaped text to differ slightly from its measured characters.
const HINT_SLACK: f32 = 2.;
/// How far the pointer can move over its control after the tooltip opens.
const POINTER_TRAVEL: f32 = 40.;

/// Round a length to whole device pixels as GPUI does before layout, with
/// halves toward zero. Heights here are not negative.
pub(super) fn device_length(value: f32, scale: f32) -> i32 {
    (value * scale - 0.5).ceil() as i32
}

/// The painted size of a hint's lines and its top and bottom edges, in device
/// pixels. At 125% an 18 px line takes 22 device pixels rather than 22.5.
#[derive(Clone, Copy)]
pub(super) struct HintMetrics {
    line: i32,
    edge: i32,
}

impl HintMetrics {
    pub(super) fn at(scale: f32) -> Self {
        Self {
            line: device_length(HINT_LINE, scale),
            edge: device_length(HINT_END, scale),
        }
    }

    /// How many whole lines fit in this many device pixels.
    pub(super) fn capacity(self, room: i32) -> usize {
        ((room - 2 * self.edge).max(0) / self.line) as usize
    }

    #[cfg(test)]
    pub(super) fn height(self, lines: usize) -> i32 {
        lines as i32 * self.line + 2 * self.edge
    }
}

/// Find where the text wraps by adding cached character widths. Callers shape
/// only the lines they show, however long a path is.
pub(super) fn hint_lines(text: &str, window: &Window, cx: &App) -> Vec<Range<usize>> {
    let font = window.text_style().font();
    let mut wrapper = cx
        .text_system()
        .line_wrapper(font, px(pell_design::LABEL_SIZE));
    let width = px(HINT_WIDTH - 2. * HINT_SIDE - HINT_SLACK);
    let mut lines = Vec::new();
    let mut start = 0;
    for part in text.split('\n') {
        let fragments = [LineFragment::text(part)];
        let mut from = start;
        for wrap in wrapper.wrap_line(&fragments, width, IndentAdjustment::NoIndent) {
            lines.push(from..start + wrap.ix);
            from = start + wrap.ix;
        }
        start += part.len();
        lines.push(from..start);
        start += 1;
    }
    lines
}

/// The lines to keep at each end when a tooltip cannot show them all. One
/// line between them marks the gap.
fn elide(lines: usize, capacity: usize) -> Option<[usize; 2]> {
    let kept = capacity.max(3) - 1;
    (lines > kept + 1).then_some([kept - kept / 2, kept / 2])
}

/// A tooltip's face, hidden in an inactive window and while the keyboard is in
/// use. GPUI keeps the tooltip under a resting pointer, where it could cover a
/// focused row's hint. GPUI places it above or below the pointer, so a long
/// one loses its middle to fit there.
pub(super) fn pointer_hint(p: Palette, text: Option<String>, window: &Window, cx: &App) -> Div {
    let shown = window.is_window_active() && !window.last_input_was_keyboard();
    div().children(text.filter(|_| shown).map(|text| {
        let above = f32::from(window.mouse_position().y);
        let below = f32::from(window.viewport_size().height) - above;
        let scale = window.scale_factor();
        let room = (above.max(below) - POINTER_TRAVEL) * scale;
        let capacity = HintMetrics::at(scale).capacity(room.floor() as i32);
        let lines = hint_lines(&text, window, cx);
        let line = |range: &Range<usize>| text[range.clone()].to_owned();
        match elide(lines.len(), capacity) {
            None => hint_face(p, lines.iter().map(line)),
            Some([head, tail]) => hint_face(
                p,
                lines[..head]
                    .iter()
                    .map(line)
                    .chain(["…".to_owned()])
                    .chain(lines[lines.len() - tail..].iter().map(line)),
            ),
        }
    }))
}

/// Paint lines that already fit the hint's width.
pub(super) fn hint_face(p: Palette, lines: impl IntoIterator<Item = String>) -> Div {
    div()
        .bg(rgb(p.ink))
        .shadow(super::surfaces::floating_shadows(p))
        .text_color(rgb(p.paper))
        .text_size(px(pell_design::LABEL_SIZE))
        .line_height(px(HINT_LINE))
        .rounded(px(pell_design::CONTROL_RADIUS))
        .max_w(px(HINT_WIDTH))
        .whitespace_nowrap()
        .px(px(HINT_SIDE))
        .py(px(HINT_END))
        .children(lines.into_iter().map(|line| {
            div()
                .h(px(HINT_LINE))
                .child(gpui::Text::new_inaccessible(line.into()))
        }))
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
            .tooltip(move |_, cx| cx.new(|_| Hint(p, label.into())).into())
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

#[test]
fn a_long_tooltip_keeps_both_ends_within_its_room() {
    assert_eq!(elide(5, 5), None);
    for (lines, capacity) in [(42, 8), (42, 9), (6, 5), (42, 3)] {
        let [head, tail] = elide(lines, capacity).expect("too long");
        assert!(head > 0 && tail > 0);
        assert_eq!(head + 1 + tail, capacity);
    }
    // Whole lines only, and nothing from negative room.
    for scale in [1., 1.1, 1.25, 1.5, 1.75, 2.] {
        let metrics = HintMetrics::at(scale);
        for lines in [0, 1, 7, 40] {
            let height = metrics.height(lines);
            assert_eq!(metrics.capacity(height), lines);
            assert_eq!(metrics.capacity(height + metrics.line - 1), lines);
        }
        assert_eq!(metrics.capacity(-20), 0);
    }
}
