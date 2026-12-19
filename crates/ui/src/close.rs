use super::{ButtonKind, Host, Palette, Screen, application, button, heading};
use gpui::{Context, Div, FocusHandle, Role, Stateful, Window, div, prelude::*, px};
use pell_views::operations::{Continuation, Decision, Transition};
use pell_views::presentation::{CloseAnswer, CloseRequest};

pub(super) struct Dialog {
    pub cancel: FocusHandle,
    save: FocusHandle,
    discard: FocusHandle,
    previous: FocusHandle,
}

impl Host {
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            self.cancel_panel(window, cx);
            return;
        }
        self.file_lifecycle.dismiss();
        self.modal_press = None;
        self.press = None;
        self.end_input(window, cx);
        self.request_leave(Continuation::Close, None, window, cx);
    }

    pub(super) fn request_leave(
        &mut self,
        next: Continuation,
        previous: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let transition = match &mut self.screen {
            Screen::Example(p) => Decision::start(p, next),
            Screen::Inspection(_) => Transition::Proceed(next),
        };
        match transition {
            Transition::Proceed(next) => self.proceed(next, window, cx),
            Transition::Confirm(decision) => {
                if let Some(previous) = previous {
                    window.focus(&previous, cx);
                }
                self.show_confirmation(decision, window, cx);
            }
            Transition::Stay => {
                if let Some(dialog) = &self.dialog {
                    self.tab_navigation = false;
                    window.focus(&dialog.cancel, cx);
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn proceed(
        &mut self,
        next: Continuation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match next {
            Continuation::Close => pell_platform::close(window),
            Continuation::New => self.start_untitled(window, cx),
            Continuation::Open(opened) => self.install_opened(opened, window, cx),
        }
    }

    pub(super) fn show_confirmation(
        &mut self,
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Default focus is not Tab traversal, even when the OS omits mouse events.
        self.tab_navigation = false;
        self.file_lifecycle.set_decision(decision);
        let dialog = self.dialog.insert(Dialog {
            cancel: cx.focus_handle().tab_stop(true),
            save: cx.focus_handle().tab_stop(true),
            discard: cx.focus_handle().tab_stop(true),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
        });
        window.focus(&dialog.cancel, cx);
        cx.notify();
    }

    fn answer_close(
        &mut self,
        request: &CloseRequest,
        answer: CloseAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Example(presenter) = &mut self.screen else {
            return;
        };
        if self.panel.is_some() {
            return;
        }
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let decision = self
            .file_lifecycle
            .take_decision()
            .expect("active confirmation");
        let replacement = decision.is_replacement();
        match decision.answer(presenter, *request, answer) {
            Transition::Proceed(next) => {
                self.file_lifecycle.dismiss();
                self.proceed(next, window, cx);
            }
            Transition::Confirm(decision) => {
                self.file_lifecycle.set_decision(decision);
                self.dialog = Some(dialog);
            }
            Transition::Stay => {
                self.file_lifecycle.dismiss();
                if replacement && presenter.source_input().is_some() {
                    self.focus_editor(window, cx);
                } else {
                    self.focus_control(&dialog.previous, window, cx);
                }
                cx.notify();
            }
        }
    }

    // Replace the entire interactive and accessibility tree while deciding.
    pub(super) fn confirm_close(
        &self,
        p: Palette,
        dialog: &Dialog,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let decision = self.file_lifecycle.decision().expect("active confirmation");
        let request = decision.request();
        let warning = decision.warning();
        let answer_button = |id: &'static str, label: &'static str, answer| {
            let (kind, focus) = match answer {
                CloseAnswer::Cancel => (ButtonKind::Normal, &dialog.cancel),
                CloseAnswer::Discard => (ButtonKind::Destructive, &dialog.discard),
            };
            let el = super::controls::keyboard_cue(
                button(false, cx, p, id, label, kind),
                self.tab_navigation,
                p,
                kind,
                focus,
            )
            .child(label);
            self.modal_action(el, id, focus, cx, move |host, window, cx| {
                host.answer_close(&request, answer, window, cx);
            })
        };
        // GPUI derives AccessKit node IDs from the full element path. A delayed
        // click on a retired Discard must never resolve to the next listener.
        application(("close-dialog", request.id()), p)
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .justify_center()
            .px_4()
            .pt(px(52.))
            .pb_4()
            .role(Role::AlertDialog)
            .aria_label(CloseRequest::TITLE)
            .aria_description(warning)
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
                    if let Some(escape) = super::modal::Escape::from_event(event) {
                        window.prevent_default();
                        cx.stop_propagation();
                        if escape == super::modal::Escape::Fresh {
                            host.answer_close(&request, CloseAnswer::Cancel, window, cx);
                        }
                    }
                }),
            )
            .child(
                super::modal::decision_card("decision", p)
                    .max_w(px(400.))
                    .max_h_full()
                    .gap_3()
                    .p_4()
                    .child(heading(CloseRequest::TITLE).text_size(px(20.)))
                    .child(gpui::text!(warning))
                    .child(
                        div().flex().child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(2.))
                                .child(answer_button(
                                    "cancel",
                                    CloseRequest::CANCEL,
                                    CloseAnswer::Cancel,
                                ))
                                .when(self.files.is_some(), |row| {
                                    let id = "save-before-close";
                                    let label = pell_views::presentation::files::labels::SAVE;
                                    let kind = ButtonKind::Affirmative;
                                    let el = super::controls::keyboard_cue(
                                        button(false, cx, p, id, label, kind),
                                        self.tab_navigation,
                                        p,
                                        kind,
                                        &dialog.save,
                                    )
                                    .child(label);
                                    row.child(self.modal_action(
                                        el,
                                        id,
                                        &dialog.save,
                                        cx,
                                        |host, window, cx| {
                                            host.pick_file(true, window, cx);
                                        },
                                    ))
                                })
                                .child(answer_button(
                                    "discard",
                                    CloseRequest::DISCARD,
                                    CloseAnswer::Discard,
                                )),
                        ),
                    ),
            )
    }
}
