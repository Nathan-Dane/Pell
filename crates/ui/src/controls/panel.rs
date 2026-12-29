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

// Each inset and the reduction in corner radius must match so the
// nested arcs share a center. Keep the same geometry in all states.
pub(crate) const CONTROL: f32 = pell_design::CONTROL_RADIUS;
pub(crate) const INSET: f32 = super::BUTTON_BORDER;
pub(crate) const INNER: f32 = CONTROL - INSET;
pub(crate) const GROUP_PAD: f32 = 4.;
pub(crate) const GROUP: f32 = CONTROL + GROUP_PAD;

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
            let top = if first { px(GROUP) } else { px(0.) };
            let bottom = if last { px(GROUP) } else { px(0.) };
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
    p.selected
}
pub(crate) fn chosen(p: Palette) -> u32 {
    p.accent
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
    p.selected
}
pub(crate) fn ground(p: Palette) -> u32 {
    p.card
}
pub(crate) fn secondary(p: Palette) -> u32 {
    p.card
}
pub(crate) fn switch_colors(p: Palette, on: bool) -> (u32, u32) {
    if on {
        (p.accent_solid, p.on_accent_solid)
    } else {
        (p.disabled, p.paper)
    }
}
pub(crate) fn blue(p: Palette) -> u32 {
    p.accent
}
pub(crate) fn preview_ground(p: Palette) -> u32 {
    p.paper
}
pub(crate) fn well(p: Palette) -> u32 {
    p.hover
}
/// Keep the button recipe, including its keyboard cue, inside the well.
pub(crate) fn segment_palette(mut p: Palette) -> Palette {
    p.theme.shape.control_radius = (p.theme.shape.control_radius - INSET).max(0.);
    p
}

pub(crate) fn linked_opacity(p: Palette) -> f32 {
    if contrast(p) { 0.6 } else { 0.42 }
}

/// Composite the inherited hint first. Fading the entire label afterwards
/// would lose contrast even with white ink in the dark theme.
pub(crate) fn linked_ink(p: Palette, rgb: u32, background: u32) -> u32 {
    use pell_views::table_style::Paint;
    let hint = Paint {
        rgb,
        alpha: linked_opacity(p),
    }
    .over(background);
    Paint {
        rgb: hint,
        alpha: 1.,
    }
    .readable(background)
    .rgb
}

pub(crate) fn choice(p: Palette) -> Div {
    div()
        .flex()
        .min_w_0()
        .rounded(px(p.theme.shape.control_radius))
        .bg(rgb(well(p)))
        .p(px(INSET))
        .map(|e| outlined(e, p))
}
/// Resting indicator for a selected segment. Motion can replace its fill
/// during a slide without moving the button or its keyboard focus ring.
pub(crate) fn indicator(face: Stateful<Div>, p: Palette) -> Stateful<Div> {
    face.font_weight(gpui::FontWeight::NORMAL)
        .bg(rgb(raised(p)))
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
        .rounded(px(CONTROL))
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
    target: Option<(f32, u32)>,
    presented: Option<(f32, u32)>,
    roll_from: (f32, f32),
    rolled: (f32, f32),
    transition: Option<(Instant, f32, u32)>,
}

/// Measured bounds follow the semantic control even when its row wraps.
#[derive(Default, Clone)]
pub(crate) struct Motion(Rc<Cell<Frame>>, Option<Instant>);

fn progress(start: Instant, now: Instant, ms: f32) -> f32 {
    ease(now.saturating_duration_since(start).as_secs_f32() * 1000. / ms)
}

pub(crate) fn ease(t: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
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

impl Frame {
    // The undilated painted face is the next origin. Hit bounds stay fixed.
    fn face(
        &mut self,
        bounds: Rect,
        previous: Option<Rect>,
        selected: bool,
        reduced: bool,
        now: Instant,
    ) -> Option<Rect> {
        if !selected || reduced {
            self.slide = None;
        } else if self.selected.is_none() {
            self.slide = previous
                .filter(|r| r.size.height == bounds.size.height)
                .map(|from| (now, from));
        } else if self
            .bounds
            .is_some_and(|old| old.origin.x != bounds.origin.x || old.size != bounds.size)
        {
            self.slide = None;
        }
        self.bounds = Some(bounds);
        let mut rect = bounds;
        if let Some((start, from)) = self.slide {
            let t = progress(start, now, 240.);
            if t >= 1. {
                self.slide = None;
            } else {
                rect.origin.x = from.origin.x + (bounds.origin.x - from.origin.x) * t;
                rect.size.width = from.size.width + (bounds.size.width - from.size.width) * t;
            }
        }
        self.selected = selected.then_some(rect);
        self.selected
    }
}
impl Motion {
    pub(crate) fn at(mut self, now: Instant) -> Self {
        self.1 = Some(now);
        self
    }

    fn transition(&self, value: f32, color: u32, reduced: bool, ms: f32) -> (f32, u32, f32) {
        let mut frame = self.0.get();
        let now = self.1.unwrap_or_else(Instant::now);
        if let Some((old, ink)) = frame.target.replace((value, color))
            && (old, ink) != (value, color)
        {
            let (origin, color) = frame.presented.unwrap_or((old, ink));
            frame.transition = Some((now, origin, color));
        }
        let (old, ink, t) = frame
            .transition
            .map_or((value, color, 1.), |(start, old, ink)| {
                (old, ink, progress(start, now, ms))
            });
        if reduced || t >= 1. {
            frame.transition = None;
        }
        let t = if reduced { 1. } else { t };
        frame.presented = Some((
            old + (value - old) * t,
            u32::from(rgb(ink).blend(rgb(color).alpha(t))) >> 8,
        ));
        self.0.set(frame);
        (old, ink, t)
    }
    fn roll_at(&self, value: u8, reduced: bool) -> (f32, f32) {
        let before = self.0.get();
        let value = f32::from(value);
        let (old, _, t) = self.transition(value, 0, reduced, 160.);
        let mut frame = self.0.get();
        if before.target != frame.target {
            frame.roll_from = if before.transition.is_some() {
                before.rolled
            } else {
                ((value - old).signum() * 9.9, 0.)
            };
        }
        let (offset, opacity) = frame.roll_from;
        frame.rolled = (offset * (1. - t), opacity + (1. - opacity) * t);
        self.0.set(frame);
        frame.rolled
    }
    pub(crate) fn roll(&self, label: String, value: u8, reduced: bool) -> Div {
        let (offset, opacity) = self.roll_at(value, reduced);
        div()
            .relative()
            .top(px(offset))
            .opacity(opacity)
            .child(label)
    }
    pub(crate) fn sample_ink(
        &self,
        weight: f32,
        ink: u32,
        background: u32,
        reduced: bool,
    ) -> (f32, u32) {
        self.transition(weight, ink, reduced, 240.);
        let (weight, rgb) = self.0.get().presented.expect("sample just presented");
        let paint = pell_views::table_style::Paint { rgb, alpha: 1. }.readable(background);
        (weight, paint.rgb)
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
        p: Palette,
        selected: bool,
        radius: f32,
        previous: Option<Rect>,
        reduced: bool,
    ) -> Stateful<Div> {
        let state = self.0.clone();
        let now = self.1.unwrap_or_else(Instant::now);
        face.when(selected && !reduced, |el| el.bg(gpui::transparent_black()))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let mut frame = state.get();
                        if frame.transition.is_some() {
                            window.request_animation_frame();
                        }

                        if let Some(mut rect) = frame.face(bounds, previous, selected, reduced, now)
                        {
                            if frame.slide.is_some() {
                                window.request_animation_frame();
                            }
                            rect = rect.dilate(px(super::BUTTON_BORDER));
                            window.paint_drop_shadows(
                                rect,
                                px(radius).into(),
                                &[gpui::BoxShadow::new(
                                    px(0.),
                                    px(1.),
                                    gpui::rgba(0x18243918).into(),
                                )
                                .blur_radius(px(1.))],
                            );
                            window.paint_quad(fill(rect, rgb(raised(p))).corner_radii(px(radius)));
                            if contrast(p) {
                                window.paint_quad(
                                    outline(rect, rgb(edge(p)), Default::default())
                                        .corner_radii(px(radius))
                                        .border_widths(px(1.)),
                                );
                            }
                        }
                        state.set(frame);
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

#[test]
fn reversed_motion_starts_at_last_painted_face_and_weight() {
    let now = Instant::now();
    let next = now + std::time::Duration::from_millis(16);
    let mut left = Frame::default();
    let mut right = Frame::default();
    let a = Rect::default();
    let mut b = a;
    b.origin.x = px(100.);
    right.face(b, Some(a), true, false, now);
    let shown = right
        .face(b, None, true, false, next)
        .expect("selected face");
    assert!((shown.origin.x.as_f32() - 20.09).abs() < 0.01);
    assert_eq!(left.face(a, right.selected, true, false, next), Some(shown));
    assert_eq!(left.face(a, None, true, true, next), Some(a));
    assert!(left.slide.is_none());
    b.origin.y = px(16.);
    let scrolled = right.face(b, None, true, false, next).expect("scrolled");
    assert_eq!(scrolled.origin.x, shown.origin.x);
    assert_eq!(scrolled.origin.y, b.origin.y);
    let mut reversed = Frame::default();
    let reversed = reversed
        .face(a, Some(scrolled), true, false, next)
        .expect("same set");
    assert_eq!(reversed.origin.x, scrolled.origin.x);
    assert_eq!(reversed.origin.y, a.origin.y);
    let step = Motion::default().at(now);
    step.roll_at(13, false);
    step.roll_at(14, false);
    let step = step.at(next);
    let rolling = step.roll_at(14, false);
    assert_eq!(step.roll_at(13, false), rolling);
    assert_eq!(step.roll_at(13, true), (0., 1.));
    let motion = Motion::default().at(now);
    motion.transition(400., 0, false, 240.);
    motion.transition(700., 0xffffff, false, 240.);
    let motion = motion.at(next);
    motion.transition(700., 0xffffff, false, 240.);
    let (w, c) = motion.0.get().presented.expect("sample");
    assert!(w > 400. && w < 700. && c > 0 && c < 0xffffff);
    assert_eq!(motion.transition(400., 0, false, 240.), (w, c, 0.));
}

#[cfg(test)]
pub(crate) fn test_palettes() -> impl Iterator<Item = Palette> {
    use pell_design::appearance::{Accent, BorderPolicy, ColorScheme, Theme};
    [ColorScheme::Light, ColorScheme::Dark]
        .into_iter()
        .flat_map(|scheme| {
            [
                BorderPolicy::Subtle,
                BorderPolicy::Defined,
                BorderPolicy::Minimal,
                BorderPolicy::HighContrast,
            ]
            .into_iter()
            .flat_map(move |borders| {
                [
                    Accent::Lagoon,
                    Accent::Ember,
                    Accent::Rose,
                    Accent::Fern,
                    Accent::Nether,
                ]
                .into_iter()
                .map(move |accent| {
                    Palette::new(Theme {
                        accent,
                        scheme,
                        borders,
                        ..Theme::default()
                    })
                })
            })
        })
}

#[cfg(test)]
pub(crate) fn contrast_ratio(a: u32, b: u32) -> f64 {
    let light = |color: u32| {
        let channel = |shift: u32| {
            let x = f64::from((color >> shift) & 255) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0) + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

#[test]
fn pin_labels_and_sort_icons_share_the_selected_face() {
    for p in test_palettes() {
        let face = raised(p);
        assert_eq!(face, p.selected);
        // Both use accent ink, so the smaller pin label sets the stricter floor.
        let ratio = contrast_ratio(p.accent, face);
        assert!(ratio >= 4.5, "{:?} selection contrast {ratio}", p.theme);
    }
}

#[test]
fn panel_text_and_choice_artwork_keep_contrast() {
    for p in test_palettes() {
        for (ink, bg, min) in [
            (chosen(p), raised(p), 4.5),
            (p.ink, well(p), 4.5),
            (p.ink, ground(p), 4.5),
            (p.ink, secondary(p), 4.5),
            (p.accent, secondary(p), 4.5),
            (p.on_accent_solid, p.accent_solid, 4.5),
            (picture_ink(p), well(p), 3.),
            (blue(p), ground(p), 4.5),
            (blue(p), well(p), 4.5),
            (p.accent, tab(p), 4.5),
            (p.quiet, ground(p), 4.5),
        ] {
            let ratio = contrast_ratio(ink, bg);
            assert!(ratio >= min, "{ink:x} on {bg:x} gives {ratio}");
        }
    }
}

#[test]
fn segmented_reversals_follow_presentation_time_across_dropped_frames() {
    use std::time::Duration;
    let start = Instant::now();
    for schedule in [&[0, 8, 16, 24, 32, 48, 64][..], &[0, 16, 32, 64], &[0, 64]] {
        let a = Rect::default();
        let mut b = a;
        b.origin.x = px(96.);
        b.size.width = px(40.);
        let mut forward = Frame::default();
        for &ms in schedule {
            let at = start + Duration::from_millis(ms);
            let frame = forward.face(b, Some(a), true, false, at).expect("moving");
            let t = ease(ms as f32 / 240.);
            assert_eq!(frame.origin.x, px(96. * t));
            assert_eq!(frame.size.width, px(40. * t));
        }
        let mut back = Frame::default();
        let at = start + Duration::from_millis(64);
        assert_eq!(
            back.face(a, forward.selected, true, false, at),
            forward.selected
        );
        let x = forward.selected.expect("interrupt").origin.x;
        let next = back
            .face(a, None, true, false, at + Duration::from_millis(96))
            .expect("return");
        assert_eq!(next.origin.x, x - x * ease(0.4));
        assert_eq!(
            back.face(a, None, true, false, at + Duration::from_millis(301)),
            Some(a)
        );
        assert!(back.slide.is_none());
    }
}

#[test]
fn font_sample_ink_keeps_contrast_mid_transition() {
    use pell_views::table_style::{Ground, Ink, Theme};
    let now = Instant::now();
    for p in test_palettes() {
        let theme = Theme {
            dark: dark(p),
            contrast: contrast(p),
        };
        let color = |ink| theme.ink(ink, Ground::Plain).rgb;
        for &a in Ink::ALL {
            for &b in Ink::ALL {
                for bg in [raised(p), well(p)] {
                    let mut motion = Motion::default().at(now);
                    motion.sample_ink(400., color(a), bg, false);
                    for ms in [0, 8, 16, 32, 64, 120, 240] {
                        motion = motion.at(now + std::time::Duration::from_millis(ms));
                        let (_, ink) = motion.sample_ink(700., color(b), bg, false);
                        assert!(contrast_ratio(linked_ink(p, ink, bg), bg) >= 4.5);
                        assert!(
                            contrast_ratio(ink, bg) >= 4.5,
                            "{a:?}->{b:?} at {ms} on {bg:x}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn segment_focus_and_fill_use_the_same_inset_radius() {
    for mut p in test_palettes() {
        for radius in [0., CONTROL] {
            p.theme.shape.control_radius = radius;
            let inner = segment_palette(p);
            for kind in [ButtonKind::Quiet, ButtonKind::Selected] {
                assert_eq!(inner.theme.control(kind).radius, (radius - INSET).max(0.));
            }
        }
    }
}
