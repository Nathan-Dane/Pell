mod whole_lines;

use super::{Gallery, Key, reveal_child, reveal_item, roomy_comparison};
use crate::{ButtonKind, Host, Palette, application, button, modal, modal::decision, surfaces};
use gpui::{
    Context, Div, FontWeight, HighlightStyle, PathBuilder, Pixels, Role, ScrollHandle, Stateful,
    StyledText, Window, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::appearance::{
    COMPACT_DIALOG_INSET, COMPACT_DIALOG_MAX_WIDTH, HighlightRecipe, HighlightTone, SurfaceRole,
};
use pell_views::patterns::{Action, Draft, DraftId, SAVE_LABELS, State, View};
use whole_lines::ScrollPaint;

const WINDOW_GUTTER: f32 = 14.;
const OBJECT_PAD: f32 = 12.;
const CARD_TITLE_LINE: f32 = 20.;
const DRAFT_SCROLL_MARGIN: f32 = 6.;
const ACTION_ICON_WIDTH: f32 = 14.;
const ACTION_ICON_GAP: f32 = 7.;

struct Card<'a, 'b> {
    host: &'a Host,
    gallery: &'a Gallery,
    view: &'a View,
    p: Palette,
    reveal: Option<Key>,
    width: Pixels,
    window: &'a Window,
    cx: &'a Context<'b, Host>,
}

impl Host {
    pub(crate) fn pattern_card(
        &mut self,
        view: View,
        p: Palette,
        reveal: Option<Key>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let gallery = self.patterns.as_mut().expect("gallery decision");
        let comparing = view.state.is_comparison();
        let wide = window.viewport_size().width >= px(541.);
        let roomy = roomy_comparison(window.viewport_size());
        let view = if comparing && roomy {
            gallery.comparison_view(true).expect("comparison")
        } else {
            view
        };
        if matches!(view.state, State::Comparison { save_failed: false })
            && gallery.comparison_roomy != roomy
        {
            gallery.comparison_roomy = roomy;
            gallery.serial += 1;
            gallery.last_focus = None;
            self.modal_press = None;
            if [Action::KeepOne, Action::UseDisk, Action::ReplaceDisk]
                .iter()
                .any(|&action| {
                    !view
                        .choices
                        .iter()
                        .any(|choice| choice.decision.id() == action)
                        && gallery
                            .handles
                            .get(&Key::Choice(action))
                            .is_some_and(|handle| handle.is_focused(window))
                })
            {
                let fallback = if roomy {
                    view.preferred_focus
                } else {
                    Action::KeepOne
                };
                window.focus(&gallery.handles[&Key::Choice(fallback)], cx);
            }
        }
        let gallery = self.patterns.as_ref().expect("gallery decision");
        let width = dialog_width(view.state);
        let viewport = window.viewport_size().width;
        let inset = if viewport <= px(COMPACT_DIALOG_MAX_WIDTH) {
            COMPACT_DIALOG_INSET
        } else {
            surfaces::recipe(p, SurfaceRole::Dialog).geometry.inset
        };
        let available = width.min(viewport - px(2. * WINDOW_GUTTER)) - px(2. * inset);
        let content = Card {
            host: self,
            gallery,
            view: &view,
            p,
            reveal,
            width: available,
            window,
            cx,
        };
        // The first projected choice is always the non-destructive exit, including
        // Back from comparison or confirmation and Cancel from discard confirmation.
        let escape = view.choices[0].decision.clone();
        let scroll = gallery.scroll.clone();
        let role = match view.state {
            State::Conflict
            | State::StaleComparison
            | State::SaveFailed
            | State::Missing
            | State::StaleCopy
            | State::ConfirmCopyReplacement
            | State::ConfirmDiscard(_)
            | State::ConfirmUseDisk { .. }
            | State::ConfirmReplaceDisk { .. } => Role::AlertDialog,
            _ => Role::Dialog,
        };
        let simulation_label = view.simulation_group_label();
        let shell = gallery
            .decision_layout
            .as_ref()
            .expect("launched decision")
            .shell("decision", p)
            .max_w(width)
            .when(simulation_label.is_some(), |shell| shell.min_h_0())
            .when(simulation_label.is_none(), |shell| {
                shell
                    .role(role)
                    .aria_label(view.title)
                    .when(!view.message.is_empty(), |shell| {
                        shell.aria_description(view.message)
                    })
                    .a11y_synthetic_children(|b| b.parent_node().set_modal())
            })
            .child(content.title())
            .children(content.body(comparing && wide))
            .children(content.simulations(false))
            .child(content.footer());
        let decision_group = if let Some(label) = simulation_label {
            div()
                .id("decision-group")
                .flex()
                .flex_col()
                .w_full()
                .max_w(width)
                .max_h_full()
                .min_h_0()
                .gap(px(8.))
                .role(role)
                .aria_label(view.title)
                .a11y_synthetic_children(|b| b.parent_node().set_modal())
                .child(shell)
                .child(content.simulation_group(label))
        } else {
            shell
        };
        // Replace the entire Controls tree so it has no pointer, tab or accessibility targets.
        application(("pattern", gallery.serial), p)
            .flex()
            .items_center()
            .justify_center()
            .relative()
            .p(px(WINDOW_GUTTER))
            .child(decision::scrim(p))
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        // The focused field owns Escape. A composing field
                        // leaves the key available to the native service.
                        if host.pattern_field_focused(window) {
                            return;
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            host.tab_navigation = true;
                            host.choose(&escape, window, cx);
                        }
                    } else if !host.pattern_field_focused(window)
                        && scroll_body(&scroll, &event.keystroke)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(decision_group)
    }
}

fn dialog_width(state: State) -> Pixels {
    px(match state {
        State::Recovery | State::Unreadable => 470.,
        State::Conflict | State::SaveFailed | State::Missing => 458.,
        State::Comparison { .. } | State::StaleComparison => 710.,
        _ => 418.,
    })
}

#[test]
fn gallery_shell_uses_the_study_widths() {
    assert_eq!(dialog_width(State::Recovery), px(470.));
    assert_eq!(dialog_width(State::Unreadable), px(470.));
    assert_eq!(dialog_width(State::Conflict), px(458.));
    assert_eq!(
        dialog_width(State::SaveFailed),
        dialog_width(State::Conflict)
    );
    assert_eq!(
        dialog_width(State::Comparison { save_failed: false }),
        px(710.),
    );
    assert_eq!(dialog_width(State::StaleComparison), px(710.));
    assert_eq!(
        dialog_width(State::CopyName {
            from_comparison: true
        }),
        px(418.),
    );
}

fn attention_mark(state: State, has_error: bool, p: Palette) -> (&'static str, u32) {
    use State::*;
    match state {
        Recovery | Empty if !has_error => ("\u{21b6}", p.accent),
        Restored(_) => ("\u{21b6}", p.accent),
        Comparison { .. } => ("\u{21c4}", p.accent),
        CopyName { .. } | SavingCopy | KeptBoth | KeptDisk | KeptEdits => ("\u{25a4}", p.accent),
        SavedCopy | LeaveCompleted(_) => ("\u{2713}", p.accent),
        ConfirmDiscard(_)
        | ConfirmUseDisk { .. }
        | ConfirmReplaceDisk { .. }
        | ConfirmCopyReplacement
        | SaveFailed
        | Missing
        | StaleCopy
        | StaleComparison
        | ModifiedAfterSave
        | ReviewNewerEdits(_) => ("!", p.danger),
        _ => ("!", p.quiet),
    }
}

#[test]
fn gallery_file_states_use_semantic_marks_in_both_schemes() {
    use pell_design::appearance::ColorScheme;
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let p = Palette::for_scheme(scheme);
        assert_eq!(
            attention_mark(State::SavedCopy, false, p),
            ("\u{2713}", p.accent)
        );
        for state in [
            State::SaveFailed,
            State::Missing,
            State::StaleCopy,
            State::StaleComparison,
            State::ModifiedAfterSave,
        ] {
            assert_eq!(attention_mark(state, false, p), ("!", p.danger));
        }
    }
}

impl Card<'_, '_> {
    fn title(&self) -> Div {
        let (symbol, ink) = attention_mark(self.view.state, self.view.error.is_some(), self.p);
        decision::attention_heading(
            self.p,
            self.view.title,
            self.view.heading_summary(),
            self.view
                .file_name
                .filter(|_| self.view.state.is_comparison()),
            div()
                .text_size(px(24.))
                .text_color(rgb(ink))
                .child(gpui::Text::new_inaccessible(symbol.into())),
        )
    }

    fn body(&self, side_by_side: bool) -> Option<Div> {
        let list = self.view.is_recovery_list();
        let versions = !self.view.versions.is_empty();
        let mut elements = Vec::new();
        if let Some(name) = self.view.destination.clone().or_else(|| {
            self.view
                .file_name
                .filter(|_| !self.view.state.is_comparison())
                .map(str::to_owned)
        }) {
            elements.push(
                self.object_card()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(gpui::text!(id = "affected-file", name))
                    .into_any_element(),
            );
        }
        if let Some(action) = self.view.pending_action {
            elements.push(
                div()
                    .flex_none()
                    .text_color(rgb(self.p.quiet))
                    .child(pending_action_line(
                        action,
                        self.view.state == State::SavingCopy && self.gallery.announce,
                    ))
                    .into_any_element(),
            );
        }
        if let Some(result) = &self.view.save_result {
            elements.push(
                div()
                    .flex_none()
                    .text_size(px(pell_design::LABEL_SIZE))
                    .text_color(rgb(self.p.quiet))
                    .child(feedback_line(
                        result.clone(),
                        result.clone(),
                        self.gallery.announce,
                    ))
                    .into_any_element(),
            );
        }
        if let Some(field) = &self.gallery.copy_name {
            let label = self.view.copy_name_label;
            let face = crate::field::TextField::element(
                field,
                "proposed-copy-name",
                label,
                self.p,
                self.host.tab_navigation,
                self.cx,
            );
            let mut field_row = div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(4.))
                .child(gpui::Text::new_inaccessible(label.into()));
            field_row = field_row.child(face);
            if self.reveal == Some(Key::CopyName) {
                field_row = reveal_child(field_row, 1, &self.gallery.scroll);
            }
            field_row = field_row.child(
                div()
                    .min_h(px(18.))
                    .line_height(px(18.))
                    .text_size(px(pell_design::LABEL_SIZE))
                    .text_color(rgb(self.p.danger))
                    .when_some(self.gallery.copy_name_error, |line, error| {
                        line.child(failure_line(error, true))
                    }),
            );
            elements.push(field_row.into_any_element());
        }
        if versions {
            elements.push(self.versions(side_by_side).into_any_element());
        }
        if let Some((title, message)) = self.view.comparison_resolution() {
            elements.push(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(gpui::text!(id = "resolution-title", title)),
                    )
                    .child(
                        div()
                            .text_size(px(pell_design::LABEL_SIZE))
                            .text_color(rgb(self.p.quiet))
                            .child(gpui::text!(id = "resolution-summary", message)),
                    )
                    .child(self.body_actions(None))
                    .into_any_element(),
            );
        }
        let recovery = list || self.view.state == State::Empty;
        if !recovery && self.view.error.is_some() {
            elements.push(
                div()
                    .flex_none()
                    // Preserve vertical positions when the retry label and failure appear.
                    .min_h(px(38.))
                    .line_height(px(18.))
                    .text_size(px(pell_design::LABEL_SIZE))
                    .text_color(rgb(self.p.danger))
                    .when_some(self.view.error, |el, error| {
                        el.child(feedback_line(
                            self.view.error_summary().unwrap_or(error),
                            error,
                            self.gallery.announce,
                        ))
                    })
                    .into_any_element(),
            );
        }
        if self
            .view
            .choices
            .iter()
            .any(|choice| file_state_body_action(choice.decision.id()))
        {
            elements.push(self.body_actions(None).into_any_element());
        }
        let draft_start = elements.len();
        for draft in &self.view.drafts {
            let card = self.draft(draft);
            elements.push(if list {
                ScrollPaint::card(
                    card.child(self.body_actions(Some(draft.id))),
                    px(OBJECT_PAD + CARD_TITLE_LINE),
                )
                .into_any_element()
            } else {
                card.into_any_element()
            });
        }
        let status = self.status(recovery);
        if elements.is_empty() {
            return status;
        }
        let mut contents = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(list, |items| items.py(px(DRAFT_SCROLL_MARGIN)))
            .children(elements);
        if list
            && let Some(Key::Choice(action)) = self.reveal
            && let Some(draft) = draft_action(action)
            && let Some(index) = self.view.drafts.iter().position(|item| item.id == draft)
        {
            contents = reveal_item(
                contents,
                draft_start + index,
                &self.gallery.scroll,
                px(DRAFT_SCROLL_MARGIN),
            );
        }
        let scroll = self.gallery.scroll.clone();
        let continuation = scroll_edges(&scroll);
        let hint = self.view.scroll_hint(continuation.0, continuation.1);
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .min_h_0()
                .children(status)
                .child(
                    div()
                        .on_children_prepainted(move |_, window, _| {
                            if scroll_edges(&scroll) != continuation {
                                window.request_animation_frame();
                            }
                        })
                        .id("decision-content")
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.gallery.scroll)
                        .child(contents),
                )
                // Reserve the cue's height before measuring the collections.
                .when(
                    (list && !self.view.drafts.is_empty()) || versions || hint.is_some(),
                    |body| {
                        body.child(
                            div()
                                .flex_none()
                                .h(px(18.))
                                .line_height(px(18.))
                                .text_size(px(pell_design::LABEL_SIZE))
                                .text_color(rgb(self.p.quiet))
                                .when_some(hint, |cue, hint| {
                                    cue.child(gpui::text!(id = "content-continuation", hint))
                                }),
                        )
                    },
                ),
        )
    }

    fn status(&self, recovery: bool) -> Option<Div> {
        let text = if recovery {
            self.view.error.or(self.view.notice)
        } else {
            self.view.notice
        }?;
        let retry = self
            .view
            .choices
            .iter()
            .enumerate()
            .find(|(_, choice)| choice.decision.id() == Action::RetryRead)
            .map(|(slot, choice)| self.action(slot, choice, self.width, false));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .line_height(px(18.))
                .text_size(px(pell_design::LABEL_SIZE))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(if self.view.error.is_some() {
                            self.p.danger
                        } else {
                            self.p.quiet
                        }))
                        .child(failure_line(text, self.gallery.announce)),
                )
                .children(retry),
        )
    }

    fn object_card(&self) -> Div {
        surfaces::paint(div(), surfaces::recipe(self.p, SurfaceRole::Card)).p(px(OBJECT_PAD))
    }

    fn versions(&self, wide: bool) -> Div {
        let comparing = self.view.state.is_comparison();
        div()
            .flex()
            .when(!wide, |versions| versions.flex_col())
            .gap(px(8.))
            .children(
                self.view
                    .versions
                    .iter()
                    .enumerate()
                    .map(|(index, version)| {
                        let tone = if index == 0 {
                            HighlightTone::Warm
                        } else {
                            HighlightTone::Cool
                        };
                        let highlight = version_highlight(self.p.theme.highlight(tone));
                        let text = div().line_height(px(21.)).child(ScrollPaint::whole_lines(
                            StyledText::new(version.text).with_highlights(
                                version
                                    .changed
                                    .iter()
                                    .filter(|_| comparing)
                                    .cloned()
                                    .map(|range| (range, highlight)),
                            ),
                        ));
                        self.object_card()
                            .id(("version", index))
                            .role(Role::Group)
                            .aria_label(version.accessible_name())
                            .when(comparing, |card| {
                                card.aria_description(version.accessible_changes())
                            })
                            .min_w_0()
                            .when(wide, |card| card.flex_1())
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_height(px(CARD_TITLE_LINE))
                                    .child(ScrollPaint::whole_lines(gpui::Text::new_inaccessible(
                                        version.label.as_ref().to_owned().into(),
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(px(pell_design::LABEL_SIZE))
                                    .line_height(px(18.))
                                    .text_color(rgb(self.p.quiet))
                                    .child(ScrollPaint::whole_lines(gpui::Text::new_inaccessible(
                                        version.detail.into(),
                                    ))),
                            )
                            .child(text)
                    }),
            )
    }

    fn draft(&self, draft: &Draft) -> Div {
        self.object_card()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(CARD_TITLE_LINE))
                    .child(ScrollPaint::whole_lines(gpui::text!(
                        id = ("name", draft.id as usize),
                        draft.name
                    ))),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(pell_design::LABEL_SIZE))
                    .line_height(px(18.))
                    .text_color(rgb(self.p.quiet))
                    .child(ScrollPaint::whole_lines(gpui::text!(
                        id = ("metadata", draft.id as usize),
                        format!("{} · {}", draft.origin, draft.modified)
                    ))),
            )
    }

    fn label_width(&self, label: &'static str) -> Pixels {
        let mut style = self.window.text_style();
        style.font_weight = FontWeight::SEMIBOLD;
        let run = style.to_run(label.len());
        self.window
            .text_system()
            .shape_line(label.into(), px(pell_design::LABEL_SIZE), &[run], None)
            .width
            .ceil()
    }

    fn simulation_group(&self, label: &'static str) -> Stateful<Div> {
        self.object_card()
            .id("gallery-simulation")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .role(Role::Group)
            .aria_label(label)
            .child(
                div()
                    .text_size(px(pell_design::LABEL_SIZE))
                    .text_color(rgb(self.p.quiet))
                    .child(gpui::Text::new_inaccessible(label.into())),
            )
            .children(self.simulations(true))
    }

    fn simulations(&self, outside_card: bool) -> Option<Div> {
        let mut actions = self
            .view
            .choices
            .iter()
            .enumerate()
            .filter(|(_, choice)| {
                let action = choice.decision.id();
                gallery_simulation(action) && save_simulation(action) == outside_card
            })
            .peekable();
        actions.peek()?;
        Some(
            div().flex().flex_none().flex_wrap().gap(px(7.)).children(
                actions.map(|(slot, choice)| self.action(slot, choice, self.width, false)),
            ),
        )
    }

    fn footer(&self) -> Div {
        let mut actions = self.view.choices.iter().enumerate().filter(|(_, c)| {
            let action = c.decision.id();
            action != Action::RetryRead
                && draft_action(action).is_none()
                && !self.is_comparison_resolution(action)
                && !file_state_body_action(action)
                && !gallery_simulation(action)
        });
        let (slot, exit) = actions.next().expect("safe exit");
        decision::footer(
            self.action(slot, exit, self.width, false),
            actions.flat_map(|(slot, choice)| {
                let keep_both = self
                    .keep_both_hint()
                    .filter(|_| choice.decision.id() == Action::SaveAs)
                    .map(|hint| {
                        div()
                            .id("keep-both")
                            .flex_none()
                            .self_center()
                            .text_size(px(pell_design::LABEL_SIZE))
                            .text_color(rgb(self.p.quiet))
                            .child(gpui::Text::new_inaccessible(hint.into()))
                    });
                [
                    keep_both,
                    Some(self.action(slot, choice, self.width, false)),
                ]
                .into_iter()
                .flatten()
            }),
        )
    }

    fn keep_both_hint(&self) -> Option<&'static str> {
        self.view
            .keep_both_hint()
            .filter(|_| self.window.viewport_size().width >= px(541.))
    }

    fn is_comparison_resolution(&self, action: Action) -> bool {
        matches!(self.view.state, State::Comparison { .. })
            && matches!(action, Action::UseDisk | Action::ReplaceDisk)
    }

    fn body_actions(&self, draft: Option<DraftId>) -> Div {
        let available = self.width - px(if draft.is_some() { 2. * OBJECT_PAD } else { 0. });
        let mut row = div().flex().flex_none().flex_wrap().gap(px(7.));
        if draft.is_some() {
            row = row.justify_between();
        }
        for (index, (slot, choice)) in self
            .view
            .choices
            .iter()
            .enumerate()
            .filter(|(_, c)| match draft {
                Some(id) => draft_action(c.decision.id()) == Some(id),
                None => {
                    self.is_comparison_resolution(c.decision.id())
                        || file_state_body_action(c.decision.id())
                }
            })
            .enumerate()
        {
            row = row.child(self.action(slot, choice, available, draft.is_some()));
            if draft.is_none() && self.reveal == Some(Key::Choice(choice.decision.id())) {
                row = reveal_child(row, index, &self.gallery.scroll);
            }
        }
        row
    }

    fn action(
        &self,
        slot: usize,
        choice: &pell_views::patterns::Choice,
        available: Pixels,
        inline: bool,
    ) -> Stateful<Div> {
        let action = choice.decision.id();
        let key = Key::Choice(action);
        let decision = choice.decision.clone();
        let focus = &self.gallery.handles[&key];
        let kind = choice_kind(action);
        let padding = if inline { crate::BUTTON_PADDING } else { 12. };
        let face = crate::controls::keyboard_cue(
            button(false, self.cx, self.p, ("choice", slot), choice.label, kind),
            self.host.tab_navigation,
            self.p,
            kind,
            focus,
        )
        .flex_none()
        .max_w(available)
        .px(px(padding))
        .gap(px(ACTION_ICON_GAP))
        .when(kind == ButtonKind::Affirmative, |face| {
            face.min_w(px(88.)).font_weight(FontWeight::SEMIBOLD)
        })
        .when(
            matches!(kind, ButtonKind::Discard | ButtonKind::InlineAffirmative),
            |face| face.font_weight(FontWeight::SEMIBOLD),
        )
        .when(action == Action::SaveAs, |face| {
            let label = SAVE_LABELS
                .into_iter()
                .map(|label| self.label_width(label))
                .max()
                .expect("save labels");
            face.min_w(
                (label + px(2. * (padding + 2.) + ACTION_ICON_WIDTH + ACTION_ICON_GAP))
                    .max(px(88.)),
            )
        })
        .when_some(ActionIcon::for_action(action), |face, icon| {
            face.child(action_icon(icon))
        })
        .aria_label(choice.accessible_name.clone())
        .when_some(
            self.keep_both_hint().filter(|_| action == Action::SaveAs),
            |face, hint| face.aria_description(hint),
        )
        .child(choice.label);
        self.host.pattern_action(
            face,
            modal::Target::Gallery(self.gallery.serial, key),
            focus,
            self.cx,
            move |host, window, cx| host.choose(&decision, window, cx),
        )
    }
}

fn file_state_body_action(action: Action) -> bool {
    matches!(action, Action::AlternateLocation | Action::SimulateEdit)
}

fn gallery_simulation(action: Action) -> bool {
    matches!(
        action,
        Action::SimulateCheckpoint | Action::SimulateDiskChange | Action::ToggleStagedSaves
    ) || save_simulation(action)
}

fn save_simulation(action: Action) -> bool {
    matches!(action, Action::AdvanceEdit | Action::FinishSave)
}

fn draft_action(action: Action) -> Option<DraftId> {
    match action {
        Action::RestoreCopy(id) | Action::RequestDiscard(id) => Some(id),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActionIcon {
    Restore,
    Trash,
    Copy,
}

impl ActionIcon {
    fn for_action(action: Action) -> Option<Self> {
        match action {
            Action::RestoreCopy(_) => Some(Self::Restore),
            Action::RequestDiscard(_)
            | Action::ConfirmDiscard(_)
            | Action::ConfirmUseDisk
            | Action::ConfirmReplaceDisk
            | Action::ConfirmCopyReplacement => Some(Self::Trash),
            Action::SaveAs => Some(Self::Copy),
            _ => None,
        }
    }
}

fn action_icon(icon: ActionIcon) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let at = |x, y| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(1.25));
            match icon {
                ActionIcon::Restore => {
                    path.move_to(at(5., 3.));
                    path.line_to(at(2., 6.));
                    path.line_to(at(5., 9.));
                    path.move_to(at(2., 6.));
                    path.line_to(at(8.5, 6.));
                    path.curve_to(at(11.5, 11.5), at(12., 6.));
                }
                ActionIcon::Trash => {
                    path.move_to(at(2., 4.));
                    path.line_to(at(12., 4.));
                    path.move_to(at(5., 4.));
                    path.line_to(at(5., 2.25));
                    path.line_to(at(9., 2.25));
                    path.line_to(at(9., 4.));
                    path.move_to(at(3.5, 4.));
                    path.line_to(at(4., 12.));
                    path.line_to(at(10., 12.));
                    path.line_to(at(10.5, 4.));
                }
                ActionIcon::Copy => {
                    path.move_to(at(6., 5.));
                    path.line_to(at(6., 1.5));
                    path.line_to(at(10., 1.5));
                    path.line_to(at(12.5, 4.));
                    path.line_to(at(12.5, 9.));
                    path.line_to(at(10., 9.));
                    path.move_to(at(2., 5.));
                    path.line_to(at(6.5, 5.));
                    path.line_to(at(9.5, 8.));
                    path.line_to(at(9.5, 12.5));
                    path.line_to(at(2., 12.5));
                    path.close();
                    path.move_to(at(6.5, 5.));
                    path.line_to(at(6.5, 8.));
                    path.line_to(at(9.5, 8.));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .size(px(ACTION_ICON_WIDTH))
    .flex_none()
}

fn scroll_edges(scroll: &ScrollHandle) -> (bool, bool) {
    let offset = scroll.offset().y;
    (offset < -px(1.), scroll.max_offset().y + offset > px(1.))
}

fn version_highlight(recipe: HighlightRecipe) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(surfaces::color(recipe.background)),
        color: Some(surfaces::color(recipe.foreground)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

fn scroll_body(scroll: &ScrollHandle, key: &gpui::Keystroke) -> bool {
    if scroll.max_offset().y <= px(1.) {
        return false;
    }
    let mods = key.modifiers;
    if mods.alt || mods.control || mods.platform || mods.shift {
        return false;
    }
    let mut offset = scroll.offset();
    let page = scroll.bounds().size.height;
    let end = -scroll.max_offset().y;
    offset.y = match key.key.as_str() {
        "up" => offset.y + px(21.),
        "down" => offset.y - px(21.),
        "pageup" => offset.y + page,
        "pagedown" => offset.y - page,
        "home" => px(0.),
        "end" => end,
        _ => return false,
    }
    .clamp(end, px(0.));
    scroll.set_offset(offset);
    true
}

fn choice_kind(action: Action) -> ButtonKind {
    match action {
        Action::SaveAs | Action::SaveCopy | Action::ContinueLeave => ButtonKind::Affirmative,
        Action::RestoreCopy(_) => ButtonKind::InlineAffirmative,
        Action::RequestDiscard(_) => ButtonKind::Quiet,
        Action::ConfirmDiscard(_)
        | Action::ConfirmUseDisk
        | Action::ConfirmReplaceDisk
        | Action::ConfirmCopyReplacement => ButtonKind::Discard,
        Action::Cancel
        | Action::Compare
        | Action::RefreshComparison
        | Action::SimulateCheckpoint
        | Action::SimulateDiskChange
        | Action::SimulateEdit
        | Action::ToggleStagedSaves
        | Action::AdvanceEdit
        | Action::FinishSave
        | Action::Back
        | Action::KeepOne
        | Action::UseDisk
        | Action::ReplaceDisk
        | Action::Close
        | Action::RetryRead
        | Action::RetryCheckpoint
        | Action::RequestLeave(_)
        | Action::AlternateLocation
        | Action::Done => ButtonKind::Normal,
    }
}

#[test]
fn gallery_copy_actions_keep_their_intent_across_save_retry() {
    use pell_views::patterns::{Example, Sample};

    let failed = Example::new(Sample::SaveFailed)
        .view()
        .expect("save failure");
    let save = failed
        .choices
        .iter()
        .find(|choice| choice.decision.id() == Action::SaveAs)
        .expect("retry save");
    assert_eq!(choice_kind(save.decision.id()), ButtonKind::Affirmative);
    assert_eq!(
        choice_kind(Action::RestoreCopy(DraftId::Harbor)),
        ButtonKind::InlineAffirmative
    );
    assert_eq!(
        choice_kind(Action::ConfirmDiscard(DraftId::Harbor)),
        ButtonKind::Discard
    );
    assert_eq!(
        choice_kind(Action::RequestDiscard(DraftId::Harbor)),
        ButtonKind::Quiet
    );
    assert_eq!(choice_kind(Action::Cancel), ButtonKind::Normal);
    assert_eq!(choice_kind(Action::SaveCopy), ButtonKind::Affirmative);
    assert_eq!(choice_kind(Action::SimulateEdit), ButtonKind::Normal);
    assert_eq!(choice_kind(Action::AlternateLocation), ButtonKind::Normal);
    for action in [Action::UseDisk, Action::ReplaceDisk, Action::Back] {
        assert_eq!(choice_kind(action), ButtonKind::Normal);
    }
    for action in [Action::ConfirmUseDisk, Action::ConfirmReplaceDisk] {
        assert_eq!(choice_kind(action), ButtonKind::Discard);
        assert_eq!(ActionIcon::for_action(action), Some(ActionIcon::Trash));
    }
    assert_eq!(
        ActionIcon::for_action(Action::SaveAs),
        Some(ActionIcon::Copy)
    );
}

fn failure_line(error: &'static str, announce: bool) -> Stateful<Div> {
    feedback_line(error, error, announce)
}

fn pending_action_line(action: &'static str, announce: bool) -> Stateful<Div> {
    if announce {
        feedback_line(action, action, true)
    } else {
        div()
            .id("pending-action")
            .child(gpui::text!(id = "label", action))
    }
}

fn feedback_line(
    text: impl Into<gpui::SharedString>,
    detail: impl Into<gpui::SharedString>,
    announce: bool,
) -> Stateful<Div> {
    let line = div().id("failure");
    let text = text.into();
    if announce {
        let detail = detail.into();
        line.role(Role::Status)
            .aria_label(detail.clone())
            .aria_value(detail)
            .a11y_synthetic_children(|b| {
                b.parent_node().set_live(gpui::accesskit::Live::Polite);
            })
            .child(gpui::Text::new_inaccessible(text))
    } else {
        line.child(gpui::text!(id = "error", text))
    }
}

#[test]
fn gallery_paused_label_is_the_status_and_next_is_plain_text() {
    use gpui::{Element, accesskit::Node};

    let paused = "Newer edits pending · Close paused";
    let line = pending_action_line(paused, true);
    assert_eq!(line.a11y_role(), Some(Role::Status));
    let mut status = Node::new(Role::Status);
    line.write_a11y_info(&mut status);
    assert_eq!(status.label(), Some(paused));
    assert_eq!(status.value(), Some(paused));
    assert_eq!(pending_action_line("Next · Close", false).a11y_role(), None);
}

#[test]
fn gallery_failure_status_only_when_announcing() {
    use gpui::{Element, accesskit::Node};
    use pell_views::patterns::{Example, Sample};

    for sample in [Sample::SaveFailed, Sample::Unreadable, Sample::Recovery] {
        let error = Example::new(sample)
            .view()
            .and_then(|view| view.error)
            .expect("failure");

        let announcing = failure_line(error, true);
        assert_eq!(announcing.a11y_role(), Some(Role::Status));
        let mut status = Node::new(Role::Status);
        announcing.write_a11y_info(&mut status);
        assert_eq!(status.label(), Some(error));
        assert_eq!(status.value(), Some(error));

        let ordinary = failure_line(error, false);
        assert_eq!(ordinary.a11y_role(), None);
    }
}
