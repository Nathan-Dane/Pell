//! Native binding for the isolated permission review sample.
mod actions;

use super::{controls_scroll_insets, patterns::reveal_control};
use crate::{
    Host, Palette, application,
    chrome::Chrome,
    field::{Event, TextField},
    heading, modal, surfaces,
};
use actions::{Command, Control, Press};
use gpui::{
    Context, Div, Entity, FocusHandle, FontWeight, Pixels, Role, ScrollHandle, Size, Stateful,
    Window, div, prelude::*, px, rgb,
};
use pell_design::appearance::{HighlightTone, SurfaceRole};
use pell_views::{
    gallery_review::{self as review, Action, Decision, Example, ResultKind, Scope, Target},
    presentation::field::Field,
};

pub(crate) struct Scene {
    example: Example,
    field: Option<Entity<TextField>>,
    retired: Option<Decision>,
    scroll: ScrollHandle,
    last_focus: Option<(FocusHandle, Size<Pixels>)>,
    reveal: Option<FocusHandle>,
    epoch: u64,
    press: Option<Press>,
}

impl Scene {
    pub(crate) fn new() -> Self {
        Self {
            example: Example::default(),
            field: None,
            retired: None,
            scroll: ScrollHandle::new(),
            last_focus: None,
            reveal: None,
            epoch: 0,
            press: None,
        }
    }

    pub(crate) fn clear_press(&mut self) {
        self.press = None;
    }

    pub(crate) fn leave_input(&self, window: &mut Window, cx: &mut Context<Host>) {
        if let Some(field) = &self.field
            && field.read(cx).focus().is_focused(window)
        {
            field.update(cx, |field, cx| field.end_input(window, cx));
        }
    }

    fn advance(&mut self) {
        self.epoch += 1;
        self.clear_press();
    }

    fn retire_field(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        if let Some(field) = self.field.take() {
            field.update(cx, |field, cx| field.retire(window, cx));
        }
    }
}

impl Host {
    fn review_command(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        let scene = self.review.as_mut().expect("review scene");
        let focus = match command {
            Command::Request(target) => {
                if let Some(preview) = scene.example.preview() {
                    let [_, allow] = preview.choices;
                    scene.retired = Some(allow);
                }
                scene.retire_field(window, cx);
                scene.example.request(*target);
                scene.scroll.set_offset(gpui::point(px(0.), px(0.)));
                self.mount_review_field(window, cx);
                Some(actions::decision_id(Action::Deny, *target))
            }
            Command::Decide(recipient, decision) => {
                let target = decision.scope().target;
                let mut focus = None;
                let report = scene.example.activate(*recipient, decision);
                if *recipient == target {
                    match decision.action() {
                        Action::Deny | Action::Approve if scene.example.preview().is_none() => {
                            scene.retired = Some(decision.clone());
                            focus = Some(actions::request_id(target));
                        }
                        Action::Revoke if report.kind == ResultKind::Revoked => {
                            focus = Some(actions::request_id(target));
                        }
                        Action::Undo
                            if report.kind == ResultKind::Undone
                                && scene.example.document(target).undo.is_none() =>
                        {
                            focus = Some(actions::request_id(target));
                        }
                        _ => {}
                    }
                }
                if scene.example.preview().is_none() {
                    scene.retire_field(window, cx);
                }
                if report.kind == ResultKind::Undone
                    && scene.example.refresh_target() == Some(target)
                {
                    Some(actions::REFRESH_ID)
                } else {
                    focus
                }
            }
            Command::Replay(decision) => {
                scene.example.activate(decision.scope().target, decision);
                None
            }
            Command::Disk => {
                scene.example.request_disk(Target::HarborNotes);
                None
            }
        };
        self.review.as_mut().expect("review scene").advance();
        if let Some(id) = focus {
            window.focus(self.button_focus(id, cx), cx);
        }
        cx.notify();
    }

    fn mount_review_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scene = self.review.as_mut().expect("review scene");
        let preview = scene.example.preview().expect("new request");
        // The fixture is one editable line with an unchanged terminal LF.
        let line = preview
            .after
            .strip_suffix('\n')
            .expect("sample line ending");
        let model = Field::new(line, Example::PREVIEW_LIMIT - 1).expect("bounded sample line");
        let field = cx.new(|cx| TextField::new(model, window, cx));
        scene.field = Some(field.clone());
        cx.subscribe_in(&field, window, |host, emitter, event, window, cx| {
            let Some(scene) = host
                .review
                .as_mut()
                .filter(|scene| scene.field.as_ref() == Some(emitter))
            else {
                return;
            };
            let Some(preview) = scene.example.preview() else {
                return;
            };
            let target = preview.scope.target;
            match event {
                Event::Change(line) if emitter.read(cx).submittable() == Some(line.as_str()) => {
                    let mut after = line.clone();
                    after.push('\n');
                    let rejected = scene
                        .example
                        .edit_preview(target, &preview.edit_target, &after)
                        .is_err();
                    if rejected && scene.example.refresh_target().is_some() {
                        scene.retire_field(window, cx);
                        window.focus(host.button_focus(actions::REFRESH_ID, cx), cx);
                    }
                    host.review.as_mut().expect("review scene").advance();
                    cx.notify();
                }
                Event::Escape => {
                    let [deny, _] = preview.choices;
                    host.review_command(&Command::Decide(target, deny), window, cx);
                }
                _ => {}
            }
        })
        .detach();
    }

    pub(crate) fn gallery_review(
        &mut self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let width = window.viewport_size().width;
        let chrome = Chrome::layout(self.caption, width);
        let (top, _) = controls_scroll_insets(self.caption, chrome);
        let wide = width >= px(541.);
        let scene = self.review.as_mut().expect("review scene");
        let focus = window
            .focused(cx)
            .map(|focus| (focus, window.viewport_size()));
        scene.reveal = (scene.last_focus != focus)
            .then(|| focus.as_ref().map(|(focus, _)| focus.clone()))
            .flatten();
        scene.last_focus = focus;
        let scene = self.review.as_ref().expect("review scene");
        let preview = scene.example.preview();
        let refresh = scene.example.refresh_target();
        let scroll = scene.scroll.clone();
        let report = scene.example.result();
        let result_color = report
            .filter(|report| {
                matches!(
                    report.kind,
                    ResultKind::Stale
                        | ResultKind::WrongTarget
                        | ResultKind::DiskRefused
                        | ResultKind::InvalidPreview,
                )
            })
            .map_or_else(
                || rgb(p.quiet).into(),
                |_| surfaces::color(p.theme.highlight(HighlightTone::Warm).foreground),
            );
        let result = div()
            .id("review-result")
            .role(Role::Status)
            .flex_none()
            .text_size(px(12.))
            .text_color(result_color)
            .a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
            .children(report.map(|report| gpui::text!(id = "review-outcome", report.message())));
        let scroller = div()
            .id("review-scroll")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll);
        let body = stack().when(preview.is_none() && refresh.is_none(), |body| {
            body.child(div().child(Example::NO_REQUEST))
        });
        let scope = preview.as_ref().map(|preview| preview.scope);
        let footer = preview.as_ref().map(|preview| preview.choices.clone());
        let body = body.when_some(preview, |body, preview| {
            body.child(self.review_preview(preview.before, wide, p, cx))
        });
        let setup = self.review_setup(p, cx);
        let documents = self.review_documents(p, cx);
        let safe_exit = footer.as_ref().map(|[deny, _]| deny.clone());
        application("review", p)
            .relative()
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
                    let Some(deny) = &safe_exit else { return };
                    let scene = host.review.as_ref().expect("review scene");
                    if event.keystroke.key != "escape"
                        || scene
                            .field
                            .as_ref()
                            .is_some_and(|field| field.read(cx).focus().is_focused(window))
                    {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held && scene.example.is_current(deny) {
                        host.tab_navigation = true;
                        host.review_command(
                            &Command::Decide(deny.scope().target, deny.clone()),
                            window,
                            cx,
                        );
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(top + px(14.))
                    .bottom(px(14.))
                    .left(px(14.))
                    .right(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        modal::decision_card("review-card", p)
                            .overflow_hidden()
                            .w_full()
                            .max_w(px(if wide && footer.is_some() { 710. } else { 418. }))
                            .max_h_full()
                            .p(px(16.))
                            .gap(px(12.))
                            .child(review_heading(p))
                            .children(scope.map(|scope| review_scope(scope, p)))
                            .child(scroller.child(body.child(setup).child(documents)))
                            .child(result)
                            .when_some(refresh, |card, target| {
                                card.child(
                                    stack()
                                        .flex_none()
                                        .child(quiet(p, Example::REFRESH_REQUIRED))
                                        .child(row().child(self.review_button(
                                            Control::setup(
                                                actions::REFRESH_ID.0,
                                                Example::REFRESH,
                                                Some(Command::Request(target)),
                                            ),
                                            p,
                                            cx,
                                        ))),
                                )
                            })
                            .when_some(footer, |card, [deny, allow]| {
                                card.child(
                                    row()
                                        .flex_none()
                                        .justify_between()
                                        .child(self.review_button(Control::decision(deny), p, cx))
                                        .child(self.review_button(Control::decision(allow), p, cx)),
                                )
                            }),
                    ),
            )
    }

    fn review_preview(&self, before: &str, wide: bool, p: Palette, cx: &Context<Self>) -> Div {
        let scene = self.review.as_ref().expect("review scene");
        let field = scene.field.as_ref().expect("request field");
        let field_row = stack()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.quiet))
                    .child(gpui::Text::new_inaccessible(review::AFTER.into())),
            )
            .child(TextField::element(
                field,
                "review-after",
                review::AFTER,
                p,
                self.tab_navigation,
                cx,
            ));
        stack()
            .when(wide, |comparison| comparison.flex_row())
            .child(
                stack()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(quiet(p, review::BEFORE))
                    .child(document_text(before)),
            )
            .child(if scene.reveal.as_ref() == Some(field.read(cx).focus()) {
                reveal_control(field_row, 1, &scene.scroll)
            } else {
                field_row
            })
    }

    fn review_setup(&mut self, p: Palette, cx: &Context<Self>) -> Div {
        let scene = self.review.as_ref().expect("review scene");
        let wrong = scene.example.preview().map(|preview| {
            let [_, allow] = preview.choices;
            let other = match preview.scope.target {
                Target::HarborNotes => Target::TideLog,
                Target::TideLog => Target::HarborNotes,
            };
            Command::Decide(other, allow)
        });
        let replay = scene.retired.clone().map(Command::Replay);
        let refresh = scene.example.refresh_target();
        let controls = Target::ALL
            .into_iter()
            .filter(|target| Some(*target) != refresh)
            .map(Control::request)
            .chain([
                Control::setup("wrong-recipient", Example::WRONG_RECIPIENT, wrong),
                Control::setup("replay", Example::REPLAY, replay),
                Control::setup("disk-access", Example::TRY_DISK, Some(Command::Disk)),
            ]);
        stack()
            .child(section(p, "review-setup", Example::SETUP))
            .child(row().children(controls.map(|control| self.review_body_button(control, p, cx))))
    }

    fn review_documents(&mut self, p: Palette, cx: &Context<Self>) -> Div {
        let scene = self.review.as_ref().expect("review scene");
        let documents = Target::ALL.map(|target| scene.example.document(target));
        let active = documents.iter().any(|doc| doc.revoke.is_some());
        stack()
            .child(section(p, "review-documents", Example::DOCUMENTS))
            .children(documents.into_iter().map(|doc| {
                object(p)
                    .child(name(doc.target.label()))
                    .child(document_text(&doc.text))
                    .children(doc.undo.map(|decision| {
                        self.review_body_button(Control::decision(decision), p, cx)
                    }))
                    .children(doc.revoke.map(|decision| {
                        let scope = decision.scope();
                        stack()
                            .gap(px(4.))
                            .child(section(
                                p,
                                ("review-grant", doc.target as usize),
                                review::ACTIVE_GRANTS,
                            ))
                            .child(quiet(p, scope.requester()))
                            .child(quiet(p, scope.operation_label()))
                            .child(self.review_body_button(Control::decision(decision), p, cx))
                    }))
            }))
            .when(!active, |body| body.child(quiet(p, Example::EMPTY_GRANTS)))
    }

    fn review_body_button(&mut self, control: Control, p: Palette, cx: &Context<Self>) -> Div {
        let id = control.id;
        let button = self.review_button(control, p, cx);
        let wrapper = div().max_w_full().child(button);
        let scene = self.review.as_ref().expect("review scene");
        if scene.reveal.is_some() && self.buttons.get(&id) == scene.reveal.as_ref() {
            reveal_control(wrapper, 0, &scene.scroll)
        } else {
            wrapper
        }
    }
}

fn stack() -> Div {
    div().flex().flex_col().gap(px(8.))
}

fn row() -> Div {
    div().flex().flex_wrap().gap(px(7.)).items_center()
}

fn object(p: Palette) -> Div {
    surfaces::paint(stack(), surfaces::recipe(p, SurfaceRole::Card))
        .p(px(12.))
        .gap(px(4.))
}

fn section(p: Palette, id: impl Into<gpui::ElementId>, label: &'static str) -> Stateful<Div> {
    quiet(p, label)
        .id(id)
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(label)
}

fn quiet(p: Palette, label: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(p.quiet))
        .child(label)
}

fn name(label: &'static str) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

fn document_text(text: &str) -> Div {
    div().font_family("monospace").child(text.to_owned())
}

fn review_heading(p: Palette) -> Div {
    let accent = p.theme.highlight(HighlightTone::Cool);
    row()
        .flex_none()
        .gap(px(12.))
        .child(
            div()
                .size(px(44.))
                .rounded(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .bg(surfaces::color(accent.background))
                .text_color(surfaces::color(accent.foreground))
                .text_size(px(19.))
                .child(gpui::Text::new_inaccessible("✎".into())),
        )
        .child(
            stack()
                .gap(px(4.))
                .child(
                    heading(review::TITLE)
                        .text_size(px(19.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(quiet(p, Example::SAMPLE_ONLY)),
        )
}

fn review_scope(scope: Scope, p: Palette) -> Div {
    object(p)
        .flex_none()
        .child(name(scope.target.label()))
        .child(
            row()
                .child(quiet(p, scope.requester()))
                .child(quiet(p, scope.operation_label())),
        )
        .child(quiet(p, review::DISK_ACCESS))
}
