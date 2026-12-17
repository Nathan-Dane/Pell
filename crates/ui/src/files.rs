//! One modal operation per window. Keep the old screen until a replacement is ready.
use super::{ButtonKind, Host, Palette, Screen, button};
use gpui::{Context, Div, FocusHandle, Role, Window, div, prelude::*, px, rgb};
use pell_views::operations::{Continuation, Transition};
use pell_views::presentation::{
    Intent,
    files::{Draft, Opened, labels as text},
};
use std::{io::ErrorKind, path::PathBuf};

pub(super) struct Panel {
    id: u64,
    pub focus: FocusHandle,
    previous: FocusHandle,
    actions: [FocusHandle; 3],
    trailing: bool,
    message: &'static str,
    pub busy: bool,
    path: Option<PathBuf>,
}

enum Outcome {
    Read(Opened),
    Written(Draft, PathBuf),
    Failed(&'static str),
}

#[derive(Clone, Copy)]
enum Choice {
    Cancel,
    New,
    Open,
    Save,
}

impl Host {
    fn new_intent(&self) -> Option<Intent> {
        match &self.screen {
            Screen::Example(p) => p.present().new_note?.activation,
            Screen::Inspection(i) => i.new_note().activation,
        }
    }

    pub(super) fn open_menu(
        &mut self,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let valid = match &self.screen {
            Screen::Example(p) => p.accepts_document_intent(intent),
            Screen::Inspection(i) => i.accepts_new(intent),
        };
        if valid {
            self.begin_panel(window, cx);
        }
    }

    fn begin_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.press = None;
        self.end_input(window, cx);
        self.tab_navigation = false;
        self.file_serial += 1;
        let focus = cx.focus_handle().tab_stop(true);
        self.panel = Some(Panel {
            id: self.file_serial,
            focus: focus.clone(),
            actions: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            trailing: self
                .buttons
                .get(&("file-state", 0))
                .is_some_and(|handle| handle.is_focused(window)),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            message: text::HINT,
            busy: false,
            path: None,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn cancel_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        if let Some(panel) = self.panel.take() {
            let focus = self.dialog.as_ref().map_or(&panel.previous, |d| &d.cancel);
            self.focus_control(focus, window, cx);
            cx.notify();
        }
    }

    pub(super) fn pick_file(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.files else { return };
        if self.panel.as_ref().is_some_and(|p| p.busy) || (!save && self.dialog.is_some()) {
            return;
        }
        if save && !matches!(&self.screen, Screen::Example(_)) {
            return;
        }
        if self.panel.is_none() {
            self.begin_panel(window, cx);
        }
        let draft = match &self.screen {
            Screen::Example(p) => {
                let Some(draft) = p.draft() else {
                    self.cancel_panel(window, cx);
                    return;
                };
                Some(draft)
            }
            Screen::Inspection(_) => None,
        };
        let page = match &self.screen {
            Screen::Inspection(i) => Some(i.page_id()),
            Screen::Example(_) => None,
        };
        self.file_serial += 1;
        let id = self.file_serial;
        let mut panel = self.panel.take().expect("active picker");
        // The native dialog owns modality. Restore the underlying tree before
        // presenting it. Its completion may arrive after the next key event.
        let focus = self.dialog.as_ref().map_or(&panel.previous, |d| &d.cancel);
        self.focus_control(focus, window, cx);
        cx.notify();
        let picker = pell_platform::pick_file(cx, save);
        cx.spawn_in(window, async move |host, cx| {
            let selected = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                if matches!(selected, Ok(None)) || host.file_serial != id {
                    return;
                }
                let current = match (&host.screen, &draft) {
                    (Screen::Example(p), Some(d)) => p.accepts_draft(d),
                    (Screen::Inspection(i), None) => Some(i.page_id()) == page,
                    _ => false,
                };
                if !current {
                    return;
                }
                host.press = None;
                host.end_input(window, cx);
                panel.id = id;
                panel.busy = true;
                panel.path = None;
                host.panel = Some(panel);
                window.focus(&host.focus, cx);
                cx.notify();
                let path = match selected {
                    Ok(Some(path)) => path,
                    Ok(None) => return,
                    Err(_) => {
                        host.file_result(
                            id,
                            Outcome::Failed(if save { text::WRITE } else { text::ERROR }),
                            window,
                            cx,
                        );
                        return;
                    }
                };
                let draft = draft.filter(|_| save);
                let panel = host.panel.as_mut().expect("file operation");
                panel.message = if save { text::SAVING } else { text::OPENING };
                panel.path = Some(path.clone());
                cx.notify();
                let job = cx.background_spawn(async move {
                    if let Some(draft) = draft {
                        match (files.save_new)(&path, draft.text()) {
                            Ok(()) => Outcome::Written(draft, path),
                            Err(e) => Outcome::Failed(match e.kind() {
                                ErrorKind::AlreadyExists => text::EXISTS,
                                ErrorKind::InvalidData => text::INVALID,
                                _ => text::WRITE,
                            }),
                        }
                    } else {
                        files
                            .open(path)
                            .map_or(Outcome::Failed(text::ERROR), Outcome::Read)
                    }
                });
                cx.spawn_in(window, async move |host, cx| {
                    let result = job.await;
                    let _ = host.update_in(cx, |host, window, cx| {
                        host.file_result(id, result, window, cx)
                    });
                })
                .detach();
            });
        })
        .detach();
    }

    fn file_result(
        &mut self,
        id: u64,
        result: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.panel.as_mut().filter(|p| p.id == id && p.busy) else {
            return;
        };
        panel.busy = false;
        cx.notify();
        match result {
            Outcome::Failed(message) => {
                panel.message = message;
                window.focus(&panel.focus, cx);
            }
            Outcome::Read(next) => {
                let previous = panel.previous.clone();
                self.panel = None;
                self.request_leave(Continuation::Open(next), Some(previous), window, cx);
            }
            Outcome::Written(draft, path) => {
                if let Screen::Example(p) = &mut self.screen {
                    if let Some(mut dialog) = self.dialog.take() {
                        match dialog.decision.saved(p, draft, path) {
                            Transition::Proceed(next) => {
                                self.panel = None;
                                self.proceed(next, window, cx);
                                return;
                            }
                            Transition::Confirm(decision) => {
                                dialog.decision = decision;
                                self.dialog = Some(dialog);
                            }
                            Transition::Stay => unreachable!("a save cannot cancel a decision"),
                        }
                    } else if p.saved(draft, path) {
                        self.panel = None;
                        self.focus_editor(window, cx);
                        return;
                    }
                }
                panel.message = text::STALE;
                window.focus(&panel.focus, cx);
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
        if panel.busy {
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        if key.key == "escape" {
            self.cancel_panel(window, cx);
        } else if super::is_traversal(key) {
            let handles = panel.handles(
                self.dialog.is_some(),
                matches!(self.screen, Screen::Example(_)),
            );
            let current = handles
                .iter()
                .position(|f| f.is_focused(window))
                .unwrap_or(0);
            let step = if key.modifiers.shift {
                handles.len() - 1
            } else {
                1
            };
            window.focus(handles[(current + step) % handles.len()], cx);
            self.tab_navigation = true;
            cx.notify();
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn file_panel(
        &self,
        p: Palette,
        panel: &Panel,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let id = panel.id;
        let action =
            |key: &'static str, label: &'static str, choice: Choice, index: Option<usize>| {
                let handle = index.map_or(&panel.focus, |i| &panel.actions[i]);
                button(self.tab_navigation, cx, p, key, label, ButtonKind::Normal)
                    .track_focus(handle)
                    .w_full()
                    .flex_none()
                    .justify_between()
                    .child(label)
                    .when_some(index, |row, i| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.quiet))
                                .child(text::KEYS[i]),
                        )
                    })
                    .on_click(cx.listener(move |host, _, window, cx| {
                        if host.panel.as_ref().is_none_or(|p| p.id != id || p.busy) {
                            return;
                        }
                        match choice {
                            Choice::Cancel => host.cancel_panel(window, cx),
                            Choice::New => {
                                host.panel = None;
                                if let Some(intent) = host.new_intent() {
                                    host.request_new(intent, window, cx);
                                }
                            }
                            Choice::Open => host.pick_file(false, window, cx),
                            Choice::Save => host.pick_file(true, window, cx),
                        }
                    }))
            };
        let path = panel.path.as_deref().or_else(|| match &self.screen {
            Screen::Example(p) => p.destination(),
            _ => None,
        });
        let chrome = self.chrome(window);
        let size = window.viewport_size();
        let top = px(super::frame::TOP + super::frame::GROUP + 9.);
        let width = px(226.).min(size.width - px(28.));
        let left = menu_left(chrome, size.width, width, panel.trailing);
        let error = !panel.busy && panel.message != text::HINT;
        let card = div()
            .id(("file", id))
            .role(Role::Dialog)
            .aria_label(text::TITLE)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .absolute()
            .top(top)
            .left(left)
            .w(width)
            .max_h(size.height - top - px(14.))
            .overflow_y_scroll()
            .occlude()
            .bg(rgb(p.card))
            .shadow_md()
            .rounded(px(pell_design::ISLAND_RADIUS))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px(pell_design::LABEL_SIZE))
            .text_color(rgb(p.ink))
            .when(!panel.busy, |el| {
                el.when(self.dialog.is_none(), |row| {
                    row.child(action("new", text::NEW, Choice::New, Some(0)))
                        .child(action("open", text::OPEN, Choice::Open, Some(1)))
                })
                .when(matches!(self.screen, Screen::Example(_)), |row| {
                    row.child(action("save", text::SAVE, Choice::Save, Some(2)))
                })
                .child(action("cancel", text::CANCEL, Choice::Cancel, None))
                .child(div().mx_2().my_1().h(px(1.)).flex_none().bg(rgb(p.line)))
            })
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex_none()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(if error { p.danger } else { p.quiet }))
                    .when(error, |el| el.font_weight(gpui::FontWeight::MEDIUM))
                    .child(gpui::text!(panel.message)),
            )
            .when_some(path, |el, path| {
                el.child(
                    div()
                        .px_2()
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
                        if host.panel.as_ref().is_some_and(|p| p.id == id) {
                            host.cancel_panel(window, cx);
                        }
                        cx.stop_propagation();
                    })),
            )
            .child(card)
    }
}

impl Panel {
    fn handles(&self, confirming: bool, editable: bool) -> Vec<&FocusHandle> {
        let mut handles = vec![&self.focus];
        if !confirming {
            handles.extend([&self.actions[0], &self.actions[1]]);
        }
        if editable {
            handles.push(&self.actions[2]);
        }
        handles
    }
}

fn menu_left(
    chrome: super::chrome::Chrome,
    client: gpui::Pixels,
    width: gpui::Pixels,
    trailing: bool,
) -> gpui::Pixels {
    let anchor = if trailing {
        client - chrome.trailing - width
    } else {
        chrome.new_left()
    };
    anchor.min(client - px(14.) - width).max(px(14.))
}

#[test]
fn popup_tracks_its_invoker_and_stays_inside_the_client() {
    use pell_platform::Caption;
    let width = px(226.);
    for client in [px(430.), px(740.), px(4300.)] {
        for native in [
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.),
                height: px(32.),
            },
        ] {
            let frame = super::chrome::Chrome::layout(native, client);
            let start = menu_left(frame, client, width, false);
            let end = menu_left(frame, client, width, true) + width;
            assert_eq!(start, frame.new_left().max(px(14.)));
            assert_eq!(end, client - frame.trailing.max(px(14.)));
            assert!(start + width <= client - px(14.) && end - width >= px(14.));
        }
    }
}
