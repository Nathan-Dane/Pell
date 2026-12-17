use super::{ButtonKind, Host, Palette, Screen, application, button, heading};
use gpui::{Context, Div, FocusHandle, Role, Stateful, Window, div, prelude::*, px};
use pell_views::operations::{Continuation, Decision, Transition};
use pell_views::presentation::{CloseAnswer, CloseRequest};

pub(super) struct Dialog {
    pub decision: Decision,
    pub cancel: FocusHandle,
    previous: FocusHandle,
}

impl Host {
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.is_some() {
            self.cancel_panel(window, cx);
            return;
        }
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
        let dialog = self.dialog.insert(Dialog {
            decision,
            cancel: cx.focus_handle().tab_stop(true),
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
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let replacement = dialog.decision.is_replacement();
        match dialog.decision.answer(presenter, *request, answer) {
            Transition::Proceed(next) => self.proceed(next, window, cx),
            Transition::Confirm(decision) => {
                dialog.decision = decision;
                self.dialog = Some(dialog);
            }
            Transition::Stay => {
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
        let request = dialog.decision.request();
        let warning = dialog.decision.warning();
        let answer_button = |id: &'static str, label: &'static str, answer| {
            let kind = match answer {
                CloseAnswer::Cancel => ButtonKind::Normal,
                CloseAnswer::Discard => ButtonKind::Destructive,
            };
            button(self.tab_navigation, cx, p, id, label, kind)
                .on_click(cx.listener(move |host, _, window, cx| {
                    host.answer_close(&request, answer, window, cx);
                }))
                .child(label)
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
                    if event.keystroke.key == "escape" {
                        window.prevent_default();
                        cx.stop_propagation();
                        host.answer_close(&request, CloseAnswer::Cancel, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .id("decision")
                    .max_w(px(400.))
                    .max_h_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .bg(gpui::rgb(p.card))
                    .rounded(px(pell_design::ISLAND_RADIUS))
                    .shadow_md()
                    .child(heading(CloseRequest::TITLE).text_size(px(20.)))
                    .child(gpui::text!(warning))
                    .child(
                        div().flex().child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(2.))
                                .child(
                                    answer_button(
                                        "cancel",
                                        CloseRequest::CANCEL,
                                        CloseAnswer::Cancel,
                                    )
                                    .track_focus(&dialog.cancel),
                                )
                                .when(self.files.is_some(), |row| {
                                    row.child(
                                        button(
                                            self.tab_navigation,
                                            cx,
                                            p,
                                            "save-before-close",
                                            pell_views::presentation::files::labels::SAVE,
                                            ButtonKind::Normal,
                                        )
                                        .child(pell_views::presentation::files::labels::SAVE)
                                        .on_click(
                                            cx.listener(move |host, _, window, cx| {
                                                if host.panel.is_none()
                                                    && host.dialog.as_ref().is_some_and(|d| {
                                                        d.decision.request() == request
                                                    })
                                                {
                                                    host.pick_file(true, window, cx);
                                                }
                                            }),
                                        ),
                                    )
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
