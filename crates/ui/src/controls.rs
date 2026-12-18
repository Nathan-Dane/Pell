use super::{Host, frame, icon::Icon};
use gpui::{Context, Div, FontWeight, Role, Stateful, Toggled, Window, div, prelude::*, px, rgb};
use pell_design::Palette;
use pell_views::presentation::{Control, State};

pub(super) const BUTTON_PADDING: f32 = 9.;
pub(super) const BUTTON_GAP: f32 = 2.;

pub(super) enum ButtonKind {
    Normal,
    Selected,
    Destructive,
    Disabled,
}

// Buttons block pointer hits on the surface, so both share this capture hook.
pub(super) fn pointer_focus(element: Stateful<Div>, cx: &Context<Host>) -> Stateful<Div> {
    element.capture_any_mouse_down(cx.listener(clear_focus_cues))
}

pub(super) fn clear_focus_cues(
    host: &mut Host,
    _: &gpui::MouseDownEvent,
    _: &mut Window,
    cx: &mut Context<Host>,
) {
    if std::mem::take(&mut host.tab_navigation) {
        cx.notify();
    }
}

// GPUI otherwise treats a repeat after a focus transfer as a fresh press.
// Keep this on buttons so held keys still produce normal editor input.
pub(super) fn repeated_activation(event: &gpui::KeyDownEvent) -> bool {
    event.is_held && matches!(event.keystroke.key.as_str(), "space" | "enter")
}

pub(super) fn button(
    tab_navigation: bool,
    cx: &Context<Host>,
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    kind: ButtonKind,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .block_mouse_except_scroll()
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .min_h(px(pell_design::CONTROL_HEIGHT))
        .min_w(px(pell_design::CONTROL_HEIGHT))
        .rounded(px(pell_design::CONTROL_RADIUS))
        .border_2()
        .border_color(gpui::transparent_black())
        .px(px(BUTTON_PADDING))
        .text_size(px(pell_design::LABEL_SIZE));
    let base = pointer_focus(base, cx);
    let enabled = match kind {
        ButtonKind::Disabled => {
            return base
                .capture_any_mouse_down(|_, window, _| window.prevent_default())
                .text_color(rgb(p.disabled))
                .aria_description(pell_views::presentation::UNAVAILABLE)
                .a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
        }
        ButtonKind::Normal => base.text_color(rgb(p.ink)),
        ButtonKind::Selected => base
            .bg(rgb(p.selected))
            .text_color(rgb(p.accent))
            .font_weight(FontWeight::SEMIBOLD)
            .shadow_sm(),
        ButtonKind::Destructive => base.text_color(rgb(p.danger)),
    };
    enabled
        .capture_key_down(|event, window, _| {
            if repeated_activation(event) {
                window.prevent_default();
            }
        })
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .when(tab_navigation, |el| {
            el.focus(|style| style.border_color(rgb(p.focus)))
        })
        .hover(|style| style.bg(rgb(p.hover)))
        .active(|style| style.bg(rgb(p.pressed)))
}

pub(super) fn control(
    tab_navigation: bool,
    p: Palette,
    item: Control,
    cx: &Context<Host>,
) -> Stateful<Div> {
    control_face(tab_navigation, p, item, None, cx)
}

pub(super) fn control_face(
    tab_navigation: bool,
    p: Palette,
    item: Control,
    icon: Option<Icon>,
    cx: &Context<Host>,
) -> Stateful<Div> {
    let Control {
        id,
        label,
        state,
        activation,
    } = item;
    let kind = if activation.is_none() {
        ButtonKind::Disabled
    } else if matches!(state, State::Selected(true)) {
        ButtonKind::Selected
    } else {
        ButtonKind::Normal
    };
    let button =
        button(tab_navigation, cx, p, id, label, kind).when_some(activation, |el, intent| {
            if intent.is_document() {
                frame::document_button(el, id, intent, cx)
            } else {
                el.on_click(
                    cx.listener(move |host, _, window, cx| host.activate(id, intent, window, cx)),
                )
            }
        });
    if let Some(icon) = icon {
        return icon.decorate(button, p, label, activation.is_some());
    }
    let toggled = |value| if value { Toggled::True } else { Toggled::False };
    match state {
        State::Checked(done) => {
            return button
                .px_0()
                .gap(px(10.))
                .items_start()
                .justify_start()
                .text_size(px(pell_design::NOTE_SIZE))
                .line_height(px(pell_design::NOTE_LINE_HEIGHT))
                .role(Role::CheckBox)
                .aria_toggled(toggled(done))
                .child(
                    div()
                        .flex_none()
                        .size(px(16.))
                        .mt(px((pell_design::NOTE_LINE_HEIGHT - 16.) / 2.))
                        .text_size(px(12.))
                        .line_height(px(14.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(p.accent))
                        .when(done, |el| {
                            el.bg(rgb(p.accent)).text_color(rgb(p.on_accent)).child("✓")
                        }),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .when(done, |el| el.text_color(rgb(p.quiet)).line_through())
                        .child(label),
                );
        }
        State::Selected(active) => button.aria_toggled(toggled(active)),
        _ => button,
    }
    .child(label)
}

#[cfg(any(windows, test))]
pub(super) fn is_button_space(key: &gpui::Keystroke) -> bool {
    key.key == "space" && !key.modifiers.modified()
}

#[test]
fn button_space_preserves_modified_shortcuts() {
    assert!(is_button_space(
        &gpui::Keystroke::parse("space").expect("space")
    ));
    for key in ["ctrl-space", "alt-space", "tab", "a"] {
        assert!(!is_button_space(&gpui::Keystroke::parse(key).expect("key")));
    }
}

pub(super) fn is_traversal(key: &gpui::Keystroke) -> bool {
    let mods = key.modifiers;
    key.key == "tab" && !mods.control && !mods.platform && !mods.alt
}

#[test]
fn only_forward_and_reverse_tab_enable_focus_cues() {
    for key in ["tab", "shift-tab"] {
        assert!(is_traversal(
            &gpui::Keystroke::parse(key).expect("valid test key")
        ));
    }
    for key in ["enter", "space", "a", "ctrl-tab", "alt-tab"] {
        assert!(!is_traversal(
            &gpui::Keystroke::parse(key).expect("valid test key")
        ));
    }
}
