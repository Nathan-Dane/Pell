use super::{ButtonKind, Host, Palette, Screen, application, button, heading};
use gpui::{Context, Div, FocusHandle, Role, Stateful, Window, div, prelude::*, px};
use pell_views::presentation::{CloseAnswer, CloseRequest};

pub(super) struct Dialog {
    pub request: CloseRequest,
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
        let Screen::Example(presenter) = &mut self.screen else {
            pell_platform::close(window);
            return;
        };
        if let Some(request) = presenter.request_close() {
            self.show_confirmation(request, window, cx);
            cx.notify();
        } else {
            pell_platform::close(window);
        }
    }

    pub(super) fn show_confirmation(
        &mut self,
        request: CloseRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Default focus is not Tab traversal, even when the OS omits mouse events.
        self.tab_navigation = false;
        let dialog = self.dialog.get_or_insert_with(|| Dialog {
            request,
            cancel: cx.focus_handle().tab_stop(true),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
        });
        dialog.request = request;
        window.focus(&dialog.cancel, cx);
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
        if self.panel.is_some() || self.dialog.as_ref().is_none_or(|d| d.request != *request) {
            return;
        }
        if request.is_new() && presenter.answer_new(request, answer) {
            self.finish_new(window, cx);
        } else if presenter.answer_close(request, answer) {
            pell_platform::close(window);
        } else if presenter.pending_close().is_none()
            && let Some(dialog) = self.dialog.take()
        {
            self.staged = None;
            if request.is_new() && presenter.source_input().is_some() {
                self.focus_editor(window, cx);
            } else {
                self.focus_control(&dialog.previous, window, cx);
            }
            cx.notify();
        }
    }

    // Replace the entire interactive and accessibility tree while deciding.
    pub(super) fn confirm_close(
        &self,
        p: Palette,
        dialog: &Dialog,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let request = dialog.request;
        let warning = if self.staged.is_some() {
            pell_views::presentation::files::labels::REPLACE
        } else {
            request.warning()
        };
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
                                                    && host
                                                        .dialog
                                                        .as_ref()
                                                        .is_some_and(|d| d.request == request)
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
