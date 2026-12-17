use super::{Host, LIGHT, Screen, heading, island, named_surface};
use gpui::{Context, Div, FocusHandle, Role, Stateful, Window, div, prelude::*, px, rgb};
use pell_views::presentation::{CloseAnswer, CloseRequest};

pub(super) struct Dialog {
    request: CloseRequest,
    pub cancel: FocusHandle,
    previous: FocusHandle,
}

impl Host {
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_input(window, cx);
        let Screen::Example(presenter) = &mut self.screen else {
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
        if presenter.answer_close(request, answer) {
            pell_platform::close(window);
        } else if presenter.pending_close().is_none()
            && let Some(dialog) = self.dialog.take()
        {
            self.focus_control(&dialog.previous, window, cx);
            cx.notify();
        }
    }

    // Replace the entire interactive and accessibility tree while deciding.
    pub(super) fn confirm_close(&self, dialog: &Dialog, cx: &Context<Self>) -> Stateful<Div> {
        let request = dialog.request;
        let button = |id: &'static str, label: &'static str, answer| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .rounded_lg()
                .border_2()
                .border_color(gpui::transparent_black())
                .focus(|style| style.border_color(rgb(LIGHT.accent)))
                .hover(|style| style.bg(rgb(LIGHT.hover)))
                .px_3()
                .py_2()
                .on_click(cx.listener(move |host, _, window, cx| {
                    host.answer_close(&request, answer, window, cx);
                }))
                .child(label)
        };
        // GPUI derives AccessKit node IDs from the full element path. A delayed
        // click on a retired Discard must never resolve to the next listener.
        named_surface(("close-dialog", request.id()), LIGHT, &self.focus)
            .role(Role::AlertDialog)
            .aria_label(CloseRequest::TITLE)
            .aria_description(CloseRequest::WARNING)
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
            .child(heading(CloseRequest::TITLE).text_size(px(24.)))
            .child(gpui::text!(CloseRequest::WARNING))
            .child(
                div().flex().child(
                    island(LIGHT)
                        .child(
                            button("cancel", CloseRequest::CANCEL, CloseAnswer::Cancel)
                                .track_focus(&dialog.cancel),
                        )
                        .child(button(
                            "discard",
                            CloseRequest::DISCARD,
                            CloseAnswer::Discard,
                        )),
                ),
            )
    }
}
