use super::{
    Host, Palette, frame,
    icon::{self, Icon, IconSize},
    surfaces,
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, Role, Stateful, Toggled, Window, div, prelude::*, px,
    rgb,
};
use pell_design::appearance::{
    COARSE_MENU_ROW_HEIGHT, ControlRecipe, MENU_ROW_HEIGHT, MENU_ROW_PADDING,
};
use pell_views::presentation::{Control, State};

pub(super) use pell_design::appearance::ControlRole as ButtonKind;
pub(crate) mod panel;

pub(super) const BUTTON_BORDER: f32 = 2.;
pub(super) const BUTTON_PADDING: f32 = 9.;
pub(super) const BUTTON_HORIZONTAL_INSET: f32 = 2. * (BUTTON_BORDER + BUTTON_PADDING);
pub(super) const BUTTON_GAP: f32 = 2.;
pub(super) const LABEL_GAP: f32 = 7.;
/// What an icon beside a button's label adds to its width.
pub(super) const LABEL_ICON: f32 = icon::LEAD + LABEL_GAP;

pub(super) const MENU_LINE_HEIGHT: f32 = 20.;

#[derive(Clone, Copy)]
pub(super) struct MenuStyle {
    pub palette: Palette,
    pub row_height: gpui::Pixels,
    pub file_line_height: gpui::Pixels,
}

impl MenuStyle {
    pub(super) fn new(palette: Palette, pointer: pell_platform::PrimaryPointer) -> Self {
        use pell_platform::PrimaryPointer::{Coarse, Unknown};
        let (height, file_line_height) = match pointer {
            Coarse => (COARSE_MENU_ROW_HEIGHT, MENU_LINE_HEIGHT),
            Unknown => (
                MENU_ROW_HEIGHT,
                pell_design::appearance::type_size::CONTROL * 1.28,
            ),
        };
        Self {
            palette,
            row_height: px(height),
            file_line_height: px(file_line_height),
        }
    }
}

fn checkbox_glyph_radius(control_radius: f32) -> gpui::Pixels {
    px(control_radius * (5. / pell_design::CONTROL_RADIUS))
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
    button_with_face(
        tab_navigation,
        cx,
        id,
        label,
        kind,
        p.theme.control(kind),
        false,
    )
}

fn button_with_face(
    tab_navigation: bool,
    cx: &Context<Host>,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    kind: ButtonKind,
    face: ControlRecipe,
    reveal: bool,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .block_mouse_except_scroll()
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(LABEL_GAP))
        .min_h(px(pell_design::CONTROL_HEIGHT))
        .min_w(px(pell_design::CONTROL_HEIGHT))
        // The layout already reserves this border for keyboard focus.
        .border(px(BUTTON_BORDER))
        .border_color(gpui::transparent_black())
        .px(px(BUTTON_PADDING))
        .text_size(px(pell_design::LABEL_SIZE));
    let base = pointer_focus(surfaces::paint_control(base, face), cx);
    if kind == ButtonKind::Disabled {
        return base
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .aria_description(pell_views::presentation::UNAVAILABLE)
            .a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
    }
    base.when(kind == ButtonKind::Selected, |el| {
        el.font_weight(FontWeight::SEMIBOLD)
    })
    .capture_key_down(|event, window, _| {
        if repeated_activation(event) {
            window.prevent_default();
        }
    })
    .focusable()
    .tab_stop(true)
    .cursor_pointer()
    .when(reveal, |el| el.focus_visible(|s| s.opacity(1.)))
    .when_some(face.focus.filter(|_| tab_navigation), |el, focus| {
        el.focus(|style| style.border_color(surfaces::color(focus.color)))
    })
    .hover(|style| {
        let style = style.bg(surfaces::color(face.hover));
        let style = if reveal { style.opacity(1.) } else { style };
        match face.hover_foreground {
            Some(foreground) => style.text_color(surfaces::color(foreground)),
            None => style,
        }
    })
    .active(|style| {
        let style = style.bg(surfaces::color(face.pressed));
        match face.pressed_foreground {
            Some(foreground) => style.text_color(surfaces::color(foreground)),
            None => style,
        }
    })
}

pub(super) fn styled_menu_row(
    tab_navigation: bool,
    cx: &Context<Host>,
    menu: MenuStyle,
    id: &'static str,
    label: &'static str,
    kind: ButtonKind,
    focus: &FocusHandle,
) -> Stateful<Div> {
    let face = menu.palette.theme.menu_row(kind);
    menu_row_geometry(
        button_with_face(false, cx, id, label, kind, face, false),
        menu.row_height,
    )
    .when_some(face.focus.filter(|_| tab_navigation), |el, stroke| {
        el.child(surfaces::menu_focus_cue(
            focus,
            face.radius,
            stroke,
            BUTTON_BORDER,
        ))
    })
}

pub(super) fn menu_row_geometry(row: Stateful<Div>, min_height: gpui::Pixels) -> Stateful<Div> {
    const VERTICAL_INSET: f32 = 4.;

    row.w_full()
        .min_w_0()
        .min_h(min_height)
        .flex_none()
        .justify_between()
        .gap(px(MENU_ROW_PADDING))
        // The reserved focus border is part of the row's label inset.
        .px(px(MENU_ROW_PADDING - BUTTON_BORDER))
        .py(px(VERTICAL_INSET - BUTTON_BORDER))
        .whitespace_normal()
        .line_height(px(MENU_LINE_HEIGHT))
}

pub(super) fn keyboard_cue(
    button: Stateful<Div>,
    tab_navigation: bool,
    p: Palette,
    kind: ButtonKind,
    focus: &FocusHandle,
) -> Stateful<Div> {
    let face = p.theme.control(kind);
    button.when_some(face.focus.filter(|_| tab_navigation), |el, stroke| {
        el.child(surfaces::focus_cue(focus, face.radius, stroke))
    })
}

/// What a control shows. This never follows from having an icon, so giving a
/// labeled control one keeps its words and its style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    /// The label, after the tool's icon if it has one.
    Label,
    /// A square button with only the tool's icon.
    Icon,
}

pub(super) fn control_kind(item: &Control, face: Face) -> ButtonKind {
    let Some(intent) = item.activation else {
        return ButtonKind::Disabled;
    };
    match item.state {
        State::Checked(_) => ButtonKind::Checkbox,
        State::Selected(true) => ButtonKind::Selected,
        State::Selected(false) => ButtonKind::Quiet,
        // The New icon is also the File menu trigger. Inspection's stable
        // control ID distinguishes Edit a Copy from paging intents.
        _ if face == Face::Label
            && (intent.is_new() || (intent.is_inspection() && item.id == ("edit-copy", 0))) =>
        {
            ButtonKind::Affirmative
        }
        _ if face == Face::Icon => ButtonKind::Quiet,
        _ => ButtonKind::Normal,
    }
}

#[test]
fn copy_appearance_follows_the_projected_action_and_availability() {
    use pell_views::presentation::{Inspection, SourcePage, SourceSpan};

    let mut inspection = Inspection::new(|_| {
        Ok(SourcePage {
            offset: 0,
            spans: vec![SourceSpan::Text("note".into())],
            editable: Some((b"", "note".into())),
            more: false,
        })
    });
    let mut new = inspection.new_note();
    assert_eq!(control_kind(&new, Face::Label), ButtonKind::Affirmative);
    assert_eq!(control_kind(&new, Face::Icon), ButtonKind::Quiet);
    new.activation = None;
    assert_eq!(control_kind(&new, Face::Label), ButtonKind::Disabled);

    let page = inspection.take_read().expect("initial read").execute();
    assert!(inspection.deliver(page));
    let (mut copy, _) = inspection.present().edit_copy.expect("admitted copy");
    copy.label = "Localized action";
    assert!(copy.tool.is_some());
    assert_eq!(control_kind(&copy, Face::Label), ButtonKind::Affirmative);
    copy.activation = None;
    assert_eq!(control_kind(&copy, Face::Label), ButtonKind::Disabled);
}

#[test]
fn selected_segments_keep_a_tint_and_unselected_segments_stay_quiet() {
    use pell_views::presentation::{Content, Gallery, Presenter};

    let view = Presenter::gallery(Gallery::default()).present();
    let Content::Gallery { appearance, .. } = view.content else {
        panic!("expected gallery controls");
    };
    for (item, expected) in appearance
        .schemes
        .controls
        .iter()
        .zip([ButtonKind::Selected, ButtonKind::Quiet])
    {
        assert_eq!(control_kind(item, Face::Label), expected);
    }
}

pub(super) fn control(
    tab_navigation: bool,
    p: Palette,
    item: Control,
    cx: &Context<Host>,
) -> Stateful<Div> {
    control_face(tab_navigation, p, item, Face::Label, cx)
}

pub(super) fn control_face(
    tab_navigation: bool,
    p: Palette,
    item: Control,
    face: Face,
    cx: &Context<Host>,
) -> Stateful<Div> {
    let kind = control_kind(&item, face);
    let Control {
        id,
        label,
        tool,
        state,
        activation,
    } = item;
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
    if face == Face::Icon {
        let tool = tool.expect("an icon button has a tool");
        return icon::decorate(tool.icon(), button, p, label, activation.is_some());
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
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(checkbox_glyph_radius(p.theme.shape.control_radius))
                        .border_1()
                        .border_color(rgb(if done { p.accent_solid } else { p.accent }))
                        .when(done, |el| el.bg(rgb(p.accent_solid)).child(check(p))),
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
    .children(tool.map(|tool| icon::text_lead(tool.icon())))
    .child(label)
}

/// The tick inside a done task's box.
pub(super) fn check(p: Palette) -> impl IntoElement {
    icon::icon(Icon::Check, IconSize::Medium, p.on_accent_solid)
}

#[cfg(any(windows, test))]
pub(super) fn is_button_space(key: &gpui::Keystroke) -> bool {
    key.key == "space" && !key.modifiers.modified()
}

#[test]
fn checkbox_glyph_follows_the_control_shape() {
    use pell_design::appearance::ShapeProfile;

    let rounded = ShapeProfile::default();
    let square = ShapeProfile {
        control_radius: 0.,
        ..rounded
    };
    assert_eq!(checkbox_glyph_radius(rounded.control_radius), px(5.));
    assert_eq!(checkbox_glyph_radius(square.control_radius), px(0.));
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
