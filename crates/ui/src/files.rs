//! One modal operation per window. Keep the old screen until a replacement is ready.
use super::{ButtonKind, Host, Palette, Screen, button, heading, island, named_surface};
use gpui::{Context, Div, FocusHandle, Role, Stateful, Window, div, prelude::*};
use pell_views::presentation::{
    Inspection, Intent,
    files::{Draft, labels as text},
};
use std::{io::ErrorKind, path::PathBuf};

pub(super) struct Panel {
    id: u64,
    pub focus: FocusHandle,
    previous: FocusHandle,
    message: &'static str,
    pub busy: bool,
    path: Option<PathBuf>,
}

enum Outcome {
    Read(Inspection),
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
        let draft = match (&self.screen, save) {
            (Screen::Example(p), true) => p.draft(),
            _ => None,
        };
        if save && draft.is_none() {
            self.cancel_panel(window, cx);
            return;
        }
        self.file_serial += 1;
        let id = self.file_serial;
        let panel = self.panel.as_mut().expect("active picker");
        panel.id = id;
        panel.busy = true;
        panel.message = text::PICK;
        panel.path = None;
        window.focus(&self.focus, cx);
        cx.notify();
        let picker = pell_platform::pick_file(cx, save);
        cx.spawn_in(window, async move |host, cx| {
            let selected = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(panel) = host.panel.as_mut().filter(|p| p.id == id && p.busy) else {
                    return;
                };
                let path = match selected {
                    Ok(Some(path)) => path,
                    Ok(None) => {
                        panel.busy = false;
                        host.cancel_panel(window, cx);
                        return;
                    }
                    Err(()) => {
                        host.file_result(
                            id,
                            Outcome::Failed(if save { text::WRITE } else { text::ERROR }),
                            window,
                            cx,
                        );
                        return;
                    }
                };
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
                        let mut i = (files.inspect)(path);
                        if let Some(read) = i.take_read()
                            && i.deliver(read.execute())
                            && i.loaded()
                        {
                            Outcome::Read(i)
                        } else {
                            Outcome::Failed(text::ERROR)
                        }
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
                let path = panel.path.take().expect("selected file");
                self.panel = None;
                self.staged = Some((next, path));
                if let Screen::Example(p) = &mut self.screen
                    && let Some(request) = p.request_new()
                {
                    window.focus(&previous, cx);
                    self.show_confirmation(request, window, cx);
                } else {
                    self.finish_new(window, cx);
                }
            }
            Outcome::Written(draft, path) => {
                if let Screen::Example(p) = &mut self.screen
                    && p.saved(draft, path)
                {
                    self.panel = None;
                    if let Some(dialog) = self.dialog.take() {
                        if dialog.request.is_new() {
                            self.finish_new(window, cx)
                        } else {
                            pell_platform::close(window);
                        }
                    } else {
                        self.focus_editor(window, cx);
                    }
                } else {
                    panel.message = text::STALE;
                    window.focus(&panel.focus, cx);
                }
            }
        }
    }

    pub(super) fn finish_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((mut next, path)) = self.staged.take() else {
            self.start_untitled(window, cx);
            return;
        };
        self.dialog = None;
        self.note_focus = None;
        self.press = None;
        self.editor.reset_viewport();
        self.tab_navigation = false;
        if let Some((control, _)) = next.present().edit_copy
            && let Some(mut p) = control.activation.and_then(|intent| next.promote(intent))
        {
            let draft = p.draft().expect("newly admitted copy");
            assert!(p.saved(draft, path));
            self.screen = Screen::Example(p);
            self.focus_editor(window, cx);
        } else {
            self.last_title = next.present().title.into();
            window.set_window_title(&self.last_title);
            self.screen = Screen::Inspection(next);
            self.scroll.set_offset(Default::default());
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub(super) fn file_panel(
        &self,
        p: Palette,
        panel: &Panel,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = panel.id;
        let action = |key: &'static str, label: &'static str, choice: Choice| {
            button(self.tab_navigation, cx, p, key, label, ButtonKind::Normal)
                .child(label)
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
        let can_save = matches!(self.screen, Screen::Example(_));
        named_surface(("file", id), p, &self.focus)
            .role(Role::Dialog)
            .aria_label(text::TITLE)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .on_key_down(
                cx.listener(move |host, e: &gpui::KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape"
                        && host.panel.as_ref().is_some_and(|p| p.id == id)
                    {
                        host.cancel_panel(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .child(heading(text::TITLE))
            .child(gpui::text!(panel.message))
            .when(!panel.busy, |el| {
                el.child(
                    div().flex().child(
                        island(p)
                            .child(
                                action("cancel", text::CANCEL, Choice::Cancel)
                                    .track_focus(&panel.focus),
                            )
                            .when(self.dialog.is_none(), |row| {
                                row.child(action("new", text::NEW, Choice::New))
                                    .child(action("open", text::OPEN, Choice::Open))
                            })
                            .when(can_save, |row| {
                                row.child(action("save", text::SAVE, Choice::Save))
                            }),
                    ),
                )
            })
            .when(!panel.busy && self.dialog.is_none() && can_save, |el| {
                el.child(text::KEYS)
            })
            .when_some(path, |el, path| el.child(path.display().to_string()))
    }
}
