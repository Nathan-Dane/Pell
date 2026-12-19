use super::{Gallery, Key, reveal_child};
use crate::{BUTTON_PADDING, ButtonKind, Host, Palette, application, button, heading, modal};
use gpui::{Context, Div, FontWeight, Pixels, Role, Stateful, Window, div, prelude::*, px, rgb};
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
        &self,
        view: View,
        p: Palette,
        reveal: Option<Key>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let gallery = self.patterns.as_ref().expect("gallery decision");
        let width = px(400.).min(window.viewport_size().width - px(2. * PAD));
        let content = Card {
            host: self,
            gallery,
            view: &view,
            p,
            reveal,
            width: width - px(2. * PAD),
            window,
            cx,
        };
        // The first projected choice is always the non-destructive exit, including
        // Back from comparison and Cancel from discard confirmation.
        let escape = view.choices[0].decision.clone();
        let role = match view.state {
            State::Conflict | State::SaveFailed | State::ConfirmDiscard(_) => Role::AlertDialog,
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
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            host.choose(&escape, window, cx);
                        }
                    }
                }),
            )
            .child(
                modal::decision_card("decision", p)
                    .track_scroll(&gallery.scroll)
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
                            .line_height(px(21.))
                            .child(gpui::text!(id = "message", view.message)),
                    )
                    .children(content.body()),
            )
    }
}

impl Card<'_, '_> {
    fn body(&self) -> Vec<Div> {
        let mut elements = Vec::new();
        let list = matches!(self.view.state, State::Recovery | State::Unreadable);
        if !list {
            for draft in &self.view.drafts {
                elements.push(self.draft(draft));
            }
        }
        elements.push(self.actions(None));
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
                    }),
            );
        }
        if list {
            for draft in &self.view.drafts {
                elements.push(self.draft(draft).child(self.actions(Some(draft.id))));
            }
        }
        elements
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
            row = row.child(self.host.guarded_action(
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
        row.when(total > self.width, |row| row.flex_col())
    }
}

fn choice_kind(action: Action) -> ButtonKind {
    match action {
        Action::SaveAs => ButtonKind::Affirmative,
        Action::RestoreCopy(_) => ButtonKind::InlineAffirmative,
        Action::ConfirmDiscard(_) | Action::RequestDiscard(_) => ButtonKind::Destructive,
        Action::Cancel
        | Action::Compare
        | Action::Back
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
