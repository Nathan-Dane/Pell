//! One line of text below the tree, with at most one action beside it. This
//! only draws and places it. The caller decides what it says, what its action
//! does and how long it stays.
use super::{ButtonKind, Palette, button};
use crate::{icon::Hint, surfaces};
use gpui::{
    AnyElement, Context, Div, FontWeight, Role, SharedString, Stateful, accesskit, div, prelude::*,
    px, relative, rgb,
};
use pell_design::{
    appearance::{BorderPolicy, BorderRole},
    placement::browser::{
        LINE_ACTION_HEIGHT, LINE_END, LINE_GAP, LINE_HEIGHT, LINE_SPACE, LINE_START, LINE_TEXT,
        PANEL_PADDING,
    },
};

const TEXT_SIZE: f32 = 12.;
/// Longer text ends in an ellipsis. Its hint and spoken value keep all of it.
const TEXT_LINES: usize = 2;
const ACTION_PADDING: f32 = 8.;
/// A long folder name in the action leaves the rest of the line to the text.
const ACTION_SHARE: f32 = 0.55;

/// What the line says, and how it meets what is around it.
pub(super) struct Line {
    pub text: SharedString,
    /// Nothing follows it before the panel's edge.
    pub last: bool,
    pub hints: bool,
}

impl Line {
    pub fn face(self, action: Option<Stateful<Div>>, p: Palette) -> Stateful<Div> {
        let Self { text, last, hints } = self;
        let rule = p
            .theme
            .border(BorderRole::Divider)
            .filter(|_| p.theme.borders == BorderPolicy::HighContrast);
        div()
            .id("files-line")
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(LINE_SPACE))
            .min_h(px(LINE_HEIGHT))
            .mt(px(LINE_GAP))
            .when(last, |el| el.mb(px(PANEL_PADDING)))
            .pl(px(LINE_START))
            .pr(px(LINE_END))
            .text_size(px(TEXT_SIZE))
            .line_height(px(LINE_TEXT))
            .text_color(rgb(p.theme.files_secondary().rgb))
            .children(rule.map(|rule| {
                div()
                    .absolute()
                    .top(px(-LINE_GAP))
                    .left_0()
                    .w_full()
                    .h(px(1.))
                    .bg(surfaces::color(rule.color))
            }))
            .child(words(text, hints, p))
            .children(action)
    }
}

fn words(text: SharedString, hints: bool, p: Palette) -> AnyElement {
    let hint = text.clone();
    div()
        .id("files-line-text")
        .flex_1()
        .min_w_0()
        .whitespace_normal()
        .line_clamp(TEXT_LINES)
        .text_ellipsis()
        .role(Role::Status)
        .when(!cfg!(target_os = "macos"), |el| el.aria_label(text.clone()))
        .aria_value(text.clone())
        .a11y_synthetic_children(|b| b.parent_node().set_live(accesskit::Live::Polite))
        .when(hints, |el| {
            el.tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone())).into())
        })
        .child(gpui::Text::new_inaccessible(text))
        .into_any_element()
}

/// The line's action. Its description repeats the text, which is the reason for
/// it, because the focus can arrive before the text is read.
pub(super) fn action(
    label: SharedString,
    text: SharedString,
    placeholder: &'static str,
    tab_navigation: bool,
    p: Palette,
    cx: &Context<crate::Host>,
) -> Stateful<Div> {
    button(
        tab_navigation,
        cx,
        p,
        "files-line-action",
        placeholder,
        ButtonKind::InlineAffirmative,
    )
    .aria_label(label.clone())
    .aria_description(text)
    .flex_none()
    .max_w(relative(ACTION_SHARE))
    .min_w_0()
    .min_h(px(LINE_ACTION_HEIGHT))
    // The border that a button reserves for focus is part of the padding.
    .px(px(ACTION_PADDING - super::BUTTON_BORDER))
    .text_size(px(TEXT_SIZE))
    .font_weight(FontWeight::SEMIBOLD)
    .child(
        div()
            .min_w_0()
            .truncate()
            .child(gpui::Text::new_inaccessible(label)),
    )
}
