//! Presentation and focus behavior shared by both hosts.
use gpui::{
    App, ClickEvent, Div, FocusHandle, Role, Stateful, Toggled, Window, div, prelude::*, px, rgb,
};
pub use pell_design::{DARK, LIGHT, Palette};

pub fn surface(p: Palette, focus: &FocusHandle) -> Stateful<Div> {
    div()
        .id("surface")
        .track_focus(focus)
        .role(Role::Application)
        .on_key_down(|event, window, cx| {
            let mods = event.keystroke.modifiers;
            if event.keystroke.key == "tab" && !mods.control && !mods.platform && !mods.alt {
                if mods.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.stop_propagation();
            }
        })
        .size_full()
        .overflow_y_scroll()
        .bg(rgb(p.paper))
        .text_color(rgb(p.ink))
        .text_size(px(15.))
        .p_6()
        .flex()
        .flex_col()
        .gap_5()
}

pub fn island(p: Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .p_1()
        .rounded_xl()
        .bg(rgb(p.card))
        .border_1()
        .border_color(rgb(p.line))
        .shadow_sm()
}

#[derive(Clone, Copy)]
pub enum State {
    Normal,
    Disabled,
    Selected(bool),
    Checked(bool),
}

pub fn control(
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    state: State,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let selected = matches!(state, State::Selected(true));
    let disabled = matches!(state, State::Disabled);
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .gap_2()
        .rounded_lg()
        .border_2()
        .border_color(gpui::transparent_black())
        .px_3()
        .py_2()
        .text_sm()
        .when(selected, |el| {
            el.bg(rgb(p.accent)).text_color(rgb(p.on_accent))
        })
        .when(!selected && !disabled, |el| {
            el.hover(|el| el.bg(rgb(p.hover)))
        })
        .when(!disabled, |el| {
            el.focusable()
                .tab_stop(true)
                .cursor_pointer()
                .focus_visible(|el| el.border_color(rgb(p.ink)))
                .on_click(click)
        })
        .when(disabled, |el| el.opacity(0.45));
    let toggled = |value| if value { Toggled::True } else { Toggled::False };
    match state {
        State::Checked(done) => button
            .role(Role::CheckBox)
            .aria_toggled(toggled(done))
            .child(
                div()
                    .w(px(20.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(p.accent))
                    .when(done, |el| {
                        el.bg(rgb(p.accent)).text_color(rgb(p.on_accent)).child("✓")
                    }),
            ),
        State::Selected(active) => button.aria_toggled(toggled(active)),
        _ => button,
    }
    .child(label)
}
