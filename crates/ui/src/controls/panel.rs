//! Compact panel primitives share appearance, input and focus with the shell.
use super::{ButtonKind, Host, Palette, button_with_face, surfaces};
use gpui::{
    Bounds, Context, Div, FocusHandle, Pixels, Stateful, canvas, div, fill, outline, prelude::*,
    px, rgb,
};
use pell_design::appearance::SurfaceRole;
use std::{cell::Cell, rc::Rc, time::Instant};

pub(crate) mod art;
pub(crate) mod preview;

pub(crate) fn surface(p: Palette) -> Div {
    let mut recipe = surfaces::recipe(p, SurfaceRole::Popup);
    if contrast(p) {
        recipe.border = Some(pell_design::appearance::Stroke {
            color: pell_design::appearance::Color {
                rgb: edge(p),
                alpha: 1.,
            },
            width: 1.,
        });
    }
    surfaces::paint(div(), recipe)
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(8.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(p.ink))
}

pub(crate) fn row() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .flex_none()
        .min_h(px(32.))
}
pub(crate) fn dark(p: Palette) -> bool {
    p.theme.scheme == pell_design::appearance::ColorScheme::Dark
}
pub(crate) fn contrast(p: Palette) -> bool {
    p.theme.borders == pell_design::appearance::BorderPolicy::HighContrast
}
pub(crate) fn edge(p: Palette) -> u32 {
    if dark(p) { 0xa2b4cf } else { 0x79869b }
}
pub(crate) fn outlined<E: Styled>(e: E, p: Palette) -> E {
    if contrast(p) {
        e.shadow(vec![
            gpui::BoxShadow::new(px(0.), px(0.), rgb(edge(p)).into())
                .spread_radius(px(1.))
                .inset(),
        ])
    } else {
        e
    }
}

/// Adjacent strips share their side strokes without adding layout borders.
pub(crate) fn strip_outline(p: Palette, first: bool, last: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let top = if first { px(12.) } else { px(0.) };
            let bottom = if last { px(12.) } else { px(0.) };
            window.paint_quad(
                outline(bounds, rgb(edge(p)), Default::default())
                    .corner_radii(gpui::Corners {
                        top_left: top,
                        top_right: top,
                        bottom_left: bottom,
                        bottom_right: bottom,
                    })
                    .border_widths(gpui::Edges {
                        top: px(if first { 1. } else { 0. }),
                        bottom: px(if last { 1. } else { 0. }),
                        left: px(1.),
                        right: px(1.),
                    }),
            );
        },
    )
    .absolute()
    .inset_0()
}
pub(crate) fn tab(p: Palette) -> u32 {
    if dark(p) { 0x415272 } else { p.hover }
}
pub(crate) fn chosen(p: Palette) -> u32 {
    if dark(p) { 0xf2f5fc } else { blue(p) }
}
pub(crate) fn picture_ink(p: Palette) -> u32 {
    if contrast(p) {
        p.ink
    } else if dark(p) {
        0xc3cde0
    } else {
        0x4d5261
    }
}
pub(crate) fn raised(p: Palette) -> u32 {
    if dark(p) { 0x5b6d88 } else { 0xffffff }
}
pub(crate) fn ground(p: Palette) -> u32 {
    if dark(p) { 0x323b4a } else { 0xfbfcff }
}
pub(crate) fn secondary(p: Palette) -> u32 {
    if dark(p) { 0x536179 } else { 0xd4dbe8 }
}
pub(crate) fn blue(p: Palette) -> u32 {
    if dark(p) { p.accent } else { 0x234fad }
}
pub(crate) fn well(p: Palette) -> u32 {
    if dark(p) { 0x424d61 } else { 0xebeff6 }
}
pub(crate) fn choice(p: Palette) -> Div {
    div()
        .flex()
        .min_w_0()
        .rounded(px(8.))
        .bg(rgb(well(p)))
        .p(px(2.))
        .map(|e| outlined(e, p))
}
pub(crate) fn action(
    host: &Host,
    cx: &Context<Host>,
    p: Palette,
    focus: &FocusHandle,
    label: &'static str,
    kind: ButtonKind,
    tint: Option<u32>,
) -> Stateful<Div> {
    let mut recipe = p.theme.control(kind);
    if let Some(rgb) = tint {
        recipe.hover = pell_design::appearance::Color { rgb, alpha: 1. };
        recipe.hover_foreground = None;
    }
    button_with_face(host.tab_navigation, cx, focus, label, kind, recipe, true)
        .rounded(px(8.))
        .min_h(px(32.))
        .min_w(px(32.))
        .px(px(6.))
        .text_size(px(13.))
        .line_height(px(18.))
}

type Rect = Bounds<Pixels>;
#[derive(Default, Clone, Copy)]
struct Frame {
    bounds: Option<Rect>,
    selected: Option<Rect>,
    slide: Option<(Instant, Rect)>,
    focus: Option<Instant>,
    target: Option<(f32, u32)>,
    transition: Option<(Instant, f32, u32)>,
}

/// Measured bounds follow the semantic control even when its row wraps.
#[derive(Default, Clone)]
pub(crate) struct Motion(Rc<Cell<Frame>>);

fn progress(start: Instant, ms: f32) -> f32 {
    let t = (start.elapsed().as_secs_f32() * 1000. / ms).min(1.);
    if t >= 1. {
        return 1.;
    }
    // Invert the horizontal component of cubic-bezier(.3,.9,.3,1).
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..12 {
        let u = (lo + hi) * 0.5;
        if 0.9 * u * (1. - u) + u * u * u < t {
            lo = u;
        } else {
            hi = u;
        }
    }
    let u = (lo + hi) * 0.5;
    3. * u * (1. - u) * (0.9 + 0.1 * u) + u * u * u
}

impl Motion {
    fn transition(&self, value: f32, color: u32, reduced: bool, ms: f32) -> (f32, u32, f32) {
        let mut frame = self.0.get();
        if let Some((old, ink)) = frame.target.replace((value, color))
            && (old, ink) != (value, color)
        {
            frame.transition = Some((Instant::now(), old, ink));
        }
        let (old, ink, t) = frame
            .transition
            .map_or((value, color, 1.), |(start, old, ink)| {
                (old, ink, progress(start, ms))
            });
        if reduced || t >= 1. {
            frame.transition = None;
        }
        self.0.set(frame);
        (old, ink, if reduced { 1. } else { t })
    }
    pub(crate) fn roll(&self, label: String, value: u8, reduced: bool) -> Div {
        let (old, _, t) = self.transition(value.into(), 0, reduced, 160.);
        div()
            .relative()
            .top(px((f32::from(value) - old).signum() * 9.9 * (1. - t)))
            .opacity(t)
            .child(label)
    }
    pub(crate) fn sample(&self, face: Div, weight: f32, ink: u32, reduced: bool) -> Div {
        let (old, color, t) = self.transition(weight, ink, reduced, 240.);
        face.font_weight(gpui::FontWeight(old + (weight - old) * t))
            .text_color(rgb(color).blend(rgb(ink).alpha(t)))
    }
    pub(crate) fn bounds(&self) -> Option<Rect> {
        self.0.get().bounds
    }
    /// Keep a popup attached while its underlying button is passive.
    pub(crate) fn track_anchor(&self) -> impl IntoElement + use<> {
        let state = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut frame = state.get();
                if frame.bounds != Some(bounds) {
                    frame.bounds = Some(bounds);
                    state.set(frame);
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .inset_0()
    }
    pub(crate) fn selected_bounds(&self) -> Option<Rect> {
        self.0.get().selected
    }
    pub(crate) fn decorate(
        &self,
        face: Stateful<Div>,
        focus: &FocusHandle,
        p: Palette,
        selected: bool,
        previous: Option<Rect>,
        reduced: bool,
    ) -> Stateful<Div> {
        let state = self.0.clone();
        let focus = focus.clone();
        face.when(selected && !reduced, |el| el.bg(gpui::transparent_black()))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let mut frame = state.get();
                        if frame.transition.is_some() {
                            window.request_animation_frame();
                        }
                        frame.bounds = Some(bounds);
                        if selected && frame.selected.is_none() && !reduced {
                            frame.slide = previous.map(|from| (Instant::now(), from));
                        }
                        frame.selected = selected.then_some(bounds);
                        if !selected || reduced {
                            frame.slide = None;
                        }
                        if selected {
                            // The absolute canvas fills the padding box. Include
                            // the reserved two-point keyboard border in the face.
                            let mut rect = bounds;
                            if let Some((start, from)) = frame.slide {
                                let t = progress(start, 240.);
                                let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
                                // Interpolate the face, leaving hit targets and labels fixed.
                                rect.origin.x = mix(from.origin.x, bounds.origin.x);
                                rect.origin.y = mix(from.origin.y, bounds.origin.y);
                                rect.size.width = mix(from.size.width, bounds.size.width);
                                rect.size.height = mix(from.size.height, bounds.size.height);
                                if t < 1. {
                                    window.request_animation_frame();
                                } else {
                                    frame.slide = None;
                                }
                            }
                            rect = rect.dilate(px(2.));
                            window.paint_drop_shadows(
                                rect,
                                px(6.).into(),
                                &[gpui::BoxShadow::new(
                                    px(0.),
                                    px(1.),
                                    gpui::rgba(0x18243918).into(),
                                )
                                .blur_radius(px(1.))],
                            );
                            window.paint_quad(fill(rect, rgb(raised(p))).corner_radii(px(6.)));
                            if contrast(p) {
                                window.paint_quad(
                                    outline(rect, rgb(edge(p)), Default::default())
                                        .corner_radii(px(6.))
                                        .border_widths(px(1.)),
                                );
                            }
                        }
                        if focus.is_focused(window) && !reduced {
                            let t = progress(*frame.focus.get_or_insert_with(Instant::now), 440.);
                            if t < 1. {
                                window.paint_quad(
                                    outline(
                                        bounds.inset(px(4. * (1. - t))),
                                        rgb(p.focus),
                                        Default::default(),
                                    )
                                    .corner_radii(px(8.)),
                                );
                                window.request_animation_frame();
                            }
                        } else {
                            frame.focus = None;
                        }
                        state.set(frame);
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
