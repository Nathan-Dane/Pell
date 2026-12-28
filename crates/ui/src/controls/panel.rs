//! Compact panel primitives share appearance, input and focus with the shell.
use super::{ButtonKind, Host, Palette, button, surfaces};
use gpui::{Animation, AnimationExt, Context, Div, Stateful, div, prelude::*, px, rgb};
use pell_design::appearance::SurfaceRole;
use std::time::Duration;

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
pub(crate) fn choice(p: Palette) -> Div {
    row().rounded(px(8.)).bg(rgb(p.paper)).p(px(4.))
}
pub(crate) fn action(
    host: &Host,
    cx: &Context<Host>,
    p: Palette,
    id: usize,
    label: &'static str,
    kind: ButtonKind,
) -> Stateful<Div> {
    button(
        host.tab_navigation,
        cx,
        p,
        ("panel-button", id),
        label,
        kind,
    )
    .rounded(px(8.))
    .min_h(px(32.))
    .min_w(px(32.))
    .px(px(6.))
    .text_size(px(13.))
    .line_height(px(18.))
}
pub(crate) fn reveal(element: Div, id: usize, focus: bool, reduced: bool) -> gpui::AnyElement {
    if reduced {
        return element.into_any_element();
    }
    let duration = Duration::from_millis(if focus { 440 } else { 150 });
    element
        .with_animation(("panel-reveal", id), Animation::new(duration), |e, t| {
            e.opacity(0.55 + 0.45 * t)
        })
        .into_any_element()
}
