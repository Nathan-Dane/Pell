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
    surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Popup))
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
pub(crate) fn raised(p: Palette) -> u32 {
    if dark(p) { 0x5b6d88 } else { 0xffffff }
}
pub(crate) fn ground(p: Palette) -> u32 {
    if dark(p) { 0x323b4a } else { 0xfbfcff }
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
        .when(
            p.theme.borders == pell_design::appearance::BorderPolicy::HighContrast,
            |e| e.border_1().border_color(rgb(p.quiet)),
        )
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
}

/// Measured bounds follow the semantic control even when its row wraps.
#[derive(Default, Clone)]
pub(crate) struct Motion(Rc<Cell<Frame>>);

fn progress(start: Instant, ms: f32) -> f32 {
    let t = (start.elapsed().as_secs_f32() * 1000. / ms).min(1.);
    1. - (1. - t).powi(3)
}

impl Motion {
    pub(crate) fn bounds(&self) -> Option<Rect> {
        self.0.get().bounds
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
                        frame.bounds = Some(bounds);
                        if selected && frame.selected.is_none() && !reduced {
                            frame.slide = previous.map(|from| (Instant::now(), from));
                        }
                        frame.selected = selected.then_some(bounds);
                        if !selected || reduced {
                            frame.slide = None;
                        }
                        if selected && !reduced {
                            let mut rect = bounds;
                            if let Some((start, from)) = frame.slide {
                                let t = progress(start, 150.);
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
                            window.paint_quad(fill(rect, rgb(raised(p))).corner_radii(px(6.)));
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
