//! One modal operation per window. Keep the old screen until a replacement is ready.
mod placement;

use super::{ButtonKind, Host, Palette, Screen, controls, surfaces};
use gpui::{
    Bounds, Context, Div, FocusHandle, Pixels, Role, ScrollHandle, Size, Window, div, point,
    prelude::*, px, rgb, size,
};
use pell_design::appearance::{BorderRole, MENU_GROUP_GAP, MENU_ROW_PADDING};
use pell_views::operations::{
    Continuation, FileCommand, FileCompletion, FileDelivery, FileKind, FileMenu, FilePhase,
    FileScope, FileSource, FileTarget, PickerCompletion,
};
use pell_views::presentation::{
    Intent,
    files::{Opened, labels as text},
};
use std::cell::Cell;

pub(super) struct Panel {
    pub focus: FocusHandle,
    previous: FocusHandle,
    actions: [FocusHandle; 3],
    menu: FileMenu,
    previous_was_file: bool,
    reading: FocusHandle,
    scroll: ScrollHandle,
    revealed: Cell<Option<ActionReveal>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ActionReveal {
    item: usize,
    viewport: Size<Pixels>,
    generation: u64,
}

fn reveal_action(
    previous: &Cell<Option<ActionReveal>>,
    focused: Option<ActionReveal>,
    pressing: bool,
) -> Option<usize> {
    let before = previous.replace(focused);
    focused
        .filter(|&action| before != Some(action) && !pressing)
        .map(|action| action.item)
}

fn reading_offset(key: &str, offset: Pixels, page: Pixels, limit: Pixels) -> Option<Pixels> {
    let next = match key {
        "pageup" => offset + page,
        "pagedown" => offset - page,
        "home" => px(0.),
        "end" => -limit,
        _ => return None,
    };
    Some(next.clamp(-limit, px(0.)))
}

pub(super) const FILE_BUTTON: super::ControlId = ("file-state", 0);

fn feedback(phase: &FilePhase, can_save: bool) -> Option<&'static str> {
    match phase {
        FilePhase::Menu => can_save.then_some(text::HINT),
        FilePhase::Working { kind, .. } => Some(match kind {
            FileKind::Open => text::OPENING,
            FileKind::SaveAs => text::SAVING,
        }),
        FilePhase::Failed { error, .. } => Some(error.message()),
        FilePhase::Idle | FilePhase::Picking(_) => None,
    }
}

impl Screen {
    pub(super) fn file_source(&self) -> FileSource<'_> {
        match self {
            Self::Example(p) => FileSource::Document(p),
            Self::Inspection(i) => FileSource::Inspection(i),
        }
    }
}

impl Host {
    pub(super) fn file_scope(&self) -> FileScope {
        self.file_lifecycle.scope()
    }

    fn allows_file(&self, target: FileTarget, command: FileCommand) -> bool {
        target.allows(command, self.screen.file_source(), self.file_scope())
    }

    pub(super) fn open_menu(
        &mut self,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = FileTarget::displayed(intent);
        let file_visible = self.chrome(window).show_identity;
        let menu = if file_visible && self.file_button_focused(window) {
            FileMenu::File
        } else {
            FileMenu::leading(file_visible)
        };
        let Some(command) = menu
            .commands(target, self.screen.file_source(), self.file_scope())
            .next()
        else {
            return;
        };
        if self.files.is_some() && self.retire_for_file(target, command, window, cx) {
            self.begin_panel(menu, window, cx);
        }
    }

    fn retire_for_file(
        &mut self,
        target: FileTarget,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.allows_file(target, command) {
            return false;
        }
        self.press = None;
        self.end_input(window, cx);
        self.allows_file(target, command)
    }

    fn file_button_focused(&self, window: &Window) -> bool {
        self.buttons
            .get(&FILE_BUTTON)
            .is_some_and(|handle| handle.is_focused(window))
    }

    fn begin_panel(&mut self, menu: FileMenu, window: &mut Window, cx: &mut Context<Self>) {
        // The window's input handlers own focus cues across the panel and its
        // invoker. Pointer presses clear them before opening or dismissing it.
        self.modal_press = None;
        self.file_lifecycle.open_menu();
        let focus = cx.focus_handle().tab_stop(true);
        self.panel = Some(Panel {
            focus: focus.clone(),
            actions: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            menu,
            previous_was_file: self.file_button_focused(window),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            reading: cx.focus_handle().tab_stop(false),
            scroll: ScrollHandle::new(),
            revealed: Cell::new(None),
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    fn panel_return_focus<'a>(&'a self, panel: &'a Panel, window: &Window) -> &'a FocusHandle {
        if let Some(dialog) = &self.dialog {
            &dialog.cancel
        } else if panel.previous_was_file && !self.chrome(window).show_identity {
            self.buttons.get(&("new-note", 0)).unwrap_or(&self.focus)
        } else {
            &panel.previous
        }
    }

    pub(super) fn cancel_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_lifecycle.phase().is_busy() {
            return;
        }
        if let Some(panel) = self.panel.take() {
            self.file_lifecycle.dismiss();
            let focus = self.panel_return_focus(&panel, window);
            self.focus_control(focus, window, cx);
            cx.notify();
        }
    }

    pub(super) fn pick_file(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.screen.file_source().target(self.file_scope());
        let command = if save {
            FileCommand::SaveAs
        } else {
            FileCommand::Open
        };
        self.run_file(target, command, window, cx);
    }

    pub(super) fn run_file(
        &mut self,
        target: FileTarget,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = &self.panel
            && !self
                .panel_commands(panel.menu(window, self), target)
                .any(|item| item == command)
        {
            return;
        }
        if matches!(command, FileCommand::New) {
            if self.retire_for_file(target, command, window, cx) {
                self.file_lifecycle.dismiss();
                let previous = self
                    .panel
                    .take()
                    .map(|panel| self.panel_return_focus(&panel, window).clone());
                self.request_leave(Continuation::New, previous, window, cx);
            }
            return;
        }
        let Some(files) = self.files else { return };
        if self.panel.is_none() {
            if !self.retire_for_file(target, command, window, cx) {
                return;
            }
            let file_visible = self.chrome(window).show_identity;
            let menu = match command {
                FileCommand::SaveAs if file_visible && self.dialog.is_none() => FileMenu::File,
                FileCommand::SaveAs => FileMenu::LeadingFallback,
                _ => FileMenu::leading(file_visible),
            };
            self.begin_panel(menu, window, cx);
        }
        let save = matches!(command, FileCommand::SaveAs);
        let kind = if save {
            FileKind::SaveAs
        } else {
            FileKind::Open
        };
        let Some(request) = self
            .file_lifecycle
            .start_picker(kind, self.screen.file_source())
        else {
            self.cancel_panel(window, cx);
            return;
        };
        let panel = self.panel.take().expect("active picker");
        // The native dialog owns modality. Restore the underlying tree before
        // presenting it. Its completion may arrive after the next key event.
        let focus = self.panel_return_focus(&panel, window);
        self.focus_control(focus, window, cx);
        cx.notify();
        let picker = pell_platform::pick_file(cx, save);
        cx.spawn_in(window, async move |host, cx| {
            let selected = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(picked) =
                    host.file_lifecycle
                        .picked(request, host.screen.file_source(), selected)
                else {
                    return;
                };
                host.press = None;
                host.end_input(window, cx);
                let job = match picked {
                    PickerCompletion::Job(job) => job,
                    PickerCompletion::Failed => {
                        let panel = host.panel.insert(panel);
                        window.focus(&panel.focus, cx);
                        cx.notify();
                        return;
                    }
                };
                host.panel = Some(panel);
                window.focus(&host.focus, cx);
                cx.notify();
                let job = cx.background_spawn(async move { job.execute(files) });
                cx.spawn_in(window, async move |host, cx| {
                    let result = job.await;
                    let _ =
                        host.update_in(cx, |host, window, cx| host.file_result(result, window, cx));
                })
                .detach();
            });
        })
        .detach();
    }

    fn file_result(&mut self, delivery: FileDelivery, window: &mut Window, cx: &mut Context<Self>) {
        let result = match &mut self.screen {
            Screen::Example(p) => self.file_lifecycle.deliver_document(delivery, p),
            Screen::Inspection(i) => self.file_lifecycle.deliver_inspection(delivery, i),
        };
        let Some(result) = result else {
            return;
        };
        cx.notify();
        match result {
            FileCompletion::Failed => {
                let panel = self.panel.as_ref().expect("accepted delivery has a panel");
                window.focus(&panel.focus, cx);
            }
            FileCompletion::Opened(next) => {
                let panel = self.panel.take().expect("accepted delivery has a panel");
                let previous = self.panel_return_focus(&panel, window).clone();
                self.request_leave(Continuation::Open(next), Some(previous), window, cx);
            }
            FileCompletion::Saved => {
                self.panel = None;
                self.focus_editor(window, cx);
            }
            FileCompletion::Proceed(next) => {
                self.panel = None;
                self.dialog = None;
                self.proceed(next, window, cx);
            }
        }
    }

    pub(super) fn install_opened(
        &mut self,
        next: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_focus = None;
        self.press = None;
        self.editor.reset_viewport();
        self.tab_navigation = false;
        match next {
            Opened::Editable(p) => {
                self.screen = Screen::Example(p);
                self.focus_editor(window, cx);
            }
            Opened::ReadOnly(i) => {
                self.islands = super::chrome::Islands {
                    new_note: true,
                    ..Default::default()
                };
                self.last_title = i.present().title.into();
                window.set_window_title(&self.last_title);
                self.screen = Screen::Inspection(i);
                self.scroll.set_offset(Default::default());
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn panel_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.panel else { return };
        if let Some(escape) = super::modal::Escape::from_event(event) {
            window.prevent_default();
            cx.stop_propagation();
            if !self.file_lifecycle.phase().is_busy() {
                self.modal_press = None;
                if escape == super::modal::Escape::Fresh {
                    self.cancel_panel(window, cx);
                }
            }
            return;
        }
        if self.file_lifecycle.phase().is_busy() {
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        if !super::repeated_activation(event) {
            self.modal_press = None;
        }
        let target = self.screen.file_source().target(self.file_scope());
        if let Some(command) = super::new_note::file_shortcut(event) {
            if !event.is_held {
                self.run_file(target, command, window, cx);
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if super::is_traversal(key) {
            let mut handles = vec![&panel.focus];
            for command in self.panel_commands(panel.menu(window, self), target) {
                handles.push(&panel.actions[command.index()]);
            }
            let current = handles
                .iter()
                .position(|f| f.is_focused(window))
                .unwrap_or(0);
            let step = if key.modifiers.shift {
                handles.len() - 1
            } else {
                1
            };
            // A one-row menu can cycle back to the same action after scrolling.
            panel.revealed.set(None);
            window.focus(handles[(current + step) % handles.len()], cx);
            self.tab_navigation = true;
            cx.notify();
        } else if !key.modifiers.modified()
            && panel.scroll.max_offset().y > px(0.)
            && let Some(y) = reading_offset(
                &key.key,
                panel.scroll.offset().y,
                panel.scroll.bounds().size.height,
                panel.scroll.max_offset().y,
            )
        {
            // Reading moves focus off the action so Enter cannot activate a row
            // that has scrolled out of view. Tab returns to the action loop.
            window.focus(&panel.reading, cx);
            panel.scroll.set_offset(point(px(0.), y));
            cx.notify();
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn panel_commands(
        &self,
        menu: FileMenu,
        target: FileTarget,
    ) -> impl Iterator<Item = FileCommand> {
        menu.commands(target, self.screen.file_source(), self.file_scope())
    }

    pub(super) fn file_panel(
        &self,
        p: Palette,
        panel: &Panel,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let id = self.file_lifecycle.generation();
        let phase = self.file_lifecycle.phase();
        let target = self.screen.file_source().target(self.file_scope());
        let menu = panel.menu(window, self);
        let trailing = menu == FileMenu::File;
        let action = |key: &'static str, label: &'static str, command: Option<FileCommand>| {
            let handle = command.map_or(&panel.focus, |item| &panel.actions[item.index()]);
            let kind = file_row_kind(command);
            let row = controls::menu_row(self.tab_navigation, cx, p, key, label, kind, handle)
                .child(div().min_w_0().child(label))
                .when_some(command, |row, item| {
                    row.aria_keyshortcuts(item.accessible_shortcuts()).child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_end()
                            .text_size(px(12.))
                            .when(item == FileCommand::SaveAs, |el| el.line_height(px(14.)))
                            .text_color(rgb(p.quiet))
                            .children(
                                item.shortcut_labels()
                                    .iter()
                                    .copied()
                                    .map(|label| div().child(label)),
                            ),
                    )
                });
            self.modal_action(row, key, handle, cx, move |host, window, cx| {
                if let Some(command) = command {
                    host.run_file(target, command, window, cx);
                } else if host.file_lifecycle.generation() == id {
                    host.cancel_panel(window, cx);
                }
            })
        };
        let path = phase.path();
        let details = match &self.screen {
            Screen::Example(p) if menu != FileMenu::Leading => p.file_details(),
            _ => None,
        };
        let client = window.viewport_size();
        let commands = self.panel_commands(menu, target).collect::<Vec<_>>();
        let focused = if phase.is_busy() {
            None
        } else {
            commands
                .iter()
                .map(|command| &panel.actions[command.index()])
                .chain(std::iter::once(&panel.focus))
                .position(|handle| handle.is_focused(window))
                .map(|index| ActionReveal {
                    item: usize::from(details.is_some()) + index,
                    viewport: client,
                    generation: id,
                })
        };
        if let Some(item) = reveal_action(&panel.revealed, focused, self.modal_press.is_some()) {
            // GPUI measures the current children and scrolls to the requested
            // row in prepaint, before it registers the row's pointer targets.
            panel.scroll.scroll_to_item(item);
        }
        let chrome = self.chrome(window);
        let fit = placement::Fit::new(
            client,
            menu_trigger(chrome, client.width, trailing),
            trailing,
            caption_bounds(self.caption, chrome, client.width),
        );
        let message = feedback(phase, commands.contains(&FileCommand::SaveAs));
        let failed = matches!(phase, FilePhase::Failed { .. });
        let divider = p.theme.border(BorderRole::Divider);
        let card = super::modal::menu_card(("file", id), p)
            .track_scroll(&panel.scroll)
            .track_focus(&panel.reading)
            .role(Role::Dialog)
            .aria_keyshortcuts("PageUp PageDown Home End")
            .aria_label(if trailing || self.dialog.is_some() {
                text::TITLE
            } else if details.is_some() {
                text::START_WITH_SAVE
            } else {
                text::START
            })
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .absolute()
            .top_0()
            .left_0()
            .w(fit.width())
            .max_h(fit.max_height())
            .occlude()
            .text_size(px(pell_design::LABEL_SIZE))
            .text_color(rgb(p.ink))
            .when_some(details, |el, details| {
                let state = details.state();
                let destination = details.destination_label();
                let name = details.identity.name;
                el.child(
                    div()
                        .id("file-details")
                        .px(px(MENU_ROW_PADDING))
                        .py_1()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .line_height(px(16.))
                        .role(Role::Group)
                        .aria_label(name.clone())
                        .aria_description(state)
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(gpui::Text::new_inaccessible(name.into())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .text_size(px(12.))
                                .text_color(rgb(p.quiet))
                                .child(gpui::Text::new_inaccessible(state.into()))
                                .child(
                                    div()
                                        .max_w_full()
                                        .whitespace_normal()
                                        .child(gpui::text!(id = "file-destination", destination)),
                                ),
                        ),
                )
            })
            .when(!phase.is_busy(), |el| {
                el.children(
                    commands
                        .into_iter()
                        .map(|command| action(command.id(), command.label(), Some(command))),
                )
                .child(action("cancel", text::CANCEL, None))
                .when_some(
                    divider.filter(|_| message.is_some() || path.is_some()),
                    |el, stroke| {
                        el.child(
                            div()
                                .mx(px(MENU_ROW_PADDING))
                                .my(px((MENU_GROUP_GAP - stroke.width) / 2.))
                                .h(px(stroke.width))
                                .flex_none()
                                .bg(surfaces::color(stroke.color)),
                        )
                    },
                )
            })
            .when_some(message, |el, message| {
                el.child(feedback_line(id, message, failed, p))
            })
            .when_some(path, |el, path| {
                el.child(
                    div()
                        .px(px(MENU_ROW_PADDING))
                        .pb_1()
                        .flex_none()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(path.display().to_string()),
                )
            });
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_any_mouse_down(cx.listener(move |host, _, window, cx| {
                        window.prevent_default();
                        if host.file_lifecycle.generation() == id {
                            host.cancel_panel(window, cx);
                        }
                        cx.stop_propagation();
                    })),
            )
            .child(fit.place(card))
    }
}

impl Panel {
    fn menu(&self, window: &Window, host: &Host) -> FileMenu {
        if self.menu == FileMenu::File && !host.chrome(window).show_identity {
            FileMenu::LeadingFallback
        } else {
            self.menu
        }
    }
}

#[test]
fn file_card_reveals_cancel_on_open_and_follows_focus_and_resize() {
    let previous = Cell::new(None);
    // Details are the first child, followed by Save As and Cancel.
    let cancel = ActionReveal {
        item: 2,
        viewport: size(px(430.), px(390.)),
        generation: 1,
    };
    let save = ActionReveal { item: 1, ..cancel };
    assert_eq!(reveal_action(&previous, Some(cancel), false), Some(2));
    assert_eq!(reveal_action(&previous, Some(save), false), Some(1));
    assert_eq!(reveal_action(&previous, Some(cancel), false), Some(2));
    assert_eq!(reveal_action(&previous, Some(cancel), false), None);

    let resized = ActionReveal {
        viewport: size(px(630.), px(430.)),
        ..cancel
    };
    assert_eq!(reveal_action(&previous, Some(resized), false), Some(2));
    assert_eq!(reveal_action(&previous, None, false), None);
    assert_eq!(reveal_action(&previous, Some(resized), false), Some(2));
    assert_eq!(reveal_action(&previous, Some(save), true), None);
    assert_eq!(reveal_action(&previous, Some(save), false), None);
}

#[test]
fn keyboard_can_page_through_a_destination_taller_than_the_menu() {
    let page = px(320.);
    let limit = px(1150.);
    for (key, offset, expected) in [
        ("pageup", -1100., -780.),
        ("pageup", -100., 0.),
        ("pagedown", -100., -420.),
        ("pagedown", -1000., -1150.),
        ("home", -1150., 0.),
        ("end", 0., -1150.),
    ] {
        assert_eq!(
            reading_offset(key, px(offset), page, limit),
            Some(px(expected))
        );
    }
    assert_eq!(reading_offset("enter", px(0.), page, limit), None);
}

fn file_row_kind(command: Option<FileCommand>) -> ButtonKind {
    match command {
        Some(FileCommand::New | FileCommand::SaveAs) => ButtonKind::InlineAffirmative,
        Some(FileCommand::Open) | None => ButtonKind::Quiet,
    }
}

#[test]
fn file_commands_keep_menu_faces_in_every_border_policy() {
    use pell_design::appearance::{BorderPolicy, ShapeProfile, Theme};

    for borders in [
        BorderPolicy::Subtle,
        BorderPolicy::Defined,
        BorderPolicy::Minimal,
        BorderPolicy::HighContrast,
    ] {
        let theme = Theme {
            borders,
            ..Theme::default()
        };
        for (command, ink) in [
            (Some(FileCommand::New), theme.palette().accent),
            (Some(FileCommand::SaveAs), theme.palette().accent),
            (Some(FileCommand::Open), theme.palette().ink),
            (None, theme.palette().ink),
        ] {
            let role = file_row_kind(command);
            let face = theme.menu_row(role);
            assert_eq!(face.radius, 7.);
            assert_eq!(face.foreground.rgb, ink);
            assert_eq!(face.fill.alpha, 0.);
            assert_eq!(face.border, None);
            assert_eq!(face.hover.rgb, theme.palette().hover);
            assert_eq!(face.pressed.rgb, theme.palette().pressed);
            assert_eq!(face.focus, Some(theme.focus_ring().stroke));

            let square = Theme {
                shape: ShapeProfile {
                    surface_radius: 0.,
                    ..theme.shape
                },
                ..theme
            };
            assert_eq!(square.menu_row(role).radius, 0.);
        }
    }
}

fn feedback_line(
    attempt: u64,
    message: &'static str,
    failed: bool,
    p: Palette,
) -> gpui::Stateful<Div> {
    // The attempt ID stays stable on redraw and changes for an identical retry.
    let line = div()
        .id(("file-feedback", attempt))
        .px(px(MENU_ROW_PADDING))
        .py_1()
        .flex_none()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(if failed { p.danger } else { p.quiet }));
    if failed {
        line.font_weight(gpui::FontWeight::MEDIUM)
            .role(Role::Status)
            .aria_label(message)
            .aria_value(message)
            .a11y_synthetic_children(|b| {
                b.parent_node().set_live(gpui::accesskit::Live::Polite);
            })
            .child(gpui::Text::new_inaccessible(message.into()))
    } else {
        line.child(gpui::text!(message))
    }
}

fn caption_bounds(
    caption: pell_platform::Caption,
    chrome: super::chrome::Chrome,
    client: Pixels,
) -> Option<Bounds<Pixels>> {
    match caption {
        pell_platform::Caption::System => None,
        pell_platform::Caption::TrafficLights => Some(Bounds::new(
            point(px(0.), px(0.)),
            size(chrome.leading, chrome.depth),
        )),
        pell_platform::Caption::Overlay { right, height } => Some(Bounds::new(
            point(client - right, px(0.)),
            size(right, height),
        )),
    }
}

fn menu_trigger(chrome: super::chrome::Chrome, client: Pixels, trailing: bool) -> Bounds<Pixels> {
    use super::frame::{GROUP, IDENTITY, TOP};
    use pell_design::ISLAND_INSET;

    let (left, width) = if trailing {
        (client - chrome.trailing - px(IDENTITY), px(IDENTITY))
    } else {
        (chrome.new_left(), chrome.button + px(2. * ISLAND_INSET))
    };
    Bounds::new(point(left, px(TOP)), size(width, px(GROUP)))
}

#[test]
fn file_feedback_guidance_work_and_failure() {
    use pell_views::operations::FileError;
    use std::path::Path;

    let guidance = FilePhase::Menu;
    assert_eq!(feedback(&guidance, true), Some(text::HINT));
    assert_eq!(feedback(&guidance, false), None);
    assert_eq!(guidance.path(), None);

    let path = Path::new("note.txt");
    for (kind, progress, error) in [
        (FileKind::Open, text::OPENING, FileError::Read),
        (FileKind::SaveAs, text::SAVING, FileError::Exists),
    ] {
        let working = FilePhase::Working {
            kind,
            path: path.to_owned(),
        };
        assert_eq!(feedback(&working, false), Some(progress));
        assert_eq!(working.path(), Some(path));

        let message = error.message();
        let failed = FilePhase::Failed {
            kind,
            path: Some(path.to_owned()),
            error,
        };
        assert_eq!(feedback(&failed, false), Some(message));
        assert_eq!(failed.path(), Some(path));
    }

    let picker_failure = FilePhase::Failed {
        kind: FileKind::SaveAs,
        error: FileError::Write,
        path: None,
    };
    assert_eq!(feedback(&picker_failure, true), Some(text::WRITE));
    assert_eq!(picker_failure.path(), None);
}

#[test]
fn file_feedback_identical_retry_creates_a_fresh_status() {
    use gpui::Element;
    use pell_views::operations::FileError;

    let render_failure = |attempt| {
        let failed = FilePhase::Failed {
            kind: FileKind::SaveAs,
            path: Some("existing.txt".into()),
            error: FileError::Exists,
        };
        feedback_line(
            attempt,
            feedback(&failed, true).expect("failure feedback"),
            matches!(failed, FilePhase::Failed { .. }),
            Palette::for_scheme(pell_design::appearance::ColorScheme::Light),
        )
    };
    let failure = render_failure(2);
    let redraw = render_failure(2);
    let retry = render_failure(3);
    assert_eq!(Element::id(&failure), Element::id(&redraw));
    assert_ne!(Element::id(&failure), Element::id(&retry));
    for line in [failure, redraw, retry] {
        assert_eq!(line.a11y_role(), Some(Role::Status));
        let mut node = gpui::accesskit::Node::new(Role::Status);
        line.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some(text::EXISTS));
        assert_eq!(node.value(), Some(text::EXISTS));
    }
}

#[test]
fn popup_tracks_its_invoker_and_stays_inside_the_client() {
    use pell_platform::Caption;
    for width in [430., 430.5, 629.75, 630., 930., 930.25, 4300.75] {
        for native in [
            Caption::System,
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.25),
                height: px(68.5),
            },
        ] {
            let client = size(px(width), px(380.));
            let frame = super::chrome::Chrome::layout(native, client.width);
            let plus = menu_trigger(frame, client.width, false);
            let identity = menu_trigger(frame, client.width, true);
            let caption = caption_bounds(native, frame, client.width);
            let start = placement::Fit::new(client, plus, false, caption);
            let end = placement::Fit::new(client, identity, true, caption);
            assert_eq!(start.width(), px(220.));
            assert_eq!(end.width(), px(220.));
            assert_eq!(
                start.origin(px(180.)),
                point(frame.new_left().max(px(10.)), plus.bottom() + px(6.))
            );
            assert_eq!(
                end.origin(px(180.)),
                point(
                    client.width - frame.trailing.max(px(10.)) - end.width(),
                    identity.bottom() + px(6.)
                )
            );
            assert_eq!(plus.bottom(), px(51.));
            assert_eq!(identity.bottom(), px(51.));
        }
    }
}
