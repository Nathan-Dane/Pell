use super::{Gallery, Key, reveal_child, roomy_comparison};
use crate::{
    BUTTON_PADDING, ButtonKind, Host, Palette, application, button, heading, modal, surfaces,
};
use gpui::{
    Context, Div, FontWeight, HighlightStyle, Pixels, Role, ScrollHandle, Stateful, StyledText,
    Window, div, prelude::*, px, rgb,
};
use pell_design::appearance::{HighlightRecipe, HighlightTone, SurfaceRole};
use pell_views::patterns::{Action, Draft, DraftId, SAVE_LABELS, State, View};

const PAD: f32 = 16.;
const GAP: f32 = 12.;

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
        let comparing = matches!(view.state, State::Comparison { .. });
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
        let has_versions = !view.versions.is_empty();
        let width = px(if comparing && wide { 640. } else { 400. })
            .min(window.viewport_size().width - px(2. * PAD));
        let content = Card {
            host: self,
            gallery,
            view: &view,
            p,
            reveal: reveal.filter(|_| !has_versions),
            width: width - px(2. * PAD),
            window,
            cx,
        };
        // The first projected choice is always the non-destructive exit, including
        // Back from comparison or confirmation and Cancel from discard confirmation.
        let escape = view.choices[0].decision.clone();
        let preview_scroll = has_versions.then(|| gallery.scroll.clone());
        let more = has_versions && more_versions_below(&gallery.scroll);
        let role = match view.state {
            State::Conflict
            | State::SaveFailed
            | State::ConfirmDiscard(_)
            | State::ConfirmUseDisk { .. }
            | State::ConfirmReplaceDisk { .. } => Role::AlertDialog,
            _ => Role::Dialog,
        };
        // Replace the entire Controls tree so it has no pointer, tab or accessibility targets.
        application(("pattern", gallery.serial), p)
            .flex()
            .items_center()
            .justify_center()
            .pt(px(52.))
            .pb(px(PAD))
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
                    } else if preview_scroll
                        .as_ref()
                        .is_some_and(|scroll| scroll_versions(scroll, &event.keystroke))
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(
                modal::decision_card("decision", p)
                    .when(has_versions, |card| card.overflow_hidden())
                    .when(!has_versions, |card| card.track_scroll(&gallery.scroll))
                    .role(role)
                    .aria_label(view.title)
                    .aria_description(view.message)
                    .a11y_synthetic_children(|b| b.parent_node().set_modal())
                    .w(width)
                    .max_h_full()
                    .p(px(PAD))
                    .gap(px(GAP))
                    .child(
                        heading(view.title)
                            .flex_none()
                            .text_size(px(20.))
                            .line_height(px(25.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        div()
                            .flex_none()
                            .when(has_versions, |row| {
                                row.flex().flex_wrap().justify_between().gap(px(4.))
                            })
                            .line_height(px(21.))
                            .child(gpui::text!(id = "message", view.message))
                            .when(more, |row| {
                                row.child(
                                    div()
                                        .text_size(px(pell_design::LABEL_SIZE))
                                        .text_color(rgb(p.quiet))
                                        .child(gpui::text!(
                                            id = "more-versions",
                                            view.version_scroll_hint(comparing && !wide)
                                        )),
                                )
                            }),
                    )
                    .children(content.body(comparing && wide, more)),
            )
    }
}

impl Card<'_, '_> {
    fn body(&self, side_by_side: bool, more: bool) -> Vec<gpui::AnyElement> {
        let mut elements = Vec::new();
        if let Some(name) = self.view.file_name {
            elements.push(
                self.object_card()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(gpui::text!(id = "affected-file", name))
                    .into_any_element(),
            );
        }
        if let Some(field) = &self.gallery.copy_name {
            use pell_views::presentation::COPY_NAME_LABEL;
            let face = crate::field::TextField::element(
                field,
                "proposed-copy-name",
                COPY_NAME_LABEL,
                self.p,
                self.host.tab_navigation,
                self.cx,
            );
            let mut field_row = div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(4.))
                .child(gpui::Text::new_inaccessible(COPY_NAME_LABEL.into()));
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
        if !self.view.versions.is_empty() {
            let scroll = self.gallery.scroll.clone();
            elements.push(
                div()
                    .on_children_prepainted(move |_, window, _| {
                        if more_versions_below(&scroll) != more {
                            window.request_animation_frame();
                        }
                    })
                    .id("version-scroll")
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.gallery.scroll)
                    .child(self.versions(side_by_side))
                    .into_any_element(),
            );
        }
        let list = matches!(self.view.state, State::Recovery | State::Unreadable);
        if !list {
            for draft in &self.view.drafts {
                elements.push(self.draft(draft).into_any_element());
            }
        }
        elements.push(self.actions(None).into_any_element());
        if self.view.error.is_some() || self.view.state == State::Conflict {
            elements.push(
                div()
                    .flex_none()
                    // Leave room for both lines to round up at fractional scale.
                    .min_h(px(38.))
                    .line_height(px(18.))
                    .text_size(px(pell_design::LABEL_SIZE))
                    .text_color(rgb(self.p.danger))
                    .when_some(self.view.error, |el, error| {
                        el.child(failure_line(error, self.gallery.announce))
                    })
                    .into_any_element(),
            );
        }
        if list {
            for draft in &self.view.drafts {
                elements.push(
                    self.draft(draft)
                        .child(self.actions(Some(draft.id)))
                        .into_any_element(),
                );
            }
        }
        elements
    }

    fn object_card(&self) -> Div {
        surfaces::paint(div(), surfaces::recipe(self.p, SurfaceRole::Card)).p(px(12.))
    }

    fn versions(&self, wide: bool) -> Div {
        let comparing = matches!(self.view.state, State::Comparison { .. });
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
                        let text = div().line_height(px(21.)).child(
                            StyledText::new(version.text).with_highlights(
                                version
                                    .changed
                                    .iter()
                                    .filter(|_| comparing)
                                    .cloned()
                                    .map(|range| (range, highlight)),
                            ),
                        );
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
                                    .when(
                                        self.view.state == State::KeptBoth && index == 1,
                                        |name| name.min_w_0().truncate(),
                                    )
                                    .child(gpui::Text::new_inaccessible(
                                        version.label.as_ref().to_owned().into(),
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(pell_design::LABEL_SIZE))
                                    .text_color(rgb(self.p.quiet))
                                    .child(gpui::Text::new_inaccessible(version.detail.into())),
                            )
                            .child(text)
                    }),
            )
    }

    fn draft(&self, draft: &Draft) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .pt(px(GAP))
            .border_t_1()
            .border_color(rgb(self.p.line))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(20.))
                    .child(gpui::text!(id = ("name", draft.id as usize), draft.name)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .text_size(px(pell_design::LABEL_SIZE))
                    .line_height(px(18.))
                    .text_color(rgb(self.p.quiet))
                    .child(gpui::text!(
                        id = ("origin", draft.id as usize),
                        draft.origin
                    ))
                    .child(gpui::text!(
                        id = ("modified", draft.id as usize),
                        draft.modified
                    )),
            )
    }

    fn label_width(&self, label: &'static str) -> Pixels {
        let run = self.window.text_style().to_run(label.len());
        self.window
            .text_system()
            .shape_line(label.into(), px(pell_design::LABEL_SIZE), &[run], None)
            .width
            .ceil()
    }

    fn actions(&self, draft: Option<DraftId>) -> Div {
        let mut row = div().flex().flex_none().gap(px(GAP));
        let mut total = px(0.);
        let choices = self.view.choices.iter().enumerate().filter(|(_, c)| {
            let owner = match c.decision.id() {
                Action::RestoreCopy(id) | Action::RequestDiscard(id) => Some(id),
                _ => None,
            };
            owner == draft
        });
        for (index, (slot, choice)) in choices.enumerate() {
            let action = choice.decision.id();
            let key = Key::Choice(action);
            let label = if action == Action::SaveAs {
                SAVE_LABELS
                    .map(|label| self.label_width(label))
                    .into_iter()
                    .max()
                    .expect("save labels")
            } else {
                self.label_width(choice.label)
            };
            let width =
                (label + px(2. * (BUTTON_PADDING + 2.))).max(px(pell_design::CONTROL_HEIGHT));
            if index > 0 {
                total += px(GAP);
            }
            total += width;
            let decision = choice.decision.clone();
            let focus = &self.gallery.handles[&key];
            let kind = choice_kind(action);
            let face = crate::controls::keyboard_cue(
                button(false, self.cx, self.p, ("choice", slot), choice.label, kind),
                self.host.tab_navigation,
                self.p,
                kind,
                focus,
            )
            .flex_none()
            .w(width.min(self.width))
            .aria_label(choice.accessible_name.clone())
            .child(choice.label);
            row = row.child(self.host.pattern_action(
                face,
                modal::Target::Gallery(self.gallery.serial, key),
                focus,
                self.cx,
                move |host, window, cx| host.choose(&decision, window, cx),
            ));
            if self.reveal == Some(key) {
                row = reveal_child(row, index, &self.gallery.scroll);
            }
        }
        if matches!(self.view.state, State::Comparison { .. } | State::KeepOne) {
            row.flex_wrap()
        } else {
            row.when(total > self.width, |row| row.flex_col())
        }
    }
}

fn more_versions_below(scroll: &ScrollHandle) -> bool {
    scroll.max_offset().y + scroll.offset().y > px(1.)
}

fn version_highlight(recipe: HighlightRecipe) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(surfaces::color(recipe.background)),
        color: Some(surfaces::color(recipe.foreground)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

fn scroll_versions(scroll: &ScrollHandle, key: &gpui::Keystroke) -> bool {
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
        Action::SaveAs | Action::SaveCopy => ButtonKind::Affirmative,
        Action::RestoreCopy(_) => ButtonKind::InlineAffirmative,
        Action::ConfirmDiscard(_)
        | Action::RequestDiscard(_)
        | Action::ConfirmUseDisk
        | Action::ConfirmReplaceDisk => ButtonKind::Destructive,
        Action::Cancel
        | Action::Compare
        | Action::Back
        | Action::KeepOne
        | Action::UseDisk
        | Action::ReplaceDisk
        | Action::Close
        | Action::RetryRead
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
        ButtonKind::Destructive
    );
    assert_eq!(choice_kind(Action::Cancel), ButtonKind::Normal);
    assert_eq!(choice_kind(Action::SaveCopy), ButtonKind::Affirmative);
    for action in [Action::UseDisk, Action::ReplaceDisk, Action::Back] {
        assert_eq!(choice_kind(action), ButtonKind::Normal);
    }
    for action in [Action::ConfirmUseDisk, Action::ConfirmReplaceDisk] {
        assert_eq!(choice_kind(action), ButtonKind::Destructive);
    }
}

fn failure_line(error: &'static str, announce: bool) -> Stateful<Div> {
    let line = div().id("failure");
    if announce {
        line.role(Role::Status)
            .aria_label(error)
            .aria_value(error)
            .a11y_synthetic_children(|b| {
                b.parent_node().set_live(gpui::accesskit::Live::Polite);
            })
            .child(gpui::Text::new_inaccessible(error.into()))
    } else {
        line.child(gpui::text!(id = "error", error))
    }
}

#[test]
fn gallery_failure_status_only_when_announcing() {
    use gpui::{Element, accesskit::Node};
    use pell_views::patterns::{Example, Sample};

    for sample in [Sample::SaveFailed, Sample::Unreadable] {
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
