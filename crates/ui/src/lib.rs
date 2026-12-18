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
mod chrome;
mod close;
mod editor;
mod files;
mod frame;
mod icon;
mod inspection;
mod modal;
mod new_note;
mod patterns;
mod viewport;
use gpui::{
    Context, Div, FocusHandle, FontWeight, Render, Role, Stateful, Toggled, Window, div,
    prelude::*, px, rgb,
};
use icon::Icon;
use pell_design::{DARK, LIGHT, Palette};
use pell_platform::{Backdrop, Surface};
use pell_views::presentation::{Content, Control, Inspection, Intent, Presenter, State};

pub fn run(presenter: Presenter) {
    launch(presenter.title(), Screen::Example(presenter), None);
}

pub fn inspect(session: Inspection) {
    launch(session.present().title, Screen::Inspection(session), None);
}

enum Screen {
    Example(Presenter),
    Inspection(Inspection),
}

use pell_views::presentation::files::Files;

pub fn desktop(files: Files, initial: Option<Inspection>) {
    let screen = initial.map_or_else(
        || Screen::Example(Presenter::untitled()),
        Screen::Inspection,
    );
    let title = match &screen {
        Screen::Example(p) => p.title(),
        Screen::Inspection(i) => i.present().title,
    };
    launch(title, screen, Some(files));
}

fn launch(title: &'static str, screen: Screen, files: Option<Files>) {
    pell_platform::run(title, move |window, cx: &mut Context<Host>| {
        if files.is_some()
            || matches!(&screen, Screen::Example(presenter) if presenter.is_editable())
        {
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
            #[cfg(target_os = "macos")]
            lights: None,
            islands: Default::default(),
            caption: pell_platform::caption(window),
            #[cfg(windows)]
            caption_key: None,
            last_title: title.into(),
            files,
            panel: None,
            file_lifecycle: Default::default(),
            tab_navigation: false,
            dialog: None,
            buttons: Default::default(),
            press: None,
            modal_press: None,
            patterns: None,
            note_focus: None,
            note_scroll: gpui::ScrollHandle::new(),
            focus,
            screen,
            editor: editor::Editor::new(window, cx),
            scroll: gpui::ScrollHandle::new(),
        };
        if let Screen::Example(presenter) = &mut host.screen
            && let Some(decision) = pell_views::operations::Decision::at_launch(presenter)
        {
            host.show_confirmation(decision, window, cx);
        } else if matches!(&host.screen, Screen::Example(presenter) if presenter.source_input().is_some())
        {
            host.focus_editor(window, cx);
        }
        host.schedule_read(cx);
        host
    });
}

type ControlId = (&'static str, usize);

struct Host {
    islands: chrome::Islands,
    caption: pell_platform::Caption,
    #[cfg(windows)]
    caption_key: Option<chrome::CaptionKey>,
    last_title: String,
    files: Option<Files>,
    panel: Option<files::Panel>,
    file_lifecycle: pell_views::operations::FileLifecycle,
    #[cfg(target_os = "macos")]
    lights: Option<gpui::Pixels>,
    tab_navigation: bool,
    dialog: Option<close::Dialog>,
    // Sample controls leave the tree during confirmation. Keep their focus
    // handles so cancellation can return to the exact invoking control.
    buttons: std::collections::HashMap<ControlId, FocusHandle>,
    press: Option<frame::Press>,
    modal_press: Option<modal::Press>,
    patterns: Option<Box<patterns::Gallery>>,
    note_focus: Option<frame::NoteFocus>,
    note_scroll: gpui::ScrollHandle,
    focus: FocusHandle,
    screen: Screen,
    editor: editor::Editor,
    scroll: gpui::ScrollHandle,
}

impl Host {
    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            self.press = None;
            self.modal_press = None;
            return;
        }
        if window
            .focused(cx)
            .is_none_or(|handle| !handle.is_rendered(window))
        {
            if let Some(focus) = self.patterns.as_ref().and_then(|g| g.default_focus()) {
                self.modal_press = None;
                window.focus(focus, cx);
            } else if let Some(panel) = &self.panel {
                window.focus(
                    if self.file_lifecycle.phase().is_busy() {
                        &self.focus
                    } else {
                        &panel.focus
                    },
                    cx,
                );
            } else if let Some(dialog) = &self.dialog {
                window.focus(&dialog.cancel, cx);
            } else if let Screen::Example(presenter) = &self.screen
                && presenter.is_editable()
            {
                self.focus_document(&presenter.present(), None, window, cx);
            } else {
                window.focus(&self.focus, cx);
            }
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
    application(id, p)
        .track_focus(focus)
        .overflow_y_scroll()
        .p_6()
        .pt(px(60.))
        .flex()
        .flex_col()
        .gap_5()
}

fn application(id: impl Into<gpui::ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Application)
        .size_full()
        .bg(backdrop(p, Surface::Window))
        .text_color(rgb(p.ink))
        .text_size(px(pell_design::BODY_SIZE))
}

const BUTTON_PADDING: f32 = 9.;
const BUTTON_GAP: f32 = 2.;

fn island(p: Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(BUTTON_GAP))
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

// Buttons block pointer hits on the surface, so both share this capture hook.
fn pointer_focus(element: Stateful<Div>, cx: &Context<Host>) -> Stateful<Div> {
    element.capture_any_mouse_down(cx.listener(clear_focus_cues))
}

fn clear_focus_cues(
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
fn repeated_activation(event: &gpui::KeyDownEvent) -> bool {
    event.is_held && matches!(event.keystroke.key.as_str(), "space" | "enter")
}

fn button(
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

fn gallery_discard(
    tab_navigation: bool,
    p: Palette,
    item: Control,
    cx: &Context<Host>,
) -> Stateful<Div> {
    // GPUI focuses the button (or its focusable parent) on mouse down, before
    // click. The old enabled hitbox can still receive a press before redraw.
    let Some(intent) = item.activation else {
        return button(
            tab_navigation,
            cx,
            p,
            item.id,
            item.label,
            ButtonKind::Disabled,
        )
        .child(item.label);
    };
    button(
        tab_navigation,
        cx,
        p,
        item.id,
        item.label,
        ButtonKind::Destructive,
    )
    .capture_any_mouse_down(cx.listener(|host, _, window, _| {
        if let Screen::Example(presenter) = &host.screen
            && gallery_reset_target(presenter).is_none()
        {
            window.prevent_default();
        }
    }))
    .on_click(cx.listener(move |host, _, window, cx| {
        if host.dialog.is_none()
            && !host.showing_pattern()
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

fn control(tab_navigation: bool, p: Palette, item: Control, cx: &Context<Host>) -> Stateful<Div> {
    control_face(tab_navigation, p, item, None, cx)
}

fn control_face(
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
        self.islands = Default::default();
        #[cfg(not(windows))]
        {
            self.caption = pell_platform::caption(window);
        }
        #[cfg(target_os = "macos")]
        if !window.is_fullscreen() {
            let left = self.chrome(window).edge
                + px(
                    if window.viewport_size().width <= px(pell_design::placement::COMPACT_WIDTH) {
                        5.
                    } else {
                        8.
                    },
                );
            if self.lights != Some(left) {
                self.lights = Some(left);
                window.set_traffic_light_position(gpui::point(left, px(24.)));
            }
        }
        let content = pointer_focus(self.content(window, cx), cx)
            // Native caption presses fall outside the client hitbox.
            .on_mouse_down_out(cx.listener(clear_focus_cues))
            .on_key_down(cx.listener(|host, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                // Let the focused button arm first. On Windows, propagating
                // Space to TranslateMessage can queue a character behind the
                // release that restores the editor.
                #[cfg(windows)]
                if is_button_space(key)
                    && (host.panel.is_some()
                        || host.dialog.is_some()
                        || host.showing_pattern()
                        || host
                            .buttons
                            .values()
                            .any(|button| button.is_focused(window)))
                {
                    cx.stop_propagation();
                    return;
                }
                if host.patterns.is_none() && host.new_shortcut(event, window, cx) {
                    return;
                }
                if !is_traversal(key) {
                    return;
                }
                host.modal_press = None;
                host.tab_navigation = true;
                if key.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.notify();
                cx.stop_propagation();
            }));
        #[cfg(windows)]
        self.sync_caption(window, cx);
        chrome::window(content, window, self.caption, self.islands)
    }
}

#[cfg(any(windows, test))]
fn is_button_space(key: &gpui::Keystroke) -> bool {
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

fn is_traversal(key: &gpui::Keystroke) -> bool {
    let mods = key.modifiers;
    key.key == "tab" && !mods.control && !mods.platform && !mods.alt
}

impl Host {
    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = window_palette(window);
        let body = if self.panel.is_some() && self.dialog.is_some() {
            application("waiting", p).track_focus(&self.focus)
        } else {
            self.screen_content(p, window, cx)
        };
        if let Some(panel) = &self.panel {
            let overlay = self.file_panel(p, panel, window, cx);
            body.child(overlay)
                .capture_key_down(cx.listener(Host::panel_key))
        } else {
            body
        }
    }

    fn screen_content(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let presenter = match &self.screen {
            Screen::Example(presenter) => presenter,
            Screen::Inspection(session) => {
                self.islands.new_note = true;
                let view = session.present();
                // Rekey the tree across pickers to retire held presses, but keep
                // the focus targets alive for a canceled Open.
                for id in std::iter::once(inspection::LISTING).chain(
                    view.navigation
                        .iter()
                        .chain(view.edit_copy.as_ref().map(|(item, _)| item))
                        .filter(|item| item.activation.is_some())
                        .map(|item| item.id),
                ) {
                    self.buttons
                        .entry(id)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true));
                }
                let root = self.inspection(p, view, window, cx);
                let new = session.new_note();
                let page = session.page_id();
                return root.child(
                    self.new_button(p, new, window, cx)
                        .id(("inspection-new", page)),
                );
            }
        };
        let title = presenter
            .file_identity()
            .map_or_else(|| presenter.title().to_owned(), |i| i.title);
        if self.last_title != title {
            window.set_window_title(&title);
            self.last_title = title;
        }
        if let Some(dialog) = &self.dialog {
            return self.confirm_close(p, dialog, cx);
        }
        let view = presenter.present();
        let Content::Gallery {
            title,
            themes,
            help,
            commands,
            example,
            task,
            discard,
        } = view.content
        else {
            let input = presenter.source_input();
            return self.document_frame(p, view, input, window, cx);
        };
        let p = if view.dark { DARK } else { LIGHT };
        let gallery = self
            .patterns
            .get_or_insert_with(|| Box::new(patterns::Gallery::new(cx)));
        let reveal = gallery.reveal_on_change(window, &self.buttons);
        if let Some(view) = gallery.view() {
            return self.pattern_card(view, p, reveal, window, cx);
        }
        let root = surface(p, &self.focus).track_scroll(&gallery.launch_scroll);
        let row = div().flex().flex_wrap().justify_between().gap_2();
        let section = |id: &'static str, label: &'static str| {
            div()
                .text_size(px(pell_design::LABEL_SIZE))
                .text_color(rgb(p.quiet))
                .child(gpui::text!(id = id, label))
        };
        let scroll = gallery.launch_scroll.clone();
        let mut group = |controls: Vec<Control>| {
            let focus = controls
                .iter()
                .position(|item| reveal == Some(patterns::Key::Control(item.id)));
            let row = island(p).children(
                controls
                    .into_iter()
                    .map(|item| self.tracked_button(p, item, None, cx)),
            );
            row.when_some(focus, |row, i| patterns::reveal_control(row, i, &scroll))
        };
        let themes = group(Vec::from(*themes));
        let commands_row = group(view.modes.into_iter().chain([view.undo]).collect());
        let task_focus = [task.id, discard.id]
            .iter()
            .position(|&id| reveal == Some(patterns::Key::Control(id)));
        let enabled = discard.activation.is_some().then_some(discard.id);
        let reset = gallery_discard(self.tab_navigation, p, discard, cx)
            .when_some(enabled, |button, id| {
                button.track_focus(self.button_focus(id, cx))
            });
        root.child(
            row.items_center()
                .child(heading(title).text_size(px(28.)))
                .child(themes),
        )
        .child(section("help", help))
        .child(section("commands", commands))
        .child(div().flex().child(commands_row))
        .child(section("example", example))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(self.tracked_button(p, task, None, cx))
                .child(island(p).child(reset))
                .when_some(task_focus, |row, i| {
                    patterns::reveal_control(row, i, &scroll)
                }),
        )
        .child(self.pattern_launchers(p, reveal, cx))
    }
}

impl Host {
    fn activate(
        &mut self,
        id: ControlId,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() || self.panel.is_some() || self.showing_pattern() {
            return;
        }
        if intent.is_new() {
            if self.files.is_some() {
                self.open_menu(intent, window, cx);
            } else {
                self.request_new(intent, window, cx);
            }
            return;
        }
        if intent.is_inspection() {
            let Screen::Inspection(session) = &mut self.screen else {
                return;
            };
            if let Some(presenter) = session.promote(intent) {
                if self.files.is_none() {
                    pell_platform::guard_close(window, cx, Host::request_close);
                }
                self.last_title = presenter.title().into();
                window.set_window_title(&self.last_title);
                self.screen = Screen::Example(presenter);
                self.focus_editor(window, cx);
            } else if inspection::navigate(session, intent) {
                // Both navigation buttons are unavailable while the page loads.
                window.focus(&self.buttons[&inspection::LISTING], cx);
                self.schedule_read(cx);
            }
            cx.notify();
            return;
        }
        self.end_input(window, cx);
        if let Screen::Example(presenter) = &mut self.screen {
            let before = presenter.source_input();
            presenter.activate(intent);
            if !presenter.is_editable() {
                cx.notify();
                return;
            }
            let after = presenter.source_input();
            if let (Some(before), Some(after)) = (&before, &after) {
                self.editor.reveal_change(before, after);
            }
            let view = presenter.present();
            self.focus_document(&view, Some(id), window, cx);
        }
        cx.notify();
    }

    fn button_focus(&mut self, id: ControlId, cx: &Context<Self>) -> &FocusHandle {
        self.buttons
            .entry(id)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
    }

    fn tracked_button(
        &mut self,
        p: Palette,
        mut item: Control,
        icon: Option<Icon>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if self.panel.is_some() {
            let enabled = item.activation.take().is_some();
            if let Some(icon) = icon {
                let face = button(false, cx, p, item.id, item.label, ButtonKind::Disabled);
                return icon.decorate(face, p, item.label, enabled);
            }
        }
        let id = item.id;
        let activation = item.activation;
        control_face(self.tab_navigation, p, item, icon, cx).when_some(
            activation,
            |button, intent| {
                let focus = self.button_focus(id, cx);
                if intent.is_document() {
                    frame::AccessibleFocus::Button(intent).track(button, focus, cx)
                } else {
                    button.track_focus(focus)
                }
            },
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
