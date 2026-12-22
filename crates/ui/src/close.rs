use super::{
    ButtonKind, Host, Palette, Screen, button,
    modal::{
        decision::{self, DecisionLayout},
        filename::{self, Preview},
    },
    surfaces,
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, Hsla, PathBuilder, Pixels, Role, ScrollHandle, Stateful,
    Window, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::appearance::SurfaceRole;
use pell_views::operations::{
    Continuation, Decision, FileCommand, FileKind, FilePhase, FileScope, Transition,
};
use pell_views::presentation::{CloseAnswer, CloseRequest, files::labels};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

const DETAIL_LINE: f32 = 18.;
const DETAIL_LINES: f32 = 3.;
const FEEDBACK_SIZE: f32 = 13.;

fn leave_save_in_flight(phase: &FilePhase) -> bool {
    matches!(phase, FilePhase::Picking(_) | FilePhase::Working { .. })
}

fn detail_offset(offset: Pixels, lines: f32, limit: Pixels) -> Pixels {
    let line = (offset.as_f32() / DETAIL_LINE).round();
    px((line + lines) * DETAIL_LINE).clamp(-limit, px(0.))
}

fn wheel_offset(offset: Pixels, total: f32, limit: Pixels) -> (Pixels, f32) {
    let steps = (total / DETAIL_LINE).trunc();
    let next = if steps == 0. {
        offset
    } else {
        detail_offset(offset, steps, limit)
    };
    let remainder = if next == px(0.) && total > 0. || next == -limit && total < 0. {
        0.
    } else {
        total - steps * DETAIL_LINE
    };
    (next, remainder)
}

fn leave_save_feedback(phase: &FilePhase) -> Option<(String, bool)> {
    match phase {
        FilePhase::Working {
            kind: FileKind::Save | FileKind::SaveAs,
            path,
        } => {
            let basename = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
            Some((format!("{} · {basename}", labels::SAVING), false))
        }
        FilePhase::Failed {
            kind: FileKind::Save | FileKind::SaveAs,
            error,
            ..
        } => Some((error.message().into(), true)),
        _ => None,
    }
}

pub(super) struct Dialog {
    pub cancel: FocusHandle,
    pub(super) note_backdrop_offset: Rc<Cell<Option<Pixels>>>,
    save: FocusHandle,
    discard: FocusHandle,
    previous: FocusHandle,
    item: (String, &'static str, Option<PathBuf>),
    details: ScrollHandle,
    wheel_remainder: Rc<Cell<f32>>,
    layout: DecisionLayout,
    preview: Rc<RefCell<Option<(Pixels, Preview)>>>,
}

fn glyph(size: f32, ink: Hsla, strokes: &'static [&'static [(f32, f32)]]) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = size / 24.;
            let at = |(x, y)| bounds.origin + point(px(x * scale), px(y * scale));
            let mut path = PathBuilder::stroke(px(1.6 * scale));
            for stroke in strokes {
                if let Some((&start, rest)) = stroke.split_first() {
                    path.move_to(at(start));
                    for &vertex in rest {
                        path.line_to(at(vertex));
                    }
                }
            }
            window.paint_path(path.build().expect("fixed decision symbol"), ink);
        },
    )
    .size(px(size))
    .flex_none()
}

impl Host {
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.operations.yield_focus();
        if self.file_in_flight() {
            self.hold_file_work(cx);
            return;
        }
        if self.panel.is_some() {
            self.cancel_panel(window, cx);
            return;
        }
        if self.dialog.is_some() {
            self.request_leave(Continuation::Close, None, window, cx);
            return;
        }
        // Like a mounted comparison, a parked one is settled before leaving.
        if let Some(id) = self.tabs.pending_review(&self.sessions) {
            self.switch_tab(id, window, cx);
            return;
        }
        self.operations.abandon_opens();
        self.sessions.begin_window_close(Screen::dirty);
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
        if self.leave_actions_locked() {
            return;
        }
        let transition = match self.sessions.active_mut() {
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
            Continuation::Close => self.finish_desktop_close(window, cx),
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
        let Screen::Example(presenter) = self.sessions.active() else {
            unreachable!("leave confirmation needs an editor");
        };
        let (name, state, path) = presenter
            .close_item(&decision.request())
            .expect("active leave item");
        self.tab_navigation = window.last_input_was_keyboard();
        self.file_lifecycle.set_decision(decision);
        let dialog = self.dialog.insert(Dialog {
            cancel: cx.focus_handle().tab_stop(true),
            note_backdrop_offset: Rc::default(),
            save: cx.focus_handle().tab_stop(true),
            discard: cx.focus_handle().tab_stop(true),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            item: (name, state, path.map(ToOwned::to_owned)),
            details: ScrollHandle::new(),
            wheel_remainder: Rc::new(Cell::new(0.)),
            layout: DecisionLayout::new(window),
            preview: Rc::default(),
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
        if self.panel.is_some() || self.leave_actions_locked() {
            return;
        }
        let Screen::Example(presenter) = self.sessions.active_mut() else {
            return;
        };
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
                if self.files.is_some() && !replacement {
                    self.cancel_window_close(window, cx);
                } else if replacement && presenter.source_input().is_some() {
                    self.focus_editor(window, cx);
                } else {
                    self.focus_control(&dialog.previous, window, cx);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn leave_actions_locked(&self) -> bool {
        self.dialog.is_some() && leave_save_in_flight(self.file_lifecycle.phase())
    }

    pub(super) fn focus_leave_save(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.dialog else { return };
        let Some(decision) = self.file_lifecycle.decision() else {
            return;
        };
        let focus = if self.leave_save_command(decision.request()).is_some() {
            &dialog.save
        } else {
            &dialog.cancel
        };
        window.focus(focus, cx);
        cx.notify();
    }

    fn leave_save_command(&self, request: CloseRequest) -> Option<FileCommand> {
        self.files?;
        let source = self.sessions.active().file_source();
        let confirmation = FileScope::Confirmation(request);
        let target = source.target(confirmation);
        [FileCommand::Save, FileCommand::SaveAs]
            .into_iter()
            .find(|&command| {
                (command != FileCommand::Save || self.disk_warning().is_none())
                    && target.allows(command, source, confirmation)
            })
    }

    fn save_before_leave(
        &mut self,
        request: CloseRequest,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_lifecycle.decision().map(Decision::request) != Some(request) {
            return;
        }
        let target = self
            .sessions
            .active()
            .file_source()
            .target(self.file_scope());
        self.run_file(target, command, window, cx);
    }

    // The paint-only document and native caption masks sit below this overlay.
    pub(super) fn confirm_close(
        &self,
        p: Palette,
        dialog: &Dialog,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let decision = self.file_lifecycle.decision().expect("active confirmation");
        let request = decision.request();
        let details_overflow = dialog
            .preview
            .borrow()
            .as_ref()
            .is_some_and(|(_, p)| p.details)
            && dialog.details.max_offset().y > px(0.);
        let save_command = self.leave_save_command(request);
        let can_save = save_command.is_some();
        let note_discard = !can_save
            && matches!(self.sessions.active(), Screen::Example(p) if p.source_input().is_none());
        let busy = self.leave_actions_locked();
        let feedback = leave_save_feedback(self.file_lifecycle.phase());
        let attempt = self.file_lifecycle.generation();
        let title = request.title(can_save);
        let summary = if note_discard {
            CloseRequest::FINAL_DISCARD_WARNING
        } else {
            request.summary(can_save)
        };
        let details = dialog.details.clone();
        let wheel_remainder = dialog.wheel_remainder.clone();
        let answer_button = |id: &'static str, label: &'static str, answer| {
            let (kind, focus) = match answer {
                CloseAnswer::Cancel => (ButtonKind::Normal, &dialog.cancel),
                CloseAnswer::Discard if note_discard => (ButtonKind::Discard, &dialog.discard),
                CloseAnswer::Discard => (ButtonKind::Destructive, &dialog.discard),
            };
            let el = super::controls::keyboard_cue(
                button(false, cx, p, id, label, kind),
                self.tab_navigation,
                p,
                kind,
                focus,
            )
            .min_h(px(32.))
            .px_3()
            .font_weight(FontWeight::SEMIBOLD)
            .when(busy, |el| {
                el.a11y_synthetic_children(|builder| builder.parent_node().set_disabled())
            })
            .when(kind == ButtonKind::Discard, |el| {
                el.child(glyph(
                    16.,
                    surfaces::color(p.theme.control(kind).foreground),
                    &[
                        &[(3., 6.), (21., 6.)],
                        &[(9., 6.), (9., 3.), (15., 3.), (15., 6.)],
                        &[(5., 6.), (6., 20.), (18., 20.), (19., 6.)],
                        &[(10., 10.), (10., 16.)],
                        &[(14., 10.), (14., 16.)],
                    ],
                ))
            })
            .child(label);
            if busy {
                el.track_focus(focus)
            } else {
                self.modal_action(el, id, focus, cx, move |host, window, cx| {
                    host.answer_close(&request, answer, window, cx);
                })
            }
        };
        let save = save_command.map(|command| {
            let id = command.id();
            let label = command.label();
            let kind = ButtonKind::Affirmative;
            let el = super::controls::keyboard_cue(
                button(false, cx, p, id, label, kind),
                self.tab_navigation,
                p,
                kind,
                &dialog.save,
            )
            .min_h(px(32.))
            .min_w(px(88.))
            .px_3()
            .font_weight(FontWeight::SEMIBOLD)
            .when(busy, |el| {
                el.a11y_synthetic_children(|builder| builder.parent_node().set_disabled())
            })
            .child(label);
            if busy {
                el.track_focus(&dialog.save)
            } else {
                self.modal_action(el, id, &dialog.save, cx, move |host, window, cx| {
                    host.tab_navigation = window.last_input_was_keyboard();
                    host.save_before_leave(request, command, window, cx);
                })
            }
        });
        let footer = decision::footer(
            answer_button("cancel", CloseRequest::CANCEL, CloseAnswer::Cancel),
            std::iter::once(answer_button(
                "discard",
                CloseRequest::DISCARD,
                CloseAnswer::Discard,
            ))
            .chain(save),
        );

        // GPUI derives AccessKit node IDs from the full element path. A delayed
        // click on a retired Discard must never resolve to the next listener.
        div()
            .id(("close-dialog", request.id()))
            .absolute()
            .inset_0()
            .text_color(rgb(p.ink))
            .text_size(px(pell_design::BODY_SIZE))
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .justify_center()
            .p(px(decision::CLIENT_MARGIN))
            .child(decision::scrim(p))
            .role(Role::AlertDialog)
            .aria_label(title)
            .aria_description(summary)
            .when(details_overflow, |el| {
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
                    } else if let Some(command) = super::new_note::file_shortcut(event)
                        && matches!(command, FileCommand::Save | FileCommand::SaveAs)
                    {
                        if !event.is_held
                            && let Some(primary) = save_command
                        {
                            let command = if command == FileCommand::Save {
                                primary
                            } else {
                                command
                            };
                            host.save_before_leave(request, command, window, cx);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    } else if details_overflow && !event.keystroke.modifiers.modified() {
                        let limit = details.max_offset().y;
                        if limit == px(0.) {
                            return;
                        }
                        let offset = details.offset().y;
                        let next = match event.keystroke.key.as_str() {
                            "pageup" => detail_offset(offset, DETAIL_LINES, limit),
                            "pagedown" => detail_offset(offset, -DETAIL_LINES, limit),
                            "home" => px(0.),
                            "end" => -limit,
                            _ => return,
                        };
                        wheel_remainder.set(0.);
                        details.set_offset(point(px(0.), next));
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(
                dialog
                    .layout
                    .shell("decision", p)
                    .child(decision::attention_heading(
                        p,
                        title,
                        summary,
                        None,
                        glyph(
                            24.,
                            surfaces::color(p.theme.warning()),
                            &[
                                &[(14., 4.), (5., 4.), (5., 20.), (14., 20.)],
                                &[(11., 12.), (21., 12.)],
                                &[(17., 8.), (21., 12.), (17., 16.)],
                            ],
                        ),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(affected_item(p, dialog, details_overflow))
                            .child(div().flex_none().h(px(DETAIL_LINE)).when_some(
                                feedback,
                                |row, (message, failed)| {
                                    let visible = filename::fit_middle(
                                        &message,
                                        "",
                                        dialog.layout.body_width(window, p) - 1.,
                                        |text| {
                                            filename::measure_at(window, text, FEEDBACK_SIZE, false)
                                        },
                                    );
                                    row.child(
                                        div()
                                            .id(("leave-save-feedback", attempt))
                                            .role(if failed { Role::Alert } else { Role::Status })
                                            .aria_label(message.clone())
                                            .aria_value(message)
                                            .a11y_synthetic_children(move |builder| {
                                                builder.parent_node().set_live(if failed {
                                                    gpui::accesskit::Live::Assertive
                                                } else {
                                                    gpui::accesskit::Live::Polite
                                                });
                                            })
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_size(px(FEEDBACK_SIZE))
                                            .line_height(px(18.))
                                            .text_color(rgb(if failed {
                                                p.danger
                                            } else {
                                                p.quiet
                                            }))
                                            .child(gpui::Text::new_inaccessible(visible.into())),
                                    )
                                },
                            )),
                    )
                    .child(footer),
            )
    }
}

fn affected_item(p: Palette, dialog: &Dialog, details_overflow: bool) -> Stateful<Div> {
    let (name, state, path) = &dialog.item;
    let accessible_name = path.as_ref().map_or_else(
        || name.clone(),
        |path| CloseRequest::native_label(path.as_os_str()),
    );
    let parent = path
        .as_deref()
        .and_then(std::path::Path::parent)
        .filter(|path| !path.as_os_str().is_empty())
        .map(|path| CloseRequest::native_label(path.as_os_str()));
    let extension = path
        .as_ref()
        .and_then(|path| path.extension())
        .and_then(|_| name.rsplit_once('.'))
        .map(|(_, extension)| extension.to_owned());
    let preview = dialog.preview.borrow().as_ref().map_or_else(
        || {
            Preview::new(
                name,
                extension.as_deref(),
                parent.as_deref(),
                state,
                40.,
                |text, _| text.chars().count() as f32,
            )
        },
        |(_, preview)| preview.clone(),
    );
    let preview_cache = dialog.preview.clone();
    let preview_name = name.clone();
    let state = *state;
    let pinned = div()
        .on_children_prepainted(move |children, window, _| {
            let Some(first) = children.first() else {
                return;
            };
            let width = first.size.width;
            if preview_cache
                .borrow()
                .as_ref()
                .is_some_and(|(previous, _)| *previous == width)
            {
                return;
            }
            let fitted = Preview::new(
                &preview_name,
                extension.as_deref(),
                parent.as_deref(),
                state,
                (width.as_f32() - 1.).max(0.),
                |text, bold| filename::measure(window, text, bold),
            );
            *preview_cache.borrow_mut() = Some((width, fitted));
            window.request_animation_frame();
        })
        .flex()
        .flex_col()
        .w_full()
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(14.))
                .line_height(px(DETAIL_LINE))
                .font_weight(FontWeight::SEMIBOLD)
                .child(gpui::Text::new_inaccessible(preview.name.into())),
        )
        .child(
            div()
                .mt(px(2.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.))
                .line_height(px(DETAIL_LINE))
                .text_color(rgb(p.quiet))
                .child(gpui::Text::new_inaccessible(preview.origin.into())),
        );
    let layout_scroll = dialog.details.clone();
    let wheel_scroll = dialog.details.clone();
    let wheel_remainder = dialog.wheel_remainder.clone();

    surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Card))
        .id("affected-document")
        .role(Role::Group)
        .aria_label(accessible_name.clone())
        .aria_description(state)
        .on_scroll(move |event, window, cx| {
            let limit = wheel_scroll.max_offset().y;
            if !details_overflow || limit == px(0.) {
                return;
            }
            // Accumulate trackpad input, but move in full lines so neither
            // edge of the capped viewport cuts through the text.
            let delta = event.delta.pixel_delta(px(DETAIL_LINE)).y.as_f32();
            let offset = wheel_scroll.offset().y;
            let (next, remainder) = wheel_offset(offset, wheel_remainder.get() + delta, limit);
            wheel_remainder.set(remainder);
            if next != offset {
                wheel_scroll.set_offset(point(px(0.), next));
                window.refresh();
            }
            cx.stop_propagation();
        })
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .p_3()
        .child(glyph(
            19.,
            rgb(p.quiet).into(),
            &[
                &[
                    (5., 21.),
                    (5., 3.),
                    (13., 3.),
                    (19., 9.),
                    (19., 21.),
                    (5., 21.),
                ],
                &[(13., 3.), (13., 9.), (19., 9.)],
                &[(8., 13.), (15., 13.)],
                &[(8., 17.), (13., 17.)],
            ],
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(pinned)
                .when(preview.details, |column| {
                    let text = div()
                        .on_children_prepainted(move |_, window, _| {
                            if (layout_scroll.max_offset().y > px(0.)) != details_overflow {
                                window.request_animation_frame();
                            }
                        })
                        .id("leave-details")
                        .flex()
                        .flex_col()
                        .w_full()
                        .mt_1()
                        .max_h(px(DETAIL_LINES * DETAIL_LINE))
                        .overflow_hidden()
                        .track_scroll(&dialog.details)
                        .whitespace_normal()
                        .line_height(px(DETAIL_LINE))
                        .text_size(px(12.))
                        .text_color(rgb(p.quiet))
                        .child(
                            div()
                                .flex_none()
                                .child(gpui::Text::new_inaccessible(name.clone().into())),
                        )
                        .when(path.is_some(), |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .child(gpui::Text::new_inaccessible(accessible_name.into())),
                            )
                        });
                    column.child(text)
                })
                .when(details_overflow, |el| {
                    el.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(DETAIL_LINE))
                            .text_color(rgb(p.quiet))
                            .child(gpui::text!(
                                id = "leave-details-cue",
                                CloseRequest::SCROLL_DETAILS
                            )),
                    )
                }),
        )
}

#[test]
fn leave_actions_lock_from_picker_start_until_the_attempt_settles() {
    use pell_views::operations::FileError;

    assert!(leave_save_in_flight(&FilePhase::Picking(FileKind::SaveAs)));
    assert!(leave_save_in_flight(&FilePhase::Working {
        kind: FileKind::SaveAs,
        path: "fresh.md".into(),
    }));
    assert!(!leave_save_in_flight(&FilePhase::Failed {
        kind: FileKind::SaveAs,
        path: None,
        error: FileError::Write,
    }));
    assert!(!leave_save_in_flight(&FilePhase::Idle));
}

#[test]
fn inline_save_feedback_announces_only_the_chosen_basename_and_retains_errors() {
    use pell_views::operations::FileError;
    use std::path::Path;

    let path = Path::new("destination").join("export.md");
    for kind in [FileKind::Save, FileKind::SaveAs] {
        assert_eq!(
            leave_save_feedback(&FilePhase::Working {
                kind,
                path: path.clone(),
            }),
            Some(("Saving… · export.md".into(), false)),
        );
    }
    assert_eq!(
        leave_save_feedback(&FilePhase::Failed {
            kind: FileKind::SaveAs,
            path: Some(path),
            error: FileError::Exists,
        }),
        Some((FileError::Exists.message().into(), true)),
    );
    assert!(leave_save_feedback(&FilePhase::Picking(FileKind::SaveAs)).is_none());
}

#[test]
fn long_escaped_save_feedback_preserves_the_accessible_value() {
    let basename = format!("{}\u{200B}-final.md", "survey".repeat(90));
    let phase = FilePhase::Working {
        kind: FileKind::SaveAs,
        path: basename.clone().into(),
    };
    let (value, failed) = leave_save_feedback(&phase).expect("saving feedback");
    let visible = filename::fit_middle(&value, "", 42., |text| text.chars().count() as f32);
    assert!(!failed);
    assert_eq!(
        value,
        format!("Saving… · \\!{}\\u{{200B}}-final.md", "survey".repeat(90))
    );
    assert!(visible.contains('…'));
    assert!(visible.starts_with(labels::SAVING));
    assert!(visible.ends_with("-final.md"));
}

#[test]
fn detail_paging_realigns_after_reaching_a_fractionally_snapped_end() {
    let end = px(89.75);
    assert_eq!(detail_offset(px(0.), -6., end), -end);
    assert_eq!(detail_offset(-end, 3., end), px(-36.));
    assert_eq!(detail_offset(px(-36.), 3., end), px(0.));
}

#[test]
fn wheel_accumulates_a_full_line_and_clears_outward_motion_at_an_edge() {
    let limit = px(36.);
    let (offset, remainder) = wheel_offset(px(0.), -10., limit);
    assert_eq!((offset, remainder), (px(0.), -10.));
    let (offset, remainder) = wheel_offset(offset, remainder - 10., limit);
    assert_eq!((offset, remainder), (px(-18.), -2.));
    assert_eq!(wheel_offset(offset, remainder - 30., limit), (px(-36.), 0.));
}
