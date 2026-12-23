//! Native binding for the isolated permission review sample.
mod actions;
mod reading;

use super::{controls_scroll_insets, patterns::reveal_control};
use crate::{
    ControlId, Host, Palette, application,
    chrome::Chrome,
    field::{Event, TextField},
    heading,
    icon::{Icon, IconSize, text_icon},
    modal, surfaces,
};
use actions::{Command, Control, Press};
use gpui::{
    Context, Div, Entity, FontWeight, Pixels, Role, ScrollHandle, Size, Stateful, Window, div,
    prelude::*, px, rgb,
};
use pell_design::appearance::{HighlightTone, SurfaceRole};
use pell_views::{
    gallery_review::{
        self as review, Action, Decision, Example, Preview, ResultKind, Scope, Target,
    },
    presentation::field::Field,
};
use reading::Reader;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Review,
    Setup,
    Document(Target),
}

const SAMPLE_CONTROLS: &str = "review-samples";
const BACK: &str = "review-back";
const AFTER: ControlId = ("review-after", 0);
const READING: ControlId = ("review-reading", 0);

/// Height kept for an outcome while a request is open. A stacked card has no
/// height to spare, so its outcome takes room only once there is one to read.
fn outcome_room(wide: bool) -> f32 {
    if wide { 16. } else { 0. }
}

/// A focused control, the state it was drawn from and the window's size.
type Revealed = (ControlId, u64, Size<Pixels>);

/// The control to scroll into view: one that focus just reached in either
/// direction, or one that a change to the card or window may have hidden.
/// Otherwise the body stays where the pointer scrolled it.
fn control_to_reveal(last: &mut Option<Revealed>, next: Option<Revealed>) -> Option<ControlId> {
    (std::mem::replace(last, next) != next)
        .then_some(next)
        .flatten()
        .map(|(id, ..)| id)
}

pub(crate) struct Scene {
    example: Example,
    field: Option<Entity<TextField>>,
    retired: Option<Decision>,
    page: Page,
    reader: Reader,
    epoch: u64,
    press: Option<Press>,
    scroll: ScrollHandle,
    revealed: Option<Revealed>,
    reveal: Option<ControlId>,
}

impl Scene {
    pub(crate) fn new() -> Self {
        Self {
            example: Example::default(),
            field: None,
            retired: None,
            page: Page::Review,
            reader: Reader::default(),
            epoch: 0,
            press: None,
            scroll: ScrollHandle::new(),
            revealed: None,
            reveal: None,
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

    fn visible_preview(&self) -> Option<Preview<'_>> {
        if self.page == Page::Review {
            self.example.preview()
        } else {
            None
        }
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
        let previous_page = scene.page;
        let focus = match command {
            Command::Request(target) => {
                if let Some(preview) = scene.example.preview() {
                    let [_, allow] = preview.choices;
                    scene.retired = Some(allow);
                }
                scene.retire_field(window, cx);
                scene.example.request(*target);
                scene.page = Page::Review;
                scene.reader.reset();
                self.mount_review_field(window, cx);
                Some(actions::decision_id(Action::Deny, *target))
            }
            Command::Decide(recipient, decision) => {
                let target = decision.scope().target;
                let mut focus = None;
                let report = scene.example.activate(*recipient, decision);
                if report.kind == ResultKind::Undone {
                    scene.reader.reset();
                }
                if *recipient == target {
                    match decision.action() {
                        Action::Deny | Action::Approve if scene.example.preview().is_none() => {
                            scene.retired = Some(decision.clone());
                            scene.page = Page::Review;
                            focus = Some(actions::request_id(target));
                        }
                        Action::Revoke if report.kind == ResultKind::Revoked => {
                            focus = Some((BACK, 0));
                        }
                        Action::Undo
                            if report.kind == ResultKind::Undone
                                && scene.example.document(target).undo.is_none() =>
                        {
                            focus = Some((BACK, 0));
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
                    scene.page = Page::Review;
                    Some(actions::REFRESH_ID)
                } else if report.kind == ResultKind::WrongTarget {
                    scene.page = Page::Review;
                    Some((SAMPLE_CONTROLS, 0))
                } else {
                    focus
                }
            }
            Command::Replay(decision) => {
                scene.example.activate(decision.scope().target, decision);
                scene.page = Page::Review;
                Some((SAMPLE_CONTROLS, 0))
            }
            Command::Disk => {
                scene.example.request_disk(Target::HarborNotes);
                scene.page = Page::Review;
                Some((SAMPLE_CONTROLS, 0))
            }
            Command::Navigate(page) => {
                scene.page = *page;
                Some((
                    if *page == Page::Review {
                        SAMPLE_CONTROLS
                    } else {
                        BACK
                    },
                    0,
                ))
            }
        };
        let scene = self.review.as_mut().expect("review scene");
        scene.advance();
        if scene.page != previous_page {
            scene.reader.reset();
            scene.scroll.set_offset(Default::default());
            scene.revealed = None;
            if scene.page != Page::Review {
                scene.retire_field(window, cx);
            } else if scene.field.is_none() && scene.visible_preview().is_some() {
                self.mount_review_field(window, cx);
            }
        }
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
            let Some(preview) = scene.visible_preview() else {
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
                        scene.page = Page::Review;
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
        self.reveal_review_focus(window, cx);
        let (top, _) = controls_scroll_insets(self.caption, chrome);
        let wide = width >= px(541.);
        let inset = if wide { 18. } else { 16. };
        let content_gap = if wide { 12. } else { 8. };
        let scene = self.review.as_ref().expect("review scene");
        let page = scene.page;
        let preview = scene.visible_preview();
        let refresh = if page == Page::Review {
            scene.example.refresh_target()
        } else {
            None
        };
        let report = scene.example.result();
        let message = report.map(|report| scene.example.outcome_message(report));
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
            .line_height(px(16.))
            .when(preview.is_some(), |line| line.min_h(px(outcome_room(wide))))
            .text_color(result_color)
            .a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
            .children(message.map(|message| gpui::text!(id = "review-outcome", message)));
        let footer = preview.as_ref().map(|preview| preview.choices.clone());
        let card_width =
            (width - px(28.)).min(px(if wide && footer.is_some() { 710. } else { 418. }));
        let content_width = card_width - px(inset * 2.);
        let body = if let Some(preview) = preview {
            let before = preview.before.to_owned();
            let scope = preview.scope;
            let reading_width = if wide {
                (content_width - px(content_gap)) / 2.
            } else {
                content_width
            };
            stack()
                .gap(px(content_gap))
                .child(review_scope(scope, p))
                .child(self.review_preview(
                    reading::Text {
                        label: review::BEFORE,
                        value: &before,
                        width: reading_width,
                        rows: 1,
                        center_line: wide,
                    },
                    wide,
                    p,
                    window,
                    cx,
                ))
        } else {
            match page {
                Page::Review if refresh.is_some() => quiet(p, Example::REFRESH_REQUIRED),
                Page::Review => stack().child(div().child(Example::NO_REQUEST)).child(
                    row()
                        .children(Target::ALL.map(|target| {
                            self.review_body_button(Control::request(target), p, cx)
                        })),
                ),
                Page::Setup => self.review_setup(p, cx),
                Page::Document(target) => {
                    self.review_document(target, content_width, p, window, cx)
                }
            }
        };
        let navigation = if page == Page::Review {
            self.review_navigation(
                SAMPLE_CONTROLS,
                Example::SAMPLE_CONTROLS,
                Page::Setup,
                p,
                cx,
            )
        } else {
            self.review_navigation(BACK, Example::BACK, Page::Review, p, cx)
        };
        let scroll = self.review.as_ref().expect("review scene").scroll.clone();
        let safe_exit = footer.as_ref().map(|[deny, _]| deny.clone());
        application("review", p)
            .relative()
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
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
                    if event.is_held {
                        return;
                    }
                    if scene.page != Page::Review {
                        host.tab_navigation = true;
                        host.review_command(&Command::Navigate(Page::Review), window, cx);
                    } else if let Some(deny) = &safe_exit
                        && scene.example.is_current(deny)
                    {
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
                            .max_w(card_width)
                            .max_h_full()
                            .p(px(inset))
                            .gap(px(if wide { 15. } else { 8. }))
                            .child(review_heading(page, p))
                            .child(
                                body.id("review-body")
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&scroll),
                            )
                            .when(
                                (report.is_some() && page != Page::Setup) || footer.is_some(),
                                |card| card.child(result),
                            )
                            .child(
                                row()
                                    .flex_none()
                                    .justify_between()
                                    .child(navigation)
                                    .when_some(refresh, |row, target| {
                                        row.child(self.review_button(
                                            Control::setup(
                                                actions::REFRESH_ID.0,
                                                Example::REFRESH,
                                                Some(Command::Request(target)),
                                            ),
                                            p,
                                            cx,
                                        ))
                                    })
                                    .when_some(footer, |footer, [deny, allow]| {
                                        footer.child(
                                            row()
                                                .justify_end()
                                                .child(self.review_button(
                                                    Control::decision(deny),
                                                    p,
                                                    cx,
                                                ))
                                                .child(self.review_button(
                                                    Control::decision(allow),
                                                    p,
                                                    cx,
                                                )),
                                        )
                                    }),
                            ),
                    ),
            )
    }

    /// Choose the control that this frame scrolls into view. A pointer reaches
    /// only what it can see, so its press never moves the body.
    fn reveal_review_focus(&mut self, window: &Window, cx: &Context<Self>) {
        let focused = self
            .buttons
            .iter()
            .find_map(|(id, focus)| focus.is_focused(window).then_some(*id));
        let keyboard = self.tab_navigation;
        let scene = self.review.as_mut().expect("review scene");
        scene.reveal = None;
        if !keyboard {
            return;
        }
        let in_field = scene
            .field
            .as_ref()
            .is_some_and(|field| field.read(cx).focus().is_focused(window));
        let next = in_field
            .then_some(AFTER)
            .or(focused)
            .map(|id| (id, scene.epoch, window.viewport_size()));
        scene.reveal = control_to_reveal(&mut scene.revealed, next);
    }

    /// Wrap a control in the scrolling body, so that keyboard focus shows it.
    fn review_reveal(&self, id: ControlId, control: impl IntoElement) -> Div {
        let scene = self.review.as_ref().expect("review scene");
        let slot = div().min_w_0().max_w_full().child(control);
        if scene.reveal == Some(id) {
            reveal_control(slot, 0, &scene.scroll)
        } else {
            slot
        }
    }

    fn review_body_button(&mut self, control: Control, p: Palette, cx: &Context<Self>) -> Div {
        let id = control.id;
        let button = self.review_button(control, p, cx);
        self.review_reveal(id, button)
    }

    fn review_preview(
        &mut self,
        before: reading::Text<'_>,
        wide: bool,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let scene = self.review.as_ref().expect("review scene");
        let field = scene.field.as_ref().expect("request field");
        let field_row = stack()
            .when(wide, |column| column.flex_1())
            .min_w_0()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(rgb(p.quiet))
                    .child(gpui::Text::new_inaccessible(review::AFTER.into())),
            )
            .child(self.review_reveal(
                AFTER,
                TextField::element(field, AFTER.0, review::AFTER, p, self.tab_navigation, cx),
            ));
        stack()
            .when(wide, |comparison| comparison.flex_row().gap(px(12.)))
            .child(self.review_reader(before, p, window, cx))
            .child(field_row)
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
            .child(row().children(controls.map(|control| self.review_body_button(control, p, cx))))
            .child(row().child(self.review_link(
                "review-documents",
                Example::DOCUMENTS,
                Page::Document(Target::HarborNotes),
                p,
                cx,
            )))
    }

    fn review_document(
        &mut self,
        target: Target,
        width: gpui::Pixels,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let scene = self.review.as_ref().expect("review scene");
        let doc = scene.example.document(target);
        let other = match target {
            Target::HarborNotes => Target::TideLog,
            Target::TideLog => Target::HarborNotes,
        };
        stack()
            .child(
                object(p)
                    .child(self.review_reader(
                        reading::Text {
                            label: target.label(),
                            value: &doc.text,
                            width: width - px(24.),
                            rows: 2,
                            center_line: false,
                        },
                        p,
                        window,
                        cx,
                    ))
                    .when(doc.revoke.is_none(), |card| {
                        card.child(quiet(p, Example::EMPTY_GRANTS))
                    })
                    .children(doc.revoke.as_ref().map(|decision| {
                        let scope = decision.scope();
                        row()
                            .child(quiet(p, review::ACTIVE_GRANTS))
                            .child(quiet(p, scope.requester()))
                            .child(quiet(p, scope.operation_label()))
                    }))
                    .child(row().children(doc.undo.into_iter().chain(doc.revoke).map(
                        |decision| self.review_body_button(Control::decision(decision), p, cx),
                    ))),
            )
            .child(
                row()
                    .child(self.review_link(
                        "review-other-document",
                        other.label(),
                        Page::Document(other),
                        p,
                        cx,
                    ))
                    .child(self.review_link("review-setup", Example::SETUP, Page::Setup, p, cx)),
            )
    }

    /// A page link inside the scrolling body.
    fn review_link(
        &mut self,
        id: &'static str,
        label: &'static str,
        page: Page,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let link = self.review_navigation(id, label, page, p, cx);
        self.review_reveal((id, 0), link)
    }

    fn review_navigation(
        &mut self,
        id: &'static str,
        label: &'static str,
        page: Page,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.review_button(
            Control::setup(id, label, Some(Command::Navigate(page))),
            p,
            cx,
        )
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

#[test]
fn sample_pages_keep_pending_consent_hidden_and_undo_still_retires_it() {
    let target = Target::HarborNotes;
    let mut scene = Scene::new();
    scene.example.request(target);
    let [_, allow] = scene.visible_preview().expect("review preview").choices;
    scene.example.activate(target, &allow);
    scene.example.request(target);
    let [_, pending] = scene.visible_preview().expect("next review").choices;
    scene.page = Page::Setup;
    assert!(scene.visible_preview().is_none());
    scene.page = Page::Document(target);
    assert!(scene.visible_preview().is_none());
    assert!(scene.example.is_current(&pending));
    let undo = scene.example.document(target).undo.expect("local history");
    assert_eq!(
        scene.example.activate(target, &undo).kind,
        ResultKind::Undone
    );
    scene.page = Page::Review;
    assert!(scene.visible_preview().is_none());
    assert_eq!(scene.example.refresh_target(), Some(target));
}

#[test]
fn a_short_card_spends_no_room_on_an_empty_outcome() {
    assert_eq!(outcome_room(false), 0.);
    assert!(outcome_room(true) > 0.);
}

#[test]
fn focus_reveals_controls_both_ways_and_leaves_pointer_scrolling_alone() {
    let first = ("review-request", 0);
    let last = ("review-documents", 0);
    let short = gpui::size(px(430.), px(390.));
    let mut revealed = None;
    let mut reveal =
        |id, epoch, client| control_to_reveal(&mut revealed, Some((id, epoch, client)));
    assert_eq!(reveal(first, 1, short), Some(first));
    assert_eq!(reveal(last, 1, short), Some(last));
    // Repainting, as a wheel does, keeps the scroll position.
    assert_eq!(reveal(last, 1, short), None);
    assert_eq!(reveal(first, 1, short), Some(first));
    // An outcome or a shorter window can hide the control again.
    assert_eq!(reveal(first, 2, short), Some(first));
    assert_eq!(
        reveal(first, 2, gpui::size(px(430.), px(360.))),
        Some(first)
    );
    assert_eq!(control_to_reveal(&mut revealed, None), None);
}

fn review_heading(page: Page, p: Palette) -> Div {
    let accent = p.theme.highlight(HighlightTone::Cool);
    let title = match page {
        Page::Review => review::TITLE,
        Page::Setup => Example::SETUP,
        Page::Document(_) => Example::DOCUMENTS,
    };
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
                .child(text_icon(Icon::Edit, IconSize::Large)),
        )
        .child(
            stack()
                .gap(px(4.))
                .child(
                    heading(title)
                        .text_size(px(19.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(quiet(p, Example::SAMPLE_ONLY)),
        )
}

fn review_scope(scope: Scope, p: Palette) -> Div {
    object(p)
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .gap(px(2.))
        .child(name(scope.target.label()))
        .child(
            row()
                .child(quiet(p, scope.requester()))
                .child(div().child(gpui::Text::new_inaccessible("·".into())))
                .child(quiet(p, scope.operation_label()))
                .child(div().child(gpui::Text::new_inaccessible("·".into())))
                .child(quiet(p, Example::NO_DISK)),
        )
}
