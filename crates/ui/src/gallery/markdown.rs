//! The Markdown icons, to look at until Pell has controls that use them.
use crate::{
    ButtonKind, Palette,
    icon::{IconSize, icon, weighted_icon},
    island, surfaces,
};
use gpui::{Div, Role, Stateful, div, prelude::*, px, relative, rgb};
use pell_design::{CONTROL_HEIGHT, LABEL_SIZE};
use pell_views::{presentation::gallery_markdown as text, tool::Tool};

/// Icons have any weight between the first and the last. Pell uses the middle one.
const WEIGHTS: [f32; 3] = [500., 600., 700.];
const SIZES: [IconSize; 3] = [IconSize::Small, IconSize::Medium, IconSize::Large];

/// What an icon can stand on. Every gap in it should show this.
#[derive(Clone, Copy)]
enum Ground {
    Island,
    Selected,
    Accent,
    /// Two colors that meet behind the middle of each icon.
    Mixed,
}

pub(super) fn icons(p: Palette) -> Stateful<Div> {
    use Ground::{Accent, Island, Mixed, Selected};
    let samples = Tool::MARKDOWN.into_iter().enumerate();
    div()
        .id("markdown-icons")
        .role(Role::Group)
        .aria_label(text::TITLE)
        .flex()
        .flex_col()
        .flex_none()
        .items_start()
        .gap_3()
        .child(
            div()
                .text_size(px(LABEL_SIZE))
                .text_color(rgb(p.quiet))
                .child(gpui::text!(id = "markdown-icons-note", text::NOTE)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .w_full()
                .gap_4()
                .children(samples.map(|(index, tool)| sample(p, index, tool))),
        )
        .children([Island, Selected, Accent, Mixed].map(|ground| strip(p, ground)))
}

/// One icon at every size, with a row for each weight.
fn sample(p: Palette, index: usize, tool: Tool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .w(px(84.))
        .text_size(px(LABEL_SIZE))
        .child(gpui::text!(id = ("markdown-icon", index), tool.label()))
        .children(WEIGHTS.map(|weight| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .children(SIZES.map(|size| weighted_icon(tool.icon(), size, weight, p.ink)))
        }))
}

/// All of the icons side by side, as a toolbar would show them.
fn strip(p: Palette, ground: Ground) -> Div {
    let selected = p.theme.control(ButtonKind::Selected);
    let row = || div().flex().rounded(px(selected.radius)).overflow_hidden();
    let (face, ink) = match ground {
        Ground::Island => (island(p).gap_0(), p.ink),
        Ground::Selected => (
            row().bg(surfaces::color(selected.fill)),
            selected.foreground.rgb,
        ),
        Ground::Accent => (row().bg(rgb(p.accent)), p.on_accent),
        Ground::Mixed => (row().bg(rgb(p.paper)), p.ink),
    };
    face.children(Tool::MARKDOWN.map(|tool| {
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(CONTROL_HEIGHT))
            .when(matches!(ground, Ground::Mixed), |cell| {
                cell.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(relative(0.5))
                        .h_full()
                        .bg(rgb(p.accent)),
                )
            })
            .child(icon(tool.icon(), IconSize::Medium, ink))
    }))
}
