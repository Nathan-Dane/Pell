//! Both hosts launch the same kit with portable state.
//! ```no_run
//! use pell_views::presentation::{Gallery, Presenter};
//! pell_ui::run(Presenter::gallery(Gallery::default()));
//! ```
//! Native builders and styling stay private.
//! ```compile_fail
//! use pell_ui::island;
//! ```
//! ```compile_fail
//! use pell_ui::surface;
//! ```
//! ```compile_fail
//! use pell_ui::control;
//! ```
//! ```compile_fail
//! use pell_ui::LIGHT;
//! ```
//! ```compile_fail
//! use pell_ui::DARK;
//! ```
//! ```compile_fail
//! use pell_ui::Palette;
//! ```
mod close;
mod editor;
mod inspection;
use gpui::{
    Context, Div, FocusHandle, FontWeight, Render, Role, Stateful, Toggled, Window, div,
    prelude::*, px, rgb,
};
use pell_design::{DARK, LIGHT, Palette};
use pell_platform::{Backdrop, Surface};
use pell_views::presentation::{
    Content, Control, Inspection, Intent, Line, Presentation, Presenter, State,
};

pub fn run(presenter: Presenter) {
    launch(presenter.title(), Screen::Example(presenter));
}

pub fn inspect(session: Inspection) {
    launch(session.present().title, Screen::Inspection(session));
}

enum Screen {
    Example(Presenter),
    Inspection(Inspection),
}

fn launch(title: &'static str, screen: Screen) {
    pell_platform::run(title, move |window, cx: &mut Context<Host>| {
        if matches!(&screen, Screen::Example(presenter) if presenter.is_editable()) {
            pell_platform::guard_close(window, cx, Host::request_close);
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        cx.on_focus_lost(window, Host::restore_focus).detach();
        cx.observe_window_activation(window, Host::restore_focus)
            .detach();
        let mut host = Host {
            dialog: None,
            buttons: Default::default(),
            focus,
            screen,
            editor: editor::Editor::new(window, cx),
            scroll: gpui::ScrollHandle::new(),
        };
        if let Screen::Example(presenter) = &host.screen
            && let Some(request) = presenter.pending_close()
        {
            host.show_confirmation(request, window, cx);
        }
        host.schedule_read(cx);
        host
    });
}

struct Host {
    dialog: Option<close::Dialog>,
    // Sample controls leave the tree during confirmation. Keep their focus
    // handles so cancellation can return to the exact invoking control.
    buttons: std::collections::HashMap<(&'static str, usize), FocusHandle>,
    focus: FocusHandle,
    screen: Screen,
    editor: editor::Editor,
    scroll: gpui::ScrollHandle,
}

impl Host {
    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A disabled history button can retain its handle outside the focus tree.
        // Return Tab and Shift-Tab to the surface, even after an inactive redraw.
        if window.is_window_active()
            && window
                .focused(cx)
                .is_none_or(|handle| !handle.is_rendered(window))
        {
            let target = self.dialog.as_ref().map_or(&self.focus, |d| &d.cancel);
            window.focus(target, cx);
        }
    }
}

fn window_palette(window: &Window) -> Palette {
    use gpui::WindowAppearance::*;
    match window.appearance() {
        Light | VibrantLight => LIGHT,
        Dark | VibrantDark => DARK,
    }
}

fn backdrop(p: Palette, surface: Surface) -> gpui::Rgba {
    let color = match surface {
        Surface::Window => p.paper,
        Surface::Local => p.card,
    };
    match pell_platform::backdrop(surface) {
        Backdrop::Opaque => rgb(color),
    }
}

fn surface(p: Palette, focus: &FocusHandle) -> Stateful<Div> {
    named_surface("surface", p, focus)
}

fn named_surface(id: impl Into<gpui::ElementId>, p: Palette, focus: &FocusHandle) -> Stateful<Div> {
    div()
        .id(id)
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
        .bg(backdrop(p, Surface::Window))
        .text_color(rgb(p.ink))
        .text_size(px(pell_design::BODY_SIZE))
        .p_6()
        .flex()
        .flex_col()
        .gap_5()
}

fn island(p: Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.))
        .p(px(pell_design::ISLAND_INSET))
        .rounded(px(pell_design::ISLAND_RADIUS))
        .bg(backdrop(p, Surface::Local))
        .shadow_sm()
}

enum ButtonKind {
    Normal,
    Selected,
    Destructive,
    Disabled,
}

fn button(
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    kind: ButtonKind,
) -> Stateful<Div> {
    let base = div()
        .id(id)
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
        .px(px(9.))
        .text_size(px(pell_design::LABEL_SIZE));
    let enabled = match kind {
        ButtonKind::Disabled => {
            return base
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
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus(|style| style.border_color(rgb(p.focus)))
        .hover(|style| style.bg(rgb(p.hover)))
        .active(|style| style.bg(rgb(p.pressed)))
}

fn gallery_reset_target(presenter: &Presenter) -> Option<(&'static str, usize)> {
    if presenter.is_editable() {
        return None;
    }
    let Content::Gallery { task, discard, .. } = presenter.present().content else {
        return None;
    };
    discard.activation?;
    task.activation?;
    Some(task.id)
}

// A queued click after reset must not steal focus from another control.
fn reset_gallery(presenter: &mut Presenter, intent: Intent) -> Option<(&'static str, usize)> {
    let target = gallery_reset_target(presenter)?;
    presenter.activate(intent);
    Some(target)
}

fn gallery_discard(p: Palette, item: Control, cx: &Context<Host>) -> Stateful<Div> {
    // GPUI focuses the button (or its focusable parent) on mouse down, before
    // click. The old enabled hitbox can still receive a press before redraw.
    let Some(intent) = item.activation else {
        return button(p, item.id, item.label, ButtonKind::Disabled)
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(item.label);
    };
    button(p, item.id, item.label, ButtonKind::Destructive)
        .capture_any_mouse_down(cx.listener(|host, _, window, _| {
            if let Screen::Example(presenter) = &host.screen
                && gallery_reset_target(presenter).is_none()
            {
                window.prevent_default();
            }
        }))
        .on_click(cx.listener(move |host, _, window, cx| {
            if host.dialog.is_none()
                && let Screen::Example(presenter) = &mut host.screen
                && let Some(id) = reset_gallery(presenter, intent)
            {
                // Discard leaves the tab order on this redraw.
                if let Some(task) = host.buttons.get(&id) {
                    window.focus(task, cx);
                }
                cx.notify();
            }
        }))
        .child(item.label)
}

fn control(p: Palette, item: Control, cx: &Context<Host>) -> Stateful<Div> {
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
    let button = button(p, id, label, kind).when_some(activation, |el, intent| {
        el.on_click(cx.listener(move |this, _, window, cx| {
            if this.dialog.is_some() {
                return;
            }
            if intent.is_inspection() {
                let Screen::Inspection(session) = &mut this.screen else {
                    return;
                };
                if let Some(presenter) = session.promote(intent) {
                    pell_platform::guard_close(window, cx, Host::request_close);
                    window.set_window_title(presenter.title());
                    this.screen = Screen::Example(presenter);
                    this.focus_editor(window, cx);
                } else {
                    session.activate(intent);
                    this.schedule_read(cx);
                }
                cx.notify();
                return;
            }
            this.end_input(window, cx);
            if let Screen::Example(presenter) = &mut this.screen {
                presenter.activate(intent);
            }
            cx.notify();
        }))
    });
    let toggled = |value| if value { Toggled::True } else { Toggled::False };
    match state {
        State::Checked(done) => button
            .role(Role::CheckBox)
            .aria_toggled(toggled(done))
            .child(
                div()
                    .flex_none()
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

fn group(p: Palette, controls: impl IntoIterator<Item = Control>, cx: &Context<Host>) -> Div {
    island(p).children(controls.into_iter().map(|item| control(p, item, cx)))
}

fn heading(title: &'static str) -> Stateful<Div> {
    div()
        .id("heading")
        .role(Role::Heading)
        .aria_level(1)
        .aria_label(title)
        .child(title)
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = window_palette(window);
        let presenter = match &self.screen {
            Screen::Example(presenter) => presenter,
            Screen::Inspection(session) => return self.inspection(p, session.present(), cx),
        };
        if let Some(dialog) = &self.dialog {
            return self.confirm_close(p, dialog, cx);
        }
        let Presentation {
            dark,
            notice,
            modes,
            undo,
            content,
        } = presenter.present();
        let p = match &content {
            Content::Gallery { .. } if dark => DARK,
            Content::Gallery { .. } => LIGHT,
            _ => p,
        };
        let root = surface(p, &self.focus);
        let page = div().flex().flex_col().gap_3().px_5().py_4();
        let row = div().flex().flex_wrap().justify_between().gap_2();
        let mut sample_button = |item: Control, cx: &Context<Host>| {
            let id = item.id;
            let enabled = item.activation.is_some();
            control(p, item, cx).when(enabled, |button| {
                let focus = self
                    .buttons
                    .entry(id)
                    .or_insert_with(|| cx.focus_handle().tab_stop(true));
                button.track_focus(focus)
            })
        };
        let (page, redo, status) = match content {
            Content::Gallery {
                title,
                themes,
                help,
                commands,
                example,
                task,
                discard,
            } => {
                let section = |id: &'static str, label: &'static str| {
                    div()
                        .text_size(px(pell_design::LABEL_SIZE))
                        .text_color(rgb(p.quiet))
                        .child(gpui::text!(id = id, label))
                };
                return root
                    .child(
                        row.items_center()
                            .child(heading(title).text_size(px(28.)))
                            .child(group(p, *themes, cx)),
                    )
                    .child(section("help", help))
                    .child(section("commands", commands))
                    .child(
                        div()
                            .flex()
                            .child(group(p, modes.into_iter().chain([undo]), cx)),
                    )
                    .child(section("example", example))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(sample_button(task, cx))
                            .child(island(p).child(gallery_discard(p, discard, cx))),
                    );
            }
            Content::Source { redo, status, .. } => (
                self.editor.render(
                    p,
                    presenter.source_input().expect("active source"),
                    window,
                    cx,
                ),
                redo,
                status,
            ),
            Content::Note {
                lines,
                redo,
                status,
            } => {
                let mut page = page;
                for line in lines {
                    page = match line {
                        Line::Heading(title) => page.child(
                            heading(title)
                                .text_size(px(32.))
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                        Line::Task(item) => page.child(div().flex().child(sample_button(item, cx))),
                        Line::Paragraph(i, text) => page.child(
                            div()
                                .mb_2()
                                .text_color(rgb(p.quiet))
                                .child(gpui::text!(id = ("paragraph", i), text)),
                        ),
                    };
                }
                (page, redo, status)
            }
        };
        let mut button = |item| sample_button(item, cx);
        root.child(
            row.when_some(notice, |row, text| row.child(gpui::text!(text)))
                .when(!modes.is_empty(), |row| {
                    row.child(island(p).children(modes.into_iter().map(&mut button)))
                })
                .child(island(p).children([undo, redo].map(button))),
        )
        .child(page)
        .child(
            div()
                .mt_auto()
                .text_size(px(pell_design::LABEL_SIZE))
                .text_color(rgb(p.quiet))
                .child(gpui::text!(status)),
        )
    }
}

#[test]
fn gallery_reset_targets_the_enabled_task_only_while_discard_is_available() {
    use pell_views::presentation::Gallery;

    let mut presenter = Presenter::gallery(Gallery::default());
    let Content::Gallery { task, .. } = presenter.present().content else {
        unreachable!()
    };
    presenter.activate(task.activation.expect("toggle task"));
    let Content::Gallery { discard, .. } = presenter.present().content else {
        unreachable!()
    };
    let intent = discard.activation.expect("discard changes");
    assert_eq!(gallery_reset_target(&presenter), Some(task.id));
    assert_eq!(reset_gallery(&mut presenter, intent), Some(task.id));
    // A second mouse down can precede the disabled button's first frame.
    assert_eq!(gallery_reset_target(&presenter), None);
    assert_eq!(reset_gallery(&mut presenter, intent), None);
    let Content::Gallery { task: reset, .. } = presenter.present().content else {
        unreachable!()
    };
    assert_eq!(reset.id, task.id);
    assert!(reset.activation.is_some());
}
