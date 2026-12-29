use super::Palette;
use geometry::{IconWeight, Step};
use gpui::{
    App, Context, Div, Hsla, IndentAdjustment, LineCap, LineFragment, LineJoin, PathBuilder,
    PathStyle, Pixels, Point, Render, SharedString, Stateful, StrokeOptions, Window, canvas, div,
    point, prelude::*, px, rgb,
};
use pell_design::{
    CONTROL_HEIGHT,
    appearance::{ICON_SIZES, ICON_WEIGHT},
};
use std::ops::Range;

mod geometry;
pub(super) use geometry::{IconSize, side};
pub(super) use pell_views::icon::Icon;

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

/// Draw an icon at one of its own sizes. Nothing else in the kit draws icons.
pub(super) fn icon(icon: Icon, size: IconSize, ink: u32) -> impl IntoElement + Styled {
    weighted_icon(icon, size, ICON_WEIGHT, ink)
}

/// The same icon at another weight, which the gallery shows for comparison.
pub(super) fn weighted_icon(
    icon: Icon,
    size: IconSize,
    weight: f32,
    ink: u32,
) -> impl IntoElement + Styled {
    element(icon, size, weight, Some(rgb(ink).into()))
}

/// The same icon in the color of the text around it, which can change on hover.
pub(super) fn text_icon(icon: Icon, size: IconSize) -> impl IntoElement + Styled {
    element(icon, size, ICON_WEIGHT, None)
}

fn element(
    icon: Icon,
    size: IconSize,
    weight: f32,
    ink: Option<Hsla>,
) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let ink = ink.unwrap_or_else(|| window.text_style().color);
            // Only the corner moves to a whole device pixel. Rounding a line's
            // width too would undo the balance between sizes and weights.
            let origin = window.pixel_snap_point(bounds.origin);
            let drawing = geometry::drawing(icon, size, IconWeight::new(weight));
            for stroke in &drawing.strokes {
                // One path for all lines of a width, so crossings stay even in
                // translucent ink.
                let style = PathStyle::Stroke(StrokeOptions {
                    line_width: stroke.width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                });
                paint(
                    PathBuilder::default().with_style(style),
                    &stroke.steps,
                    origin,
                    ink,
                    window,
                );
            }
            if !drawing.filled.is_empty() {
                paint(PathBuilder::fill(), &drawing.filled, origin, ink, window);
            }
        },
    )
    .size(px(side(icon, size)))
    .flex_none()
}

fn paint(
    mut path: PathBuilder,
    steps: &[Step],
    origin: Point<Pixels>,
    ink: Hsla,
    window: &mut Window,
) {
    let at = |to: geometry::Point| origin + point(px(to.x), px(to.y));
    for step in steps {
        match *step {
            Step::Move(to) => path.move_to(at(to)),
            Step::Line(to) => path.line_to(at(to)),
            Step::Arc {
                radii,
                large,
                clockwise,
                to,
            } => path.arc_to(
                point(px(radii.x), px(radii.y)),
                px(0.),
                large,
                clockwise,
                at(to),
            ),
            Step::Curve { control, to } => path.curve_to(at(to), at(control)),
            Step::Close => path.close(),
        }
    }
    window.paint_path(path.build().expect("fixed icon outline"), ink);
}

/// The width kept for the icon that leads a row or a labeled button.
pub(super) const LEAD: f32 = ICON_SIZES[0];

/// An icon centered in the leading space. Small controls stay smaller than the
/// other icons there, so labels line up below each other.
pub(super) fn lead(icon: Icon, ink: u32) -> Div {
    lead_slot().child(self::icon(icon, lead_size(icon), ink))
}

pub(super) fn text_lead(icon: Icon) -> Div {
    text_slot(Some(icon))
}

/// The leading space, kept even without an icon in it.
pub(super) fn text_slot(icon: Option<Icon>) -> Div {
    lead_slot().children(icon.map(|icon| text_icon(icon, lead_size(icon))))
}

fn lead_slot() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(LEAD))
}

fn lead_size(icon: Icon) -> IconSize {
    match icon {
        Icon::Close | Icon::Dot | Icon::Attention => IconSize::Medium,
        _ if geometry::is_control(icon) => IconSize::Large,
        _ => IconSize::Small,
    }
}

/// Make a square button that shows only an icon, with its label as a tooltip.
/// The button already owns focus, input and the accessible name.
pub(super) fn decorate(
    icon: Icon,
    button: Stateful<Div>,
    p: Palette,
    label: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    face(icon, button, p, enabled).tooltip(move |_, cx| cx.new(|_| Hint(p, label.into())).into())
}

/// Size the button and draw its icon without adding any interaction.
pub(super) fn face(icon: Icon, button: Stateful<Div>, p: Palette, enabled: bool) -> Stateful<Div> {
    let ink = if !enabled {
        p.disabled
    } else if icon == Icon::Plus {
        p.accent
    } else {
        p.ink
    };
    let size = if geometry::is_control(icon) {
        IconSize::Large
    } else {
        IconSize::Medium
    };
    button
        .px_0()
        .size(px(CONTROL_HEIGHT))
        .flex_none()
        .child(weighted_icon(icon, size, p.theme.icon_weight(), ink))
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
