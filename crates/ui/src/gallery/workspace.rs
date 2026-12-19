//! Native gallery binding for one synthetic document collection.
mod strip;

use super::super::{
    ButtonKind, Host, Palette, application, button, chrome::Chrome, controls, heading, island,
    modal, viewport,
};
use gpui::{
    ClickEvent, Context, Div, FocusHandle, KeyDownEvent, KeyboardButton, MouseButton, Pixels, Role,
    ScrollHandle, Stateful, Window, div, prelude::*, px, rgb,
};
use pell_design::placement::{GROUP, TOP};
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
    Earlier(DocumentId),
    Later(DocumentId),
    Sample(Sample),
    Overflow,
    Dismiss,
    Reset,
    Cancel,
    Discard,
}

#[derive(Clone)]
enum Action {
    Decide(Decision),
    Switch(DocumentId, Option<Decision>),
    Sample(Sample),
    OpenOverflow,
    DismissOverflow,
    Reset,
}

enum Destination {
    Document(Focus),
    AfterOverflow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Press {
    epoch: usize,
    key: Key,
    button: Option<KeyboardButton>,
}

pub(crate) struct Workspace {
    // Files, Find and commands can project this same collection when added.
    documents: Collection,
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
    last_reveal: Option<Key>,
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
                    Key::Earlier(row.id),
                    Key::Later(row.id),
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
            ]);
        let focus = keys
            .map(|key| (key, cx.focus_handle().tab_stop(true)))
            .collect();
        Self {
            documents: Collection::new(Sample::Single),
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
        self.drag_epoch += 1;
        cx.stop_active_drag(window);
    }

    pub(crate) fn clear_press(&mut self) {
        self.press = None;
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
                self.pending = Some(Destination::Document(focus));
            }
            Action::Switch(id, decision) => {
                if let Some(decision) = decision {
                    let Some(focus) = self.documents.activate_with_focus(decision) else {
                        return false;
                    };
                    self.pending = Some(Destination::Document(focus));
                } else {
                    self.pending = Some(Destination::Document(Focus::Row(id)));
                }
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
                    .map(|id| Destination::Document(Focus::Row(id)));
            }
            Action::OpenOverflow => {
                self.overflow = true;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
                self.pending = self
                    .documents
                    .view()
                    .active()
                    .map(|id| Destination::Document(Focus::Row(id)));
            }
            Action::DismissOverflow => {
                self.overflow = false;
                self.pending = Some(Destination::AfterOverflow);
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
        let single = view.rows().len() == 1;
        if let Some(target) = self.pending.take() {
            let Destination::Document(target) = target else {
                return overflow_return(&view, &strip.fit);
            };
            return Some(match target {
                Focus::CancelClose => Key::Cancel,
                Focus::Empty => {
                    self.invoking = None;
                    self.overflow = false;
                    Key::Reset
                }
                Focus::Row(id) if single => {
                    self.invoking = None;
                    self.overflow = false;
                    Key::Close(id)
                }
                Focus::Row(id) => {
                    if !strip.contains(view.rows(), id) {
                        self.overflow = true;
                    }
                    let (row, close) = if self.overflow {
                        (Key::Row(id), Key::Close(id))
                    } else {
                        (Key::Tab(id), Key::TabClose(id))
                    };
                    self.invoking
                        .take()
                        .filter(|key| match *key {
                            Key::Close(target) => self.overflow && target == id,
                            Key::TabClose(target) => {
                                target == id && (self.overflow || view.active() == Some(id))
                            }
                            _ => false,
                        })
                        .map_or(row, |_| close)
                }
            });
        }
        if view.close_confirmation().is_some() {
            return None;
        }
        // A resize can retire the currently focused tab or the overflow trigger.
        let active = view.active()?;
        if let Some(key) = self
            .focus
            .iter()
            .find_map(|(&key, focus)| focus.is_focused(window).then_some(key))
        {
            match key {
                Key::Tab(id) | Key::TabClose(id) if !strip.contains(view.rows(), id) => {
                    return Some(Key::Overflow);
                }
                Key::Overflow if !strip.overflow() => {
                    return Some(if self.overflow {
                        Key::Dismiss
                    } else {
                        Key::Tab(active)
                    });
                }
                _ => {}
            }
        }
        None
    }
}

fn overflow_return(view: &View<'_>, fit: &pell_design::placement::tabs::Fit) -> Option<Key> {
    use pell_design::placement::tabs::Fit;
    Some(match fit {
        Fit::Hidden => view.active().map_or(Key::Reset, Key::Close),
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
        let Some(scene) = self.workspace.as_mut().filter(|scene| scene.epoch == epoch) else {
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
        let chrome = self.chrome(window);
        let edge = chrome.edge;
        // The shared chrome owns the native drag band. Keep the synthetic
        // controls below it until that band has space reserved for tabs.
        let client_start = client_start(self.caption, chrome);
        let top = if self.caption == Caption::System {
            edge
        } else {
            client_start + px(6.)
        };
        let room = (window.viewport_size().width - 2. * edge).max(px(0.));
        let scene = self.workspace.as_mut().expect("workspace scene");
        let strip = Strip::measure(&scene.documents.view(), p, room, window);
        if let Some(trailing) = strip.overflow_trailing(edge, room) {
            scene.overflow_anchor = Some(trailing);
        }
        if let Some(key) = scene.resolve_focus(&strip, window) {
            scene.preferred = key;
            window.focus(scene.default_focus(), cx);
        }
        let revealed = scene
            .overflow
            .then(|| {
                scene
                    .focus
                    .iter()
                    .find_map(|(&key, focus)| focus.is_focused(window).then_some(key))
            })
            .flatten();
        let reveal = if revealed == scene.last_reveal {
            None
        } else {
            revealed
        };
        scene.last_reveal = revealed;
        let scene = self.workspace.as_ref().expect("workspace scene");
        let root = application("workspace", p).track_focus(&self.focus);
        let ui = Scene {
            scene,
            p,
            keyboard: self.tab_navigation,
            cx,
            reveal,
        };
        if let Some(confirmation) = scene.documents.view().close_confirmation() {
            return ui.confirmation(root, confirmation, top);
        }
        let view = scene.documents.view();
        let active = view
            .rows()
            .iter()
            .copied()
            .find(|row| Some(row.id) == view.active());
        let bottom = px(60.);
        let strip_bottom = top + strip.height();
        let page = div()
            .id("workspace-reading")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .px(edge.max(px(24.)))
                    .pt(strip_bottom + px(24.))
                    .pb(bottom + px(12.))
                    .child(ui.document(active, &view)),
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
        let root = root
            .child(
                div()
                    .absolute()
                    .left(edge)
                    .top(top)
                    .right(edge)
                    .child(strip.render(&ui, &view, window)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .right(edge)
                    .child(ui.samples()),
            );
        if scene.overflow {
            let menu_top = strip_bottom + px(6.);
            let available = (window.viewport_size().height - menu_top - bottom).max(px(0.));
            let width = room.min(px(530.));
            // While the trigger is hidden at a wider size, retain its last edge.
            let trailing = scene.overflow_anchor.unwrap_or(edge + room);
            let left = (trailing - width).clamp(edge, edge + (room - width));
            ui.with_escape(
                root.child(ui.overflow_backdrop(client_start))
                    .child(ui.overflow(&view, left, menu_top, width, available)),
                Key::Dismiss,
                Action::DismissOverflow,
            )
        } else {
            root
        }
    }
}

struct Scene<'a, 'b> {
    scene: &'a Workspace,
    p: Palette,
    keyboard: bool,
    cx: &'a Context<'b, Host>,
    reveal: Option<Key>,
}

impl Scene<'_, '_> {
    fn overflow_backdrop(&self, top: Pixels) -> Div {
        let epoch = self.scene.epoch;
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(top)
            .bottom_0()
            .block_mouse_except_scroll()
            .capture_any_mouse_down(self.cx.listener(move |host, _, window, cx| {
                // Consume the press before a tab or its Close button can arm.
                window.prevent_default();
                cx.stop_propagation();
                host.workspace_action(epoch, Key::Dismiss, Action::DismissOverflow, window, cx);
            }))
    }

    fn action(&self, element: Stateful<Div>, key: Key, action: Action) -> Stateful<Div> {
        let epoch = self.scene.epoch;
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
                        scene.press = (scene.epoch == epoch && event.button == MouseButton::Left)
                            .then_some(Press {
                                epoch,
                                key,
                                button: None,
                            });
                        if scene.epoch != epoch {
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
                                    scene.epoch == epoch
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
                        .is_some_and(|scene| scene.epoch == epoch)
                    {
                        host.workspace.as_mut().expect("workspace scene").press = None;
                        host.tab_navigation = true;
                        window.focus(&destination, cx);
                        cx.notify();
                    }
                });
            })
            .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                let _ = accessible_host.update(cx, |host, cx| {
                    host.tab_navigation = true;
                    host.workspace_action(epoch, key, accessible_action.clone(), window, cx);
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

    fn document(&self, row: Option<Row>, view: &View<'_>) -> Div {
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
        let mut identity = div().flex().items_start().justify_between().gap_2().child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(heading(row.title).text_size(px(19.)))
                .child(div().text_color(rgb(self.p.quiet)).child(if row.modified {
                    docs::modified_parent(row)
                } else {
                    row.parent.to_owned()
                })),
        );
        if view.rows().len() == 1
            && let Some(decision) = view.close(row.id)
        {
            identity = identity.child(self.close(Key::Close(row.id), row, decision));
        }
        div()
            .mx_auto()
            .w_full()
            .max_w(px(596.))
            .flex()
            .flex_col()
            .gap_5()
            .child(identity)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .line_height(px(22.))
                    .children(
                        row.body()
                            .lines()
                            .map(|line| div().min_h(px(14.)).child(line)),
                    ),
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
        .child("×")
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
