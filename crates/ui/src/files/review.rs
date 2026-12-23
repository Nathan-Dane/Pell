//! Native decision and comparison for a checked save.
use super::{FileCommand, FileMenu, Host, Palette, Panel, controls, modal, reading_offset, text};
use crate::{
    ButtonKind, button,
    icon::{Icon, IconSize, icon, text_lead},
    modal::decision,
    surfaces,
};
use gpui::{
    Context, Div, FontWeight, KeyDownEvent, Role, Stateful, Window, div, point, prelude::*, px, rgb,
};
use pell_design::appearance::SurfaceRole;
use pell_views::{presentation::CloseRequest, tool::Tool};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Cancel,
    SaveAs,
    Replace,
}

fn actions(can_replace: bool) -> impl Iterator<Item = Action> {
    [Action::Cancel, Action::SaveAs]
        .into_iter()
        .chain(can_replace.then_some(Action::Replace))
}

impl Action {
    fn focus(self, panel: &Panel) -> &gpui::FocusHandle {
        match self {
            Self::Cancel => &panel.back,
            Self::SaveAs => &panel.actions[FileCommand::SaveAs.index()],
            Self::Replace => &panel.actions[FileCommand::Save.index()],
        }
    }

    /// Cancel is a plain answer without an icon.
    fn tool(self) -> Option<Tool> {
        match self {
            Self::Cancel => None,
            Self::SaveAs => Some(Tool::SaveAs),
            Self::Replace => Some(Tool::ReplaceFile),
        }
    }

    fn face(self) -> (&'static str, &'static str, ButtonKind) {
        match self {
            Self::Cancel => ("cancel-review", CloseRequest::CANCEL, ButtonKind::Quiet),
            Self::SaveAs => (
                "save-review-copy",
                FileCommand::SaveAs.label(),
                ButtonKind::Affirmative,
            ),
            Self::Replace => (
                "replace-reviewed-file",
                Tool::ReplaceFile.label(),
                ButtonKind::Discard,
            ),
        }
    }
}

impl Host {
    pub(super) fn focus_file_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.press = None;
        self.modal_press = None;
        self.end_input(window, cx);
        if self.panel.is_none() {
            self.mount_panel(FileMenu::File, window, cx);
        }
        let panel = self.panel.as_mut().expect("active review");
        // The comparison replaces File details and must not lead back to it.
        panel.showing_destination = false;
        panel.scroll.set_offset(Default::default());
        self.tab_navigation = true;
        window.focus(&panel.back, cx);
        cx.notify();
    }

    pub(crate) fn file_review_focus(&self) -> Option<&gpui::FocusHandle> {
        self.file_lifecycle.review()?;
        Some(&self.panel.as_ref()?.back)
    }

    pub(crate) fn save_review(
        &self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let review = self.file_lifecycle.review()?;
        let panel = self.panel.as_ref()?;
        let generation = self.file_lifecycle.generation();
        let can_replace = review.can_replace();
        let path = CloseRequest::native_label(review.path().as_os_str());
        let title = if can_replace {
            text::REPLACE_TITLE
        } else if review.is_missing() {
            text::DISK_MISSING
        } else {
            text::COMPARE
        };
        let summary = if can_replace {
            text::REPLACE_MESSAGE
        } else if review.is_missing() {
            text::MISSING
        } else {
            text::CONFLICT
        };
        let summary = match self.file_lifecycle.phase() {
            super::FilePhase::Failed {
                error:
                    error @ (super::FileError::Busy
                    | super::FileError::Unavailable
                    | super::FileError::Stale),
                ..
            } => format!("{} {summary}", error.message()),
            _ => match self.hold_feedback() {
                Some(held) => format!("{held} {summary}"),
                None => summary.to_owned(),
            },
        };
        let cancel = self.save_review_button(p, panel, Action::Cancel, cx);
        let footer = decision::footer(
            cancel,
            actions(can_replace)
                .skip(1)
                .map(|action| self.save_review_button(p, panel, action, cx)),
        );
        let side_by_side = window.viewport_size().width >= px(630.);
        let versions = div()
            .flex()
            .gap_2()
            .when(!side_by_side, |row| row.flex_col())
            .child(version(
                p,
                "disk-version",
                Icon::Disk,
                text::DISK_VERSION,
                review.disk().unwrap_or(if review.is_missing() {
                    text::NOT_ON_DISK
                } else {
                    text::DISK_UNAVAILABLE
                }),
                side_by_side,
            ))
            .child(version(
                p,
                "proposed-version",
                Icon::Edit,
                text::PROPOSED_VERSION,
                review.proposed(),
                side_by_side,
            ));
        let card = decision::DecisionLayout::new(window)
            .shell("save-review-card", p)
            .when(side_by_side, |card| card.max_w(px(710.)))
            .occlude()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .child(if can_replace {
                        icon(Icon::Warning, IconSize::Large, p.theme.warning().rgb)
                    } else {
                        icon(Tool::Compare.icon(), IconSize::Large, p.accent)
                    })
                    .child(
                        crate::heading(title)
                            .text_size(px(19.))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                div()
                    .relative()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("save-review-report")
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&panel.scroll)
                            .pr_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .whitespace_normal()
                                    .child(gpui::Text::new_inaccessible(summary.clone().into()))
                                    .child(gpui::text!(id = "review-destination", path))
                                    .child(versions),
                            ),
                    )
                    .child(super::scroll_cue(p, &panel.scroll)),
            )
            .child(footer);
        Some(
            div()
                .id(("save-review", generation))
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .p(px(decision::CLIENT_MARGIN))
                .text_color(rgb(p.ink))
                .text_size(px(pell_design::BODY_SIZE))
                .track_focus(&panel.focus)
                .role(Role::AlertDialog)
                .aria_label(title)
                .aria_description(summary)
                .aria_keyshortcuts("Escape ArrowUp ArrowDown PageUp PageDown Home End")
                .a11y_synthetic_children(|b| b.parent_node().set_modal())
                .capture_key_down(cx.listener(move |host, event, window, cx| {
                    if host.file_lifecycle.generation() == generation {
                        host.review_key(event, window, cx);
                    }
                }))
                .child(decision::scrim(p))
                .child(card),
        )
    }

    fn save_review_button(
        &self,
        p: Palette,
        panel: &Panel,
        action: Action,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let (id, label, kind) = action.face();
        let focus = action.focus(panel);
        let control = controls::keyboard_cue(
            button(false, cx, p, id, label, kind),
            self.tab_navigation,
            p,
            kind,
            focus,
        )
        .px_3()
        .when(action == Action::SaveAs, |control| {
            control.aria_keyshortcuts(FileCommand::SaveAs.accessible_shortcuts())
        })
        .children(action.tool().map(|tool| text_lead(tool.icon())))
        .child(gpui::Text::new_inaccessible(label.into()));
        self.file_menu_action(
            control,
            FileMenu::File,
            id,
            focus,
            cx,
            move |host, window, cx| {
                host.review_action(action, window, cx);
            },
        )
    }

    fn review_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.file_lifecycle.review() else {
            return;
        };
        match action {
            Action::Cancel => self.cancel_panel(window, cx),
            Action::SaveAs => self.pick_file(true, window, cx),
            Action::Replace if review.can_replace() => {
                if self.hold_file_work(cx) {
                    return;
                }
                let Some(files) = self.files else { return };
                let source = self.sessions.file_source();
                if let Some(job) = self.file_lifecycle.confirm_replace(source) {
                    if self.dialog.is_some() {
                        self.panel = None;
                        self.focus_leave_save(window, cx);
                    } else {
                        self.restore_file_invoker(window, cx);
                    }
                    self.spawn_file(job, files, window, cx);
                } else {
                    self.focus_file_review(window, cx);
                }
            }
            Action::Replace => {}
        }
    }

    fn review_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.file_lifecycle.review() else {
            return;
        };
        let Some(panel) = &self.panel else { return };
        let key = &event.keystroke;
        if !crate::repeated_activation(event) {
            self.modal_press = None;
        }
        if let Some(escape) = modal::Escape::from_event(event) {
            if escape == modal::Escape::Fresh {
                self.cancel_panel(window, cx);
            }
        } else if crate::is_traversal(key) {
            let handles: Vec<_> = actions(review.can_replace())
                .map(|action| action.focus(panel))
                .collect();
            let current = handles.iter().position(|f| f.is_focused(window));
            let navigation = if key.modifiers.shift {
                super::MenuNavigation::Backward
            } else {
                super::MenuNavigation::Forward
            };
            if let Some(next) = navigation.index(current, handles.len()) {
                window.focus(handles[next], cx);
            }
            self.tab_navigation = true;
            cx.notify();
        } else if !key.modifiers.modified() {
            let scroll = &panel.scroll;
            let limit = scroll.max_offset().y;
            let offset = scroll.offset().y;
            let next = match key.key.as_str() {
                "up" => Some((offset + px(18.)).min(px(0.))),
                "down" => Some((offset - px(18.)).max(-limit)),
                _ => reading_offset(&key.key, offset, scroll.bounds().size.height, limit),
            };
            let Some(y) = next else { return };
            scroll.set_offset(point(px(0.), y));
            cx.notify();
        } else {
            let Some(command) = crate::new_note::file_shortcut(event) else {
                return;
            };
            if command == FileCommand::SaveAs && !event.is_held {
                self.review_action(Action::SaveAs, window, cx);
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

fn version(
    p: Palette,
    id: &'static str,
    mark: Icon,
    label: &'static str,
    value: &str,
    side_by_side: bool,
) -> Stateful<Div> {
    let mut accessible = gpui::accesskit::Node::new(Role::Label);
    accessible.set_value(value);
    surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Card))
        .id(id)
        .p_2()
        .when(side_by_side, |card| card.flex_1().min_w_0())
        .role(Role::Group)
        .aria_label(label)
        .a11y_synthetic_children(move |builder| {
            let id = builder.synthetic_node_id(0);
            builder.push_child(id, accessible.clone());
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(rgb(p.quiet))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text_lead(mark))
                .child(gpui::Text::new_inaccessible(label.into())),
        )
        .child(
            div()
                .font_family("monospace")
                .child(gpui::Text::new_inaccessible(value.to_owned().into())),
        )
}

#[test]
fn cancel_is_first_and_conflict_has_no_replace_action() {
    assert_eq!(
        actions(false).collect::<Vec<_>>(),
        [Action::Cancel, Action::SaveAs]
    );
    assert_eq!(
        actions(true).collect::<Vec<_>>(),
        [Action::Cancel, Action::SaveAs, Action::Replace]
    );
}
