use super::{ButtonKind, Host, Palette, Screen, application, button, heading, surfaces};
use gpui::{
    Context, Div, FocusHandle, FontWeight, PathBuilder, Role, ScrollHandle, Stateful, Window,
    canvas, div, point, prelude::*, px, rgb,
};
use pell_design::appearance::SurfaceRole;
use pell_views::operations::{
    Continuation, Decision, FileCommand, FileKind, FilePhase, Transition,
};
use pell_views::presentation::{CloseAnswer, CloseRequest, files::labels};
use std::path::PathBuf;

pub(super) struct Dialog {
    pub cancel: FocusHandle,
    save: FocusHandle,
    discard: FocusHandle,
    previous: FocusHandle,
    item: (String, &'static str, Option<PathBuf>),
    details: ScrollHandle,
}

// The heading and unsaved state supply the symbol's meaning to assistive technology.
fn unsaved_symbol(p: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x, y| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(1.5));
            path.move_to(at(3., 16.));
            path.line_to(at(3., 2.));
            path.line_to(at(10., 2.));
            path.line_to(at(14., 6.));
            path.line_to(at(14., 16.));
            path.close();
            path.move_to(at(10., 2.));
            path.line_to(at(10., 6.));
            path.line_to(at(14., 6.));
            path.move_to(at(8.5, 8.));
            path.line_to(at(8.5, 11.));
            path.move_to(at(8.5, 12.5));
            path.line_to(at(8.5, 14.));
            window.paint_path(
                path.build().expect("fixed document symbol"),
                rgb(p.theme.warning().rgb),
            );
        },
    )
    .size(px(18.))
    .flex_none()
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
                    self.tab_navigation = window.last_input_was_keyboard();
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
        let Screen::Example(presenter) = &self.screen else {
            unreachable!("leave confirmation needs an editor");
        };
        let (name, state, path) = presenter
            .close_item(&decision.request())
            .expect("active leave item");
        self.tab_navigation = window.last_input_was_keyboard();
        self.file_lifecycle.set_decision(decision);
        let dialog = self.dialog.insert(Dialog {
            cancel: cx.focus_handle().tab_stop(true),
            save: cx.focus_handle().tab_stop(true),
            discard: cx.focus_handle().tab_stop(true),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            item: (name, state, path.map(ToOwned::to_owned)),
            details: ScrollHandle::new(),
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
                self.tab_navigation = window.last_input_was_keyboard();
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
        let (name, state, path) = &dialog.item;
        let state = *state;
        let accessible_name = path
            .as_ref()
            .map_or_else(|| name.clone(), |path| path.display().to_string());
        let parent = path
            .as_deref()
            .and_then(std::path::Path::parent)
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| path.display().to_string());
        // Keep the extension visible even when the stem needs several lines.
        let suffix = path
            .as_ref()
            .and_then(|path| path.extension())
            .map(|extension| format!(".{}", extension.to_string_lossy()))
            .filter(|suffix| name.ends_with(suffix.as_str()));
        let stem = suffix
            .as_ref()
            .map_or(name.as_str(), |suffix| &name[..name.len() - suffix.len()]);
        let path_overflows = dialog.details.max_offset().y > px(0.);
        let source = self.screen.file_source();
        let scope = self.file_scope();
        let can_save = self.files.is_some()
            && source
                .target(scope)
                .allows(FileCommand::SaveAs, source, scope);
        let title = request.title(can_save);
        let details = dialog.details.clone();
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
            .aria_label(title)
            .aria_description(warning)
            .when(parent.is_some(), |el| {
                el.aria_keyshortcuts("PageUp PageDown Home End")
            })
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
                    if let Some(escape) = super::modal::Escape::from_event(event) {
                        window.prevent_default();
                        cx.stop_propagation();
                        if escape == super::modal::Escape::Fresh {
                            host.answer_close(&request, CloseAnswer::Cancel, window, cx);
                        }
                    } else if !event.keystroke.modifiers.modified() {
                        let limit = details.max_offset().y;
                        if limit == px(0.) {
                            return;
                        }
                        let offset = details.offset().y;
                        let page = details.bounds().size.height;
                        let next = match event.keystroke.key.as_str() {
                            "pageup" => offset + page,
                            "pagedown" => offset - page,
                            "home" => px(0.),
                            "end" => -limit,
                            _ => return,
                        };
                        details.set_offset(point(px(0.), next.clamp(-limit, px(0.))));
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(
                super::modal::decision_card("decision", p)
                    .w_full()
                    .max_w(px(400.))
                    .max_h_full()
                    .overflow_hidden()
                    .gap_3()
                    .p_4()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_2()
                            .child(unsaved_symbol(p))
                            .child(heading(title).min_w_0().text_size(px(19.))),
                    )
                    .child(
                        surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Card))
                            .id("affected-document")
                            .role(Role::Group)
                            .aria_label(accessible_name)
                            .aria_description(state)
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .p_3()
                            .whitespace_normal()
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_end()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_height(px(18.))
                                    .child(div().min_w_0().line_clamp(4).child(
                                        gpui::Text::new_inaccessible(stem.to_owned().into()),
                                    ))
                                    .when_some(suffix, |row, suffix| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .max_w(px(120.))
                                                .truncate()
                                                .child(gpui::Text::new_inaccessible(suffix.into())),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(rgb(p.quiet))
                                    .child(gpui::Text::new_inaccessible(state.into())),
                            )
                            .when_some(parent, |card, parent| {
                                let scroll = dialog.details.clone();
                                card.child(
                                    div()
                                        .on_children_prepainted(move |_, window, _| {
                                            if (scroll.max_offset().y > px(0.)) != path_overflows {
                                                window.request_animation_frame();
                                            }
                                        })
                                        .id("leave-path")
                                        .mt_1()
                                        .min_h_0()
                                        .max_h(px(48.))
                                        .overflow_y_scroll()
                                        .track_scroll(&dialog.details)
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .text_color(rgb(p.quiet))
                                        .child(gpui::Text::new_inaccessible(parent.into())),
                                )
                                .when(path_overflows, |card| {
                                    card.child(
                                        div()
                                            .flex_none()
                                            .text_size(px(12.))
                                            .text_color(rgb(p.quiet))
                                            .child(gpui::text!(
                                                id = "leave-path-cue",
                                                CloseRequest::SCROLL_PATH
                                            )),
                                    )
                                })
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(p.theme.warning().rgb))
                            .child(gpui::Text::new_inaccessible(warning.into())),
                    )
                    .when(can_save, |card| {
                        card.child(
                            div()
                                .flex_none()
                                .text_color(rgb(p.quiet))
                                .child(gpui::text!(id = "save-hint", labels::HINT)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .flex_wrap()
                            .justify_between()
                            .gap_2()
                            .border_t_1()
                            .border_color(rgb(p.line))
                            .pt_2()
                            .child(answer_button(
                                "discard",
                                CloseRequest::DISCARD,
                                CloseAnswer::Discard,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(answer_button(
                                        "cancel",
                                        CloseRequest::CANCEL,
                                        CloseAnswer::Cancel,
                                    ))
                                    .when(can_save, |row| {
                                        let id = "save-before-close";
                                        let label = labels::SAVE;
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
                                                host.tab_navigation =
                                                    window.last_input_was_keyboard();
                                                host.pick_file(true, window, cx);
                                                // A cancelled picker reveals the same confirmation.
                                                if matches!(
                                                    host.file_lifecycle.phase(),
                                                    FilePhase::Picking(FileKind::SaveAs)
                                                ) && let Some(dialog) = &host.dialog
                                                {
                                                    window.focus(&dialog.save, cx);
                                                }
                                            },
                                        ))
                                    }),
                            ),
                    ),
            )
    }
}
