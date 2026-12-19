//! Native gallery binding for one synthetic document collection.
mod files;
mod glyph;
mod strip;

use super::super::{
    ButtonKind, Host, Palette, application, button,
    chrome::{Chrome, WorkspaceIslands},
    controls, heading, island, modal, viewport,
};
use files::{Files, FilesMode};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, FontWeight, KeyDownEvent, KeyboardButton, MouseButton,
    Pixels, Role, ScrollHandle, Size, Stateful, Window, div, prelude::*, px,
};
use pell_design::placement::{GROUP, TOP, workspace};
use pell_platform::Caption;
use pell_views::presentation::gallery_documents::{
    self as docs, Collection, Decision, DocumentId, Focus, Row, Sample, View,
};
use std::collections::HashMap;
use strip::Strip;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Key {
    Tab(DocumentId),
    TabClose(DocumentId),
    Row(DocumentId),
    Close(DocumentId),
    SingleClose(DocumentId),
    Sample(Sample),
    Overflow,
    Dismiss,
    Reset,
    Cancel,
    Discard,
    Files,
    DismissFiles,
    FilesReset,
    Splitter,
}

#[derive(Clone)]
enum Action {
    Decide(Decision),
    Switch(DocumentId, Option<Decision>),
    Sample(Sample),
    OpenOverflow,
    DismissOverflow,
    Reset,
    OpenFiles,
    DismissFiles,
    RevealFileClose(DocumentId),
}

fn header_dismissal(overflow: bool, files: FilesMode) -> Option<(Key, Action)> {
    if overflow {
        Some((Key::Dismiss, Action::DismissOverflow))
    } else if files == FilesMode::Sheet {
        Some((Key::DismissFiles, Action::DismissFiles))
    } else {
        None
    }
}

enum Destination {
    Document(Focus, Key),
    AfterOverflow,
    Files,
    AfterFiles,
}

#[derive(Clone, Copy, PartialEq)]
struct Reveal {
    key: Key,
    width: Pixels,
    height: Pixels,
    scale: f32,
    epoch: usize,
}

fn update_reveal(last: &mut Option<Reveal>, next: Option<Reveal>) -> Option<Key> {
    (std::mem::replace(last, next) != next)
        .then_some(next)
        .flatten()
        .map(|reveal| reveal.key)
}

fn surface_accepts(
    confirming: bool,
    overflow: bool,
    files: FilesMode,
    empty: bool,
    key: Key,
) -> bool {
    if confirming {
        return matches!(key, Key::Cancel | Key::Discard);
    }
    if overflow {
        return matches!(key, Key::Dismiss | Key::Row(_));
    }
    if collection_row(key) || key == Key::DismissFiles {
        return files != FilesMode::Closed;
    }
    match key {
        Key::Cancel | Key::Discard | Key::Dismiss => false,
        Key::Splitter => files == FilesMode::Dock,
        Key::FilesReset => files != FilesMode::Closed && empty,
        _ => files != FilesMode::Sheet,
    }
}

fn collection_row(key: Key) -> bool {
    matches!(key, Key::Row(_) | Key::Close(_))
}

fn collection_focus_keys<'a>(view: &'a View<'_>, dismiss: Key) -> impl Iterator<Item = Key> + 'a {
    let files = dismiss == Key::DismissFiles;
    std::iter::once(dismiss).chain(view.rows().iter().flat_map(move |row| {
        let id = row.id;
        [
            Some(Key::Row(id)),
            view.close(id).filter(|_| files).map(|_| Key::Close(id)),
        ]
        .into_iter()
        .flatten()
    }))
}

fn next_collection_focus(
    view: &View<'_>,
    dismiss: Key,
    focused: Option<Key>,
    reverse: bool,
) -> Key {
    let mut keys = collection_focus_keys(view, dismiss).collect::<Vec<_>>();
    if dismiss == Key::DismissFiles && view.rows().is_empty() {
        keys.push(Key::FilesReset);
    }
    if keys.is_empty() {
        return dismiss;
    }
    let current = keys.iter().position(|key| Some(*key) == focused);
    let index = if reverse {
        current
            .and_then(|i| i.checked_sub(1))
            .unwrap_or(keys.len() - 1)
    } else {
        current.map_or(0, |i| (i + 1) % keys.len())
    };
    keys[index]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Press {
    epoch: usize,
    key: Key,
    button: Option<KeyboardButton>,
}

pub(crate) struct Workspace {
    documents: Collection,
    files: Files,
    sample: Sample,
    overflow: bool,
    epoch: usize,
    drag_epoch: usize,
    focus: HashMap<Key, FocusHandle>,
    preferred: Key,
    pending: Option<Destination>,
    scroll: ScrollHandle,
    overflow_anchor: Option<gpui::Pixels>,
    invoking: Option<Key>,
    press: Option<Press>,
    last_reveal: Option<Reveal>,
    geometry: Option<(Size<Pixels>, f32, Caption)>,
}

impl Workspace {
    pub(crate) fn new(cx: &Context<Host>) -> Self {
        let documents = Collection::new(Sample::Many);
        let rows = documents.view();
        let keys = rows
            .rows()
            .iter()
            .flat_map(|row| {
                [
                    Key::Tab(row.id),
                    Key::TabClose(row.id),
                    Key::Row(row.id),
                    Key::Close(row.id),
                    Key::SingleClose(row.id),
                ]
            })
            .chain([
                Key::Sample(Sample::Single),
                Key::Sample(Sample::Many),
                Key::Overflow,
                Key::Dismiss,
                Key::Reset,
                Key::Cancel,
                Key::Discard,
                Key::Files,
                Key::DismissFiles,
                Key::FilesReset,
                Key::Splitter,
            ]);
        let focus = keys
            .map(|key| (key, cx.focus_handle().tab_stop(true)))
            .collect();
        Self {
            documents: Collection::new(Sample::Single),
            files: Files::new(),
            sample: Sample::Single,
            overflow: false,
            epoch: 0,
            drag_epoch: 0,
            focus,
            preferred: Key::Sample(Sample::Single),
            pending: None,
            scroll: ScrollHandle::new(),
            overflow_anchor: None,
            invoking: None,
            press: None,
            last_reveal: None,
            geometry: None,
        }
    }

    pub(crate) fn default_focus(&self) -> &FocusHandle {
        &self.focus[&self.preferred]
    }

    #[cfg(windows)]
    pub(crate) fn has_control_focus(&self, window: &Window) -> bool {
        self.focus.values().any(|focus| focus.is_focused(window))
    }

    pub(crate) fn interrupt_drag(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        self.clear_press();
        self.files.resize = None;
        self.drag_epoch += 1;
        cx.stop_active_drag(window);
    }

    pub(crate) fn clear_press(&mut self) {
        self.press = None;
    }

    fn focused_key(&self, window: &Window) -> Option<Key> {
        self.focus
            .iter()
            .find_map(|(&key, focus)| focus.is_focused(window).then_some(key))
    }

    fn accepts(&self, epoch: usize, key: Key) -> bool {
        if epoch != self.epoch {
            return false;
        }
        let view = self.documents.view();
        surface_accepts(
            view.close_confirmation().is_some(),
            self.overflow,
            self.files.mode,
            view.rows().is_empty(),
            key,
        )
    }

    pub(crate) fn traverse_overflow(
        &self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) -> bool {
        let view = self.documents.view();
        if view.close_confirmation().is_some() {
            return false;
        }
        let dismiss = if self.overflow {
            Key::Dismiss
        } else if self.files.mode == FilesMode::Sheet {
            Key::DismissFiles
        } else {
            return false;
        };
        let key = next_collection_focus(&view, dismiss, self.focused_key(window), reverse);
        let Some(focus) = self.focus.get(&key) else {
            return false;
        };
        window.focus(focus, cx);
        true
    }

    fn change(&mut self, action: Action, origin: Key) -> bool {
        match action {
            Action::Decide(decision) => {
                let Some(focus) = self.documents.activate_with_focus(decision) else {
                    return false;
                };
                if focus == Focus::CancelClose {
                    self.invoking = Some(origin);
                }
                let origin = if matches!(origin, Key::Cancel | Key::Discard) {
                    self.invoking.take().unwrap_or(origin)
                } else {
                    origin
                };
                self.pending = Some(Destination::Document(focus, origin));
            }
            Action::Switch(id, decision) => {
                let focus = if let Some(decision) = decision {
                    let Some(focus) = self.documents.activate_with_focus(decision) else {
                        return false;
                    };
                    focus
                } else {
                    Focus::Row(id)
                };
                let origin = if self.overflow { Key::Overflow } else { origin };
                self.pending = Some(Destination::Document(focus, origin));
                self.overflow = false;
            }
            Action::Sample(sample) => {
                self.sample = sample;
                self.reset();
                self.preferred = Key::Sample(sample);
            }
            Action::Reset => {
                self.reset();
                self.pending = self
                    .documents
                    .view()
                    .active()
                    .map(|id| Destination::Document(Focus::Row(id), origin));
            }
            Action::OpenOverflow => {
                self.overflow = true;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
                self.pending = self
                    .documents
                    .view()
                    .active()
                    .map(|id| Destination::Document(Focus::Row(id), Key::Dismiss));
            }
            Action::DismissOverflow => {
                self.overflow = false;
                self.pending = Some(Destination::AfterOverflow);
            }
            Action::OpenFiles => {
                self.files.open = true;
                self.pending = Some(Destination::Files);
            }
            Action::DismissFiles => {
                self.files.open = false;
                self.pending = Some(Destination::AfterFiles);
            }
            Action::RevealFileClose(id) => {
                self.pending = Some(Destination::Document(Focus::Row(id), origin));
            }
        }
        self.epoch += 1;
        true
    }

    fn reset(&mut self) {
        self.documents = Collection::new(self.sample);
        self.overflow = false;
        self.invoking = None;
    }

    fn resolve_focus(&mut self, strip: &Strip, window: &Window) -> Option<Key> {
        let view = self.documents.view();
        if let Some(target) = self.pending.take() {
            let (target, origin) = match target {
                Destination::Document(target, origin) => (target, origin),
                Destination::AfterOverflow => {
                    if self.files.mode == FilesMode::Sheet {
                        return Some(files_focus(&view));
                    }
                    return overflow_return(&view, &strip.fit);
                }
                Destination::AfterFiles => return Some(Key::Files),
                Destination::Files => return Some(files_focus(&view)),
            };
            return Some(match target {
                Focus::CancelClose => Key::Cancel,
                Focus::Empty => {
                    self.overflow = false;
                    if self.files.open {
                        Key::FilesReset
                    } else {
                        Key::Reset
                    }
                }
                Focus::Row(id) => resolve_document_row(
                    &view,
                    id,
                    origin,
                    self.files.mode,
                    &mut self.overflow,
                    strip.contains(view.rows(), id),
                ),
            });
        }
        if view.close_confirmation().is_some() {
            return None;
        }
        if self.overflow {
            return match self.focused_key(window) {
                Some(Key::Dismiss | Key::Row(_)) => None,
                _ => view.active().map(Key::Row),
            };
        }
        if self.files.mode == FilesMode::Sheet
            && !self
                .focused_key(window)
                .is_some_and(|key| self.accepts(self.epoch, key))
        {
            return Some(files_focus(&view));
        }
        // A resize can retire the currently focused tab or the overflow trigger.
        let active = view.active()?;
        if let Some(key) = self.focused_key(window) {
            match key {
                Key::Tab(id) | Key::TabClose(id) if !strip.contains(view.rows(), id) => {
                    return Some(Key::Overflow);
                }
                Key::Overflow if !strip.overflow() => {
                    return Some(Key::Tab(active));
                }
                _ => {}
            }
        }
        None
    }
}

fn files_focus(view: &View<'_>) -> Key {
    view.active().map_or(Key::FilesReset, Key::Row)
}

fn resolve_document_row(
    view: &View<'_>,
    id: DocumentId,
    origin: Key,
    files: FilesMode,
    overflow: &mut bool,
    tab_visible: bool,
) -> Key {
    let single = view.rows().len() == 1;
    if single {
        *overflow = false;
    }
    if !*overflow
        && (files == FilesMode::Sheet
            || (files == FilesMode::Dock && (collection_row(origin) || origin == Key::FilesReset)))
    {
        return match origin {
            Key::Close(target) if target == id => origin,
            _ => Key::Row(id),
        };
    }
    if single {
        return Key::SingleClose(id);
    }
    if !tab_visible && files != FilesMode::Sheet {
        *overflow = true;
    }
    if *overflow {
        return Key::Row(id);
    }
    match origin {
        Key::TabClose(target) if target == id && view.active() == Some(id) => Key::TabClose(id),
        _ => Key::Tab(id),
    }
}

fn overflow_return(view: &View<'_>, fit: &pell_design::placement::tabs::Fit) -> Option<Key> {
    use pell_design::placement::tabs::Fit;
    Some(match fit {
        Fit::Hidden => view.active().map_or(Key::Reset, Key::SingleClose),
        Fit::OverflowOnly | Fit::Visible { overflow: true, .. } => Key::Overflow,
        Fit::Visible {
            overflow: false, ..
        } => Key::Tab(view.active()?),
    })
}

fn client_start(caption: Caption, chrome: Chrome) -> Pixels {
    if caption == Caption::System {
        px(0.)
    } else {
        chrome.depth.max(px(TOP + GROUP))
    }
}

impl Host {
    fn workspace_action(
        &mut self,
        epoch: usize,
        origin: Key,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scene) = self
            .workspace
            .as_mut()
            .filter(|scene| scene.accepts(epoch, origin))
        else {
            return;
        };
        if !scene.change(action, origin) {
            return;
        }
        scene.interrupt_drag(window, cx);
        // Pending document destinations are resolved against the next tab fit.
        if scene.pending.is_none() {
            window.focus(scene.default_focus(), cx);
        }
        cx.notify();
    }

    pub(crate) fn gallery_workspace(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let caption = if window.is_fullscreen() {
            Caption::System
        } else {
            self.caption
        };
        let client_width = window.viewport_size().width;
        let chrome = Chrome::layout(caption, client_width);
        let edge = chrome.edge;
        let client_start = client_start(caption, chrome);
        let top = px(TOP);
        let scene = self.workspace.as_mut().expect("workspace scene");
        let layout = scene.files.layout(client_width);
        let geometry = Some((window.viewport_size(), window.scale_factor(), caption));
        let changed_geometry = std::mem::replace(&mut scene.geometry, geometry) != geometry;
        if scene.files.update_mode(&layout) || changed_geometry {
            scene.epoch += 1;
            scene.interrupt_drag(window, cx);
        }
        let editor_left = px(layout.editor.start);
        let editor_right = client_width - px(layout.editor.end);
        let lane = chrome.workspace_lane(
            caption,
            client_width,
            layout.editor,
            files::trigger_inset(p),
        );
        let strip = Strip::measure(&scene.documents.view(), p, px(lane.tab_room), window);
        if let Some(trailing) = strip.overflow_trailing(px(lane.tab_left), px(lane.tab_room)) {
            scene.overflow_anchor = Some(trailing);
        }
        if let Some(key) = scene.resolve_focus(&strip, window) {
            scene.preferred = key;
            window.focus(scene.default_focus(), cx);
        }
        let bottom = px(60.);
        let menu_top = px(TOP + GROUP + 2.);
        let height = (window.viewport_size().height - menu_top - bottom).max(px(0.));
        let popup_left = editor_left + edge;
        let popup_room = (px(layout.editor.width()) - 2. * edge).max(px(0.));
        let width = popup_room.min(px(220.));
        let files_bounds = layout.leading.or(layout.sheet.map(|sheet| sheet.bounds));
        let header_dismiss = header_dismissal(scene.overflow, scene.files.mode);
        let contained = header_dismiss.is_some();
        let revealed = scene
            .focused_key(window)
            .filter(|key| collection_row(*key))
            .map(|key| Reveal {
                key,
                width: if scene.overflow {
                    width
                } else {
                    files_bounds.map_or(px(0.), |bounds| px(bounds.width()))
                },
                height,
                scale: window.scale_factor(),
                epoch: scene.epoch,
            });
        let reveal = update_reveal(&mut scene.last_reveal, revealed);
        let scene = self.workspace.as_ref().expect("workspace scene");
        let root = application("workspace", p).track_focus(&self.focus);
        let ui = Scene {
            scene,
            p,
            keyboard: self.tab_navigation,
            focused: scene.focused_key(window),
            cx,
            reveal,
        };
        if let Some(confirmation) = scene.documents.view().close_confirmation() {
            return ui.confirmation(root, confirmation, client_start);
        }
        let header = WorkspaceIslands::from(lane.islands(strip.width().into()));
        self.islands.workspace = Some(header);
        let view = scene.documents.view();
        let active = view
            .rows()
            .iter()
            .copied()
            .find(|row| Some(row.id) == view.active());
        let reading = workspace::reading(client_width.into(), layout.editor.width());
        let page = div()
            .id("workspace-reading")
            .absolute()
            .left(editor_left)
            .right(editor_right)
            .top_0()
            .bottom_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .when(contained, |page| {
                page.role(Role::Group)
                    .a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
            })
            .child(
                div()
                    .w(px(reading.width))
                    .ml(px(reading.left))
                    .flex_none()
                    .pt(px(reading.top))
                    .pb(px(reading.end))
                    .child(ui.document(active, &view, &reading)),
            );
        let root = viewport::mount(root, page).capture_key_down(cx.listener(
            |host, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                let dragging = cx.has_active_drag();
                if let Some(scene) = &mut host.workspace
                    && (dragging
                        || scene
                            .press
                            .is_some_and(|press| matches!(press.key, Key::Tab(_))))
                {
                    scene.interrupt_drag(window, cx);
                    cx.notify();
                }
                if dragging {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            },
        ));
        let root = root.when(!contained, |root| {
            root.child(
                div()
                    .id("workspace-samples")
                    .absolute()
                    .bottom(px(12.))
                    .right(edge)
                    .child(ui.samples()),
            )
        });
        let root = if scene.overflow {
            // While the trigger is hidden at a wider size, retain its last edge.
            let trailing = scene.overflow_anchor.unwrap_or(popup_left + popup_room);
            let left = (trailing - width).clamp(popup_left, popup_left + (popup_room - width));
            ui.with_escape(
                root.child(ui.popup_backdrop(client_start, Key::Dismiss, Action::DismissOverflow))
                    .child(ui.overflow(&view, left, menu_top, width, height)),
                Key::Dismiss,
                Action::DismissOverflow,
            )
        } else if let Some(bounds) = files_bounds {
            let sheet = scene.files.mode == FilesMode::Sheet;
            let root = root.when(sheet, |root| {
                root.child(ui.popup_backdrop(client_start, Key::DismissFiles, Action::DismissFiles))
            });
            let panel = ui.files_panel(&view, bounds, client_start, menu_top, window);
            if sheet {
                ui.with_escape(root.child(panel), Key::DismissFiles, Action::DismissFiles)
            } else {
                ui.track_resize(root.child(ui.with_escape(
                    panel,
                    Key::DismissFiles,
                    Action::DismissFiles,
                )))
            }
        } else {
            root
        };
        root.child(
            div()
                .id("workspace-header")
                .absolute()
                .top(top)
                .left_0()
                .right_0()
                .h(px(GROUP))
                .when(contained, |layer| {
                    layer
                        .role(Role::Group)
                        .a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
                })
                .child(ui.files_trigger(header.files.0, px(0.), chrome.button))
                .when_some(header.tabs, |layer, (left, right)| {
                    layer.child(
                        div()
                            .absolute()
                            .left(left)
                            .top_0()
                            .w(right - left)
                            .child(strip.render(&ui, &view, window)),
                    )
                })
                .when_some(header_dismiss, |layer, (key, action)| {
                    layer
                        .child(ui.header_shield(header.files, key, action.clone()))
                        .when_some(header.tabs, |layer, tabs| {
                            layer.child(ui.header_shield(tabs, key, action))
                        })
                }),
        )
    }
}

struct Scene<'a, 'b> {
    scene: &'a Workspace,
    p: Palette,
    keyboard: bool,
    focused: Option<Key>,
    cx: &'a Context<'b, Host>,
    reveal: Option<Key>,
}

impl Scene<'_, '_> {
    fn header_shield(&self, (left, right): (Pixels, Pixels), key: Key, action: Action) -> Div {
        self.dismiss_on_press(
            div()
                .absolute()
                .left(left)
                .top_0()
                .w(right - left)
                .h(px(GROUP)),
            key,
            action,
        )
    }

    fn popup_backdrop(&self, top: Pixels, key: Key, action: Action) -> Div {
        self.dismiss_on_press(
            div().absolute().left_0().right_0().top(top).bottom_0(),
            key,
            action,
        )
    }

    fn dismiss_on_press(&self, barrier: Div, key: Key, action: Action) -> Div {
        let epoch = self.scene.epoch;
        barrier.occlude().capture_any_mouse_down(self.cx.listener(
            move |host, event: &gpui::MouseDownEvent, window, cx| {
                // Consume the press before a tab or its Close button can arm.
                controls::clear_focus_cues(host, event, window, cx);
                window.prevent_default();
                cx.stop_propagation();
                host.workspace_action(epoch, key, action.clone(), window, cx);
            },
        ))
    }

    fn action(&self, element: Stateful<Div>, key: Key, action: Action) -> Stateful<Div> {
        self.action_with_touch(element, key, action, None)
    }

    fn action_with_touch(
        &self,
        element: Stateful<Div>,
        key: Key,
        action: Action,
        hidden_touch: Option<Action>,
    ) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        if !self.scene.accepts(epoch, key) {
            return element
                .tab_stop(false)
                .on_a11y_action(gpui::accesskit::Action::Focus, |_, _, _| {})
                .on_a11y_action(gpui::accesskit::Action::Click, |_, _, _| {});
        }
        let focus = &self.scene.focus[&key];
        let destination = focus.clone();
        let keyboard_focus = focus.clone();
        let click_focus = focus.clone();
        let host = self.cx.weak_entity();
        let accessible_host = host.clone();
        let accessible_action = action.clone();
        element
            .track_focus(focus)
            .capture_any_mouse_down(self.cx.listener(
                move |host, event: &gpui::MouseDownEvent, window, _| {
                    if let Some(scene) = &mut host.workspace {
                        scene.press = (scene.accepts(epoch, key)
                            && event.button == MouseButton::Left)
                            .then_some(Press {
                                epoch,
                                key,
                                button: None,
                            });
                        if !scene.accepts(epoch, key) {
                            window.prevent_default();
                        }
                    }
                },
            ))
            .capture_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, _| {
                        if !keyboard_focus.is_focused(window) || event.is_held {
                            return;
                        }
                        if let Some(scene) = &mut host.workspace {
                            let button = match event.keystroke.key.as_str() {
                                "enter" => Some(KeyboardButton::Enter),
                                "space" => Some(KeyboardButton::Space),
                                _ => None,
                            };
                            scene.press = button
                                .filter(|_| {
                                    scene.accepts(epoch, key)
                                        && window.is_window_active()
                                        && !event.keystroke.modifiers.modified()
                                })
                                .map(|button| Press {
                                    epoch,
                                    key,
                                    button: Some(button),
                                });
                        }
                    }),
            )
            .on_a11y_action(gpui::accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host
                        .workspace
                        .as_ref()
                        .is_some_and(|scene| scene.accepts(epoch, key))
                    {
                        host.workspace.as_mut().expect("workspace scene").press = None;
                        host.tab_navigation = true;
                        window.focus(&destination, cx);
                        cx.notify();
                    }
                });
            })
            // The Windows adapter maps Click to Invoke. An expanded property
            // would advertise Expand/Collapse, which uses separate actions.
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                let _ = accessible_host.update(cx, |host, cx| {
                    if host
                        .workspace
                        .as_ref()
                        .is_some_and(|scene| scene.accepts(epoch, key))
                    {
                        host.tab_navigation = true;
                        host.workspace_action(epoch, key, accessible_action.clone(), window, cx);
                    }
                });
            })
            .on_click(
                self.cx
                    .listener(move |host, event: &ClickEvent, window, cx| {
                        let Some(scene) = &mut host.workspace else {
                            return;
                        };
                        let press = scene.press.take();
                        let accepted = match event {
                            ClickEvent::Mouse(click) => {
                                click.up.button == MouseButton::Left
                                    && press
                                        == Some(Press {
                                            epoch,
                                            key,
                                            button: None,
                                        })
                            }
                            ClickEvent::Keyboard(click) => {
                                window.is_window_active()
                                    && click_focus.is_focused(window)
                                    && press
                                        == Some(Press {
                                            epoch,
                                            key,
                                            button: Some(click.button),
                                        })
                            }
                            ClickEvent::Touch(_) => true,
                        };
                        if accepted {
                            let action = if matches!(event, ClickEvent::Touch(_)) {
                                hidden_touch.as_ref().unwrap_or(&action)
                            } else {
                                &action
                            };
                            host.workspace_action(epoch, key, action.clone(), window, cx);
                        }
                    }),
            )
    }

    fn button(
        &self,
        key: Key,
        label: &'static str,
        kind: ButtonKind,
        action: Action,
    ) -> Stateful<Div> {
        // Retire both native press state and AccessKit destinations when a
        // decision changes the collection or the set of presented controls.
        let id = (
            gpui::SharedString::from(format!("{key:?}")),
            self.scene.epoch,
        );
        let el = button(false, self.cx, self.p, id, label, kind);
        self.action(
            controls::keyboard_cue(el, self.keyboard, self.p, kind, &self.scene.focus[&key]),
            key,
            action,
        )
    }

    fn samples(&self) -> Div {
        island(self.p).children([Sample::Single, Sample::Many].map(|sample| {
            let selected = sample == self.scene.sample;
            let kind = if selected {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            };
            self.button(
                Key::Sample(sample),
                sample.label(),
                kind,
                Action::Sample(sample),
            )
            .aria_selected(selected)
            .child(sample.label())
        }))
    }

    fn document(&self, row: Option<Row>, view: &View<'_>, reading: &workspace::Reading) -> Div {
        let Some(row) = row else {
            return div()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(heading(docs::EMPTY))
                .child(
                    self.button(Key::Reset, docs::RESET, ButtonKind::Normal, Action::Reset)
                        .child(docs::RESET),
                );
        };
        let (title, body) = reading_content(row);
        let mut identity = div().flex().items_start().justify_between().gap_2().child(
            heading(title)
                .min_w_0()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(reading.title))
                .line_height(px(1.14 * reading.title)),
        );
        let single = view.rows().len() == 1;
        if single && let Some(decision) = view.close(row.id) {
            identity = identity.child(self.close(Key::SingleClose(row.id), row, decision));
        }
        div()
            .w_full()
            .font_family("Georgia")
            .flex()
            .flex_col()
            .gap(px(0.45 * reading.title))
            .child(identity)
            .when(single, |document| {
                let p = self.p;
                document.child(
                    div()
                        .id("single-document-identity")
                        .role(Role::Group)
                        .aria_label(row.accessible_name())
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .flex()
                        .flex_col()
                        .tooltip(move |_, cx| cx.new(|_| strip::TabHint(row, p)).into())
                        .child(strip::filename(row.title))
                        .child(
                            div()
                                .text_color(gpui::rgb(p.quiet))
                                .child(singleton_origin(row)),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_size(px(reading.text))
                    .line_height(px(1.57 * reading.text))
                    .gap(px(1.02 * reading.text))
                    .children(body.map(|paragraph| div().child(paragraph))),
            )
    }

    fn close(&self, key: Key, row: Row, decision: Decision) -> Stateful<Div> {
        self.button(
            key,
            docs::OPEN_DOCUMENTS,
            ButtonKind::Quiet,
            Action::Decide(decision),
        )
        .aria_label(row.close_label())
        .flex_none()
        .w(px(pell_design::CONTROL_HEIGHT))
        .child(glyph::Glyph::Close.element())
    }

    fn confirmation(
        &self,
        root: Stateful<Div>,
        confirmation: docs::CloseConfirmation,
        top: gpui::Pixels,
    ) -> Stateful<Div> {
        let cancel = Action::Decide(confirmation.cancel.clone());
        let root = root
            .flex()
            .justify_center()
            .items_center()
            .px_4()
            .pt(top)
            .pb_4()
            .role(Role::AlertDialog)
            .aria_label(docs::DISCARD_TITLE)
            .aria_description(confirmation.message)
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .child(
                modal::decision_card("discard-document", self.p)
                    .max_w(px(400.))
                    .max_h_full()
                    .gap_3()
                    .p_4()
                    .child(heading(docs::DISCARD_TITLE).text_size(px(19.)))
                    .child(div().child(confirmation.row.accessible_name()))
                    .child(div().child(confirmation.message))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                self.button(
                                    Key::Cancel,
                                    confirmation.cancel_label,
                                    ButtonKind::Normal,
                                    Action::Decide(confirmation.cancel),
                                )
                                .child(confirmation.cancel_label),
                            )
                            .child(
                                self.button(
                                    Key::Discard,
                                    confirmation.discard_label,
                                    ButtonKind::Destructive,
                                    Action::Decide(confirmation.discard),
                                )
                                .child(confirmation.discard_label),
                            ),
                    ),
            );
        self.with_escape(root, Key::Cancel, cancel)
    }

    fn with_escape(&self, root: Stateful<Div>, key: Key, action: Action) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        root.on_key_down(self.cx.listener(move |host, event, window, cx| {
            if let Some(escape) = modal::Escape::from_event(event) {
                window.prevent_default();
                cx.stop_propagation();
                if escape == modal::Escape::Fresh {
                    host.workspace_action(epoch, key, action.clone(), window, cx);
                }
            }
        }))
    }
}

fn reading_content(row: Row) -> (&'static str, impl Iterator<Item = &'static str>) {
    let (title, body) = row.body().split_once('\n').unwrap_or((row.body(), ""));
    let title = if title.is_empty() { row.title } else { title };
    (
        title,
        body.trim_start_matches('\n')
            .split("\n\n")
            .filter(|paragraph| !paragraph.is_empty()),
    )
}

fn singleton_origin(row: Row) -> String {
    if row.modified {
        docs::modified_parent(row)
    } else {
        row.parent.to_owned()
    }
}

#[test]
fn closing_to_the_dirty_duplicate_keeps_its_singleton_identity() {
    use DocumentId::{Checklist, HarborNotes, Inventory, IslandNotes, Survey, TideLog};

    let mut documents = Collection::new(Sample::Many);
    for id in [HarborNotes, Survey, TideLog, Checklist, Inventory] {
        let close = documents.view().close(id).expect("fixture row");
        assert!(documents.activate(close));
        if let Some(confirmation) = documents.view().close_confirmation() {
            assert!(documents.activate(confirmation.discard));
        }
    }
    let row = documents.view().rows()[0];
    assert_eq!(documents.view().active(), Some(IslandNotes));
    assert_eq!(strip::filename_parts(row.title).1, ".md");
    assert_eq!(singleton_origin(row), "Island station · Modified");
}

#[test]
fn reading_uses_the_first_line_once_and_keeps_body_paragraph_breaks() {
    let documents = Collection::new(Sample::Many);
    let view = documents.view();
    let (title, body) = reading_content(view.rows()[0]);
    assert_eq!(title, "Harbor walk · December 12");
    let paragraphs: Vec<_> = body.collect();
    assert_eq!(paragraphs.len(), 2);
    assert!(
        paragraphs
            .iter()
            .all(|paragraph| !paragraph.contains(title))
    );
    let (title, body) = reading_content(view.rows()[3]);
    assert_eq!(title, "Date,Time,Level (m),Direction");
    assert_eq!(body.count(), 1);
}

#[test]
fn overflow_dismissal_uses_the_fit_after_widening() {
    use pell_design::placement::tabs::fit;

    let mut collection = Collection::new(Sample::Many);
    let active = DocumentId::Survey;
    let switch = collection.view().switch(active).expect("switch to survey");
    assert!(collection.activate(switch));
    let view = collection.view();
    let widths = [120.; 6];
    let narrow = fit(&widths, 2, 84., 280., 4., 36.);
    assert_eq!(overflow_return(&view, &narrow), Some(Key::Overflow));
    let wide = fit(&widths, 2, 84., 900., 4., 36.);
    assert_eq!(overflow_return(&view, &wide), Some(Key::Tab(active)));
}

#[test]
fn overflow_backdrop_starts_after_the_native_caption_and_drag_band() {
    let width = px(430.);
    for (caption, expected) in [
        (Caption::System, px(0.)),
        (Caption::TrafficLights, px(TOP + GROUP).max(px(48.))),
        (
            Caption::Overlay {
                right: px(140.),
                height: px(30.),
            },
            px(TOP + GROUP),
        ),
        (
            Caption::Overlay {
                right: px(140.),
                height: px(72.),
            },
            px(72.),
        ),
    ] {
        assert_eq!(
            client_start(caption, Chrome::layout(caption, width)),
            expected
        );
    }
}

#[test]
fn covered_header_close_dismisses_the_foreground_without_arming() {
    let active = DocumentId::HarborNotes;
    for (overflow, mode) in [(true, FilesMode::Sheet), (false, FilesMode::Sheet)] {
        let (key, action) = header_dismissal(overflow, mode).expect("foreground dismiss");
        assert!(surface_accepts(false, overflow, mode, false, key));
        assert!(!surface_accepts(
            false,
            overflow,
            mode,
            false,
            Key::TabClose(active)
        ));
        assert!(!surface_accepts(false, overflow, mode, false, Key::Files));
        if overflow {
            assert!(matches!(action, Action::DismissOverflow));
        } else {
            assert!(matches!(action, Action::DismissFiles));
        }
    }
    assert!(header_dismissal(false, FilesMode::Dock).is_none());
}

#[test]
fn overflow_reveals_the_same_row_after_geometry_or_order_changes() {
    let key = Key::Row(DocumentId::Survey);
    let initial = Reveal {
        key,
        width: px(420.),
        height: px(260.),
        scale: 1.,
        epoch: 4,
    };
    let mut previous = None;
    assert_eq!(update_reveal(&mut previous, Some(initial)), Some(key));
    assert_eq!(update_reveal(&mut previous, Some(initial)), None);
    for changed in [
        Reveal {
            height: px(130.),
            ..initial
        },
        Reveal {
            width: px(310.),
            ..initial
        },
        Reveal {
            scale: 1.25,
            ..initial
        },
        Reveal {
            epoch: 5,
            ..initial
        },
    ] {
        assert_eq!(update_reveal(&mut previous, Some(changed)), Some(key));
        assert_eq!(update_reveal(&mut previous, Some(changed)), None);
    }
}

#[test]
fn overflow_tab_order_wraps_through_entity_buttons() {
    let collection = Collection::new(Sample::Many);
    let view = collection.view();
    let first = DocumentId::HarborNotes;
    let last = DocumentId::Inventory;
    assert_eq!(
        next_collection_focus(&view, Key::Dismiss, Some(Key::Dismiss), false),
        Key::Row(first)
    );
    assert_eq!(
        next_collection_focus(&view, Key::Dismiss, Some(Key::Dismiss), true),
        Key::Row(last)
    );
    assert_eq!(
        next_collection_focus(&view, Key::Dismiss, Some(Key::Row(first)), false),
        Key::Row(DocumentId::IslandNotes)
    );
    assert_eq!(
        next_collection_focus(&view, Key::Dismiss, Some(Key::Row(last)), false),
        Key::Dismiss
    );
    assert_eq!(
        next_collection_focus(&view, Key::Dismiss, Some(Key::Tab(first)), false),
        Key::Dismiss
    );
}

#[test]
fn workspace_popup_button_activation_stays_available_on_the_foreground_surface() {
    let assert_buttons = |overflow, files, expected| {
        let keys = [Key::Overflow, Key::Dismiss, Key::Files, Key::DismissFiles];
        assert_eq!(
            keys.map(|key| surface_accepts(false, overflow, files, false, key)),
            expected
        );
    };
    assert_buttons(false, FilesMode::Closed, [true, false, true, false]);
    assert_buttons(false, FilesMode::Dock, [true, false, true, true]);
    assert_buttons(false, FilesMode::Sheet, [false, false, false, true]);
    assert_buttons(true, FilesMode::Dock, [false, true, false, false]);
}

#[test]
fn overflow_and_dirty_confirmation_accept_only_their_own_actions() {
    let id = DocumentId::IslandNotes;
    let accepts = |confirming, overflow, key| {
        surface_accepts(confirming, overflow, FilesMode::Closed, false, key)
    };
    for key in [
        Key::Tab(id),
        Key::TabClose(id),
        Key::SingleClose(id),
        Key::Sample(Sample::Single),
        Key::Overflow,
    ] {
        assert!(accepts(false, false, key));
        assert!(!accepts(false, true, key));
        assert!(!accepts(true, true, key));
    }
    for key in [Key::Row(id), Key::Dismiss] {
        assert!(accepts(false, true, key));
        assert!(!accepts(true, true, key));
    }
    assert!(!accepts(false, true, Key::Close(id)));
    assert!(accepts(true, true, Key::Cancel));
    assert!(accepts(true, true, Key::Discard));
    assert!(!accepts(false, true, Key::Discard));
}

#[test]
fn files_sheet_contains_actions_but_the_dock_coexists_with_the_strip() {
    let row = Key::Row(DocumentId::IslandNotes);
    let tab = Key::Tab(DocumentId::IslandNotes);
    for (mode, tab_available, splitter_available) in [
        (FilesMode::Dock, true, true),
        (FilesMode::Sheet, false, false),
    ] {
        assert!(surface_accepts(false, false, mode, false, row));
        assert_eq!(
            surface_accepts(false, false, mode, false, tab),
            tab_available
        );
        assert_eq!(
            surface_accepts(false, false, mode, false, Key::Splitter),
            splitter_available
        );
        assert!(!surface_accepts(false, false, mode, false, Key::FilesReset));
        assert!(!surface_accepts(
            false,
            true,
            mode,
            false,
            Key::DismissFiles
        ));
        assert!(!surface_accepts(true, false, mode, false, row));
    }
}

#[test]
fn the_empty_files_sheet_keeps_reset_in_both_tab_directions() {
    let mut documents = Collection::new(Sample::Single);
    let close = documents
        .view()
        .close(DocumentId::HarborNotes)
        .expect("single document");
    assert!(documents.activate(close));
    let view = documents.view();
    assert_eq!(files_focus(&view), Key::FilesReset);
    assert!(surface_accepts(
        false,
        false,
        FilesMode::Sheet,
        true,
        Key::FilesReset
    ));
    assert!(!surface_accepts(
        false,
        false,
        FilesMode::Sheet,
        true,
        Key::Reset
    ));
    for reverse in [false, true] {
        assert_eq!(
            next_collection_focus(&view, Key::DismissFiles, Some(Key::FilesReset), reverse),
            Key::DismissFiles
        );
        assert_eq!(
            next_collection_focus(&view, Key::DismissFiles, Some(Key::DismissFiles), reverse),
            Key::FilesReset
        );
    }
}

#[test]
fn files_focus_tracks_the_document_through_reorder_and_dirty_close() {
    use DocumentId::{HarborNotes, IslandNotes};

    let mut documents = Collection::new(Sample::Many);
    let move_up = documents
        .view()
        .move_earlier(IslandNotes)
        .expect("adjacent duplicate");
    assert_eq!(
        documents.activate_with_focus(move_up),
        Some(Focus::Row(IslandNotes))
    );
    assert_eq!(documents.view().active(), Some(HarborNotes));

    let close_key = Key::Close(IslandNotes);
    let close = documents
        .view()
        .close(IslandNotes)
        .expect("dirty duplicate");
    assert_eq!(
        documents.activate_with_focus(close.clone()),
        Some(Focus::CancelClose)
    );
    let confirmation = documents
        .view()
        .close_confirmation()
        .expect("pending close");
    assert_eq!(
        documents.activate_with_focus(confirmation.cancel),
        Some(Focus::Row(IslandNotes))
    );
    assert_eq!(
        resolve_document_row(
            &documents.view(),
            IslandNotes,
            close_key,
            FilesMode::Dock,
            &mut false,
            false
        ),
        close_key
    );
    assert!(!documents.activate(close));

    let close = documents.view().close(IslandNotes).expect("fresh close");
    assert!(documents.activate(close));
    let confirmation = documents
        .view()
        .close_confirmation()
        .expect("pending close");
    assert_eq!(
        documents.activate_with_focus(confirmation.discard),
        Some(Focus::Row(HarborNotes))
    );
    assert_eq!(
        resolve_document_row(
            &documents.view(),
            HarborNotes,
            close_key,
            FilesMode::Dock,
            &mut false,
            false
        ),
        Key::Row(HarborNotes)
    );
}

#[test]
fn closing_to_one_document_from_overflow_focuses_the_surviving_sheet_row() {
    use DocumentId::{Checklist, Inventory, IslandNotes, Survey, TideLog};

    let mut documents = Collection::new(Sample::Many);
    for id in [IslandNotes, TideLog, Checklist, Inventory] {
        let close = documents.view().close(id).expect("fixture row");
        assert!(documents.activate(close));
        if let Some(confirmation) = documents.view().close_confirmation() {
            assert!(documents.activate(confirmation.discard));
        }
    }
    let survivor = DocumentId::HarborNotes;
    let close = documents
        .view()
        .close(Survey)
        .expect("clean row in overflow");
    assert_eq!(
        documents.activate_with_focus(close),
        Some(Focus::Row(survivor))
    );
    let view = documents.view();
    for (mode, expected) in [
        (FilesMode::Sheet, Key::Row(survivor)),
        (FilesMode::Closed, Key::SingleClose(survivor)),
    ] {
        let mut overflow = true;
        let key = resolve_document_row(
            &view,
            survivor,
            Key::Row(Survey),
            mode,
            &mut overflow,
            false,
        );
        assert!(!overflow);
        assert_eq!(key, expected);
        assert!(surface_accepts(false, overflow, mode, false, key));
    }
}
