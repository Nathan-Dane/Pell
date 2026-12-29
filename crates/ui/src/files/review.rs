//! Native decision and comparison for a checked save.
use super::{FileCommand, FileMenu, Host, Palette, Panel, controls, modal, reading_offset, text};
use crate::{
    ButtonKind, button,
    icon::{Icon, IconSize, icon, text_lead},
    modal::{decision, filename},
    surfaces,
};
use gpui::{
    Context, Div, FontWeight, HighlightStyle, KeyDownEvent, Pixels, Role, Stateful, StyledText,
    Window, div, point, prelude::*, px, rgb,
};
use pell_design::appearance::{HighlightRecipe, HighlightTone, SurfaceRole};
use pell_views::{
    presentation::{
        CloseRequest,
        files::{Comparison, Side},
    },
    tool::Tool,
};

const WIDE_CARD: f32 = 710.;
/// Below this height the explanation scrolls, which leaves room for the texts.
const TALL_WINDOW: f32 = 560.;
const VERSION_HEADER: f32 = 26.;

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

fn composing(screen: Option<&super::Screen>) -> bool {
    matches!(screen, Some(super::Screen::Example(p)) if p.source_capture().is_some_and(|input| input.marked().is_some()))
}

impl Host {
    pub(super) fn focus_file_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The failed phase already exposes the reason. Keep the editor and
        // its native input handler mounted until preedit ends.
        if composing(self.sessions.active()) {
            return;
        }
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
        // Both texts are captured and small. Compare them once, not per frame.
        panel.comparison = self
            .file_lifecycle
            .review()
            .and_then(|review| Some(Comparison::between(review.disk()?, review.proposed())));
        panel.reveal_change.set(true);
        self.tab_navigation = true;
        window.focus(&panel.back, cx);
        cx.notify();
    }

    pub(crate) fn file_review_focus(&self) -> Option<&gpui::FocusHandle> {
        self.file_lifecycle.review()?;
        Some(&self.panel.as_ref()?.back)
    }

    pub(crate) fn save_review(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        // Committing or canceling a mark redraws the editor. Only the live
        // comparison can open, and an existing panel already owns focus.
        if self.panel.is_none() && self.file_lifecycle.review().is_some() {
            self.focus_file_review(window, cx);
        }
        let review = self.file_lifecycle.review()?;
        let panel = self.panel.as_ref()?;
        let generation = self.file_lifecycle.generation();
        let can_replace = review.can_replace_for(self.sessions.file_source());
        let path = CloseRequest::native_label(review.path().as_os_str());
        let title = if can_replace {
            text::REPLACE_TITLE
        } else if review.is_missing() {
            text::DISK_MISSING
        } else {
            text::COMPARE
        };
        let explanation = match panel.comparison.as_ref().and_then(Comparison::note) {
            Some(note) => format!("{} {note}", review.summary()),
            None => review.summary().to_owned(),
        };
        let held = match self.file_lifecycle.phase() {
            super::FilePhase::Failed {
                error:
                    error @ (super::FileError::Busy
                    | super::FileError::Unavailable
                    | super::FileError::Stale),
                ..
            } => Some(error.message()),
            _ => self.hold_feedback(),
        };
        let summary = match held {
            Some(held) => format!("{held} {explanation}"),
            None => explanation.clone(),
        };
        // Revealing a change must not hide why an answer was refused.
        let (pinned, scrolled) = if window.viewport_size().height >= px(TALL_WINDOW) {
            (Some(summary.clone()), None)
        } else {
            (held.map(ToOwned::to_owned), Some(explanation))
        };
        let cancel = self.save_review_button(p, panel, Action::Cancel, cx);
        let footer = decision::footer(
            cancel,
            actions(can_replace)
                .skip(1)
                .map(|action| self.save_review_button(p, panel, action, cx)),
        );
        let side_by_side = window.viewport_size().width >= px(630.);
        let layout = decision::DecisionLayout::new(window);
        let width = if side_by_side {
            WIDE_CARD
        } else {
            decision::DECISION_WIDTH
        };
        // The file stays named while its text scrolls. A path too long for one
        // line is also given in full above the texts.
        let destination = filename::fit_middle(
            &path,
            "",
            layout.body_width(window, p, width) - 1.,
            |text| filename::measure_at(window, text, pell_design::BODY_SIZE, false),
        );
        let full_path = (destination != path).then(|| path.clone());
        let versions = div()
            .flex()
            .gap_2()
            .when(!side_by_side, |row| row.flex_col())
            .child(version(
                p,
                panel,
                Side::Disk,
                review.disk().unwrap_or(if review.is_missing() {
                    text::NOT_ON_DISK
                } else {
                    text::DISK_UNAVAILABLE
                }),
                side_by_side,
            ))
            .child(version(
                p,
                panel,
                Side::Draft,
                review.proposed(),
                side_by_side,
            ));
        let card = layout
            .shell("save-review-card", p)
            .max_w(px(width))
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
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap_1()
                    .whitespace_normal()
                    .children(pinned.map(|text| gpui::Text::new_inaccessible(text.into())))
                    .child(
                        div()
                            .id("review-destination")
                            .role(Role::Label)
                            .aria_value(path)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(gpui::Text::new_inaccessible(destination.into())),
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
                                    .children(
                                        scrolled
                                            .into_iter()
                                            .chain(full_path)
                                            .map(|text| gpui::Text::new_inaccessible(text.into())),
                                    )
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
            Action::Replace if review.can_replace_for(self.sessions.file_source()) => {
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
            let handles: Vec<_> = actions(review.can_replace_for(self.sessions.file_source()))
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
                _ => reading_offset(
                    &key.key,
                    offset,
                    reading_page(scroll.bounds().size.height),
                    limit,
                ),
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
    panel: &Panel,
    side: Side,
    value: &str,
    side_by_side: bool,
) -> Stateful<Div> {
    let (id, mark, label, tone) = match side {
        Side::Disk => (
            "disk-version",
            Icon::Disk,
            text::DISK_VERSION,
            HighlightTone::Warm,
        ),
        Side::Draft => (
            "proposed-version",
            Icon::Edit,
            text::PROPOSED_VERSION,
            HighlightTone::Cool,
        ),
    };
    let comparison = panel.comparison.as_ref();
    let marks = comparison.map_or(&[][..], |comparison| comparison.marks(side));
    let changed = comparison.and_then(|comparison| comparison.spoken(side, value));
    let style = change_style(p.theme.highlight(tone));
    let text = StyledText::new(value.to_owned())
        .with_highlights(marks.iter().cloned().map(|range| (range, style)));
    let first = comparison
        .and_then(Comparison::first)
        .filter(|(first, _)| *first == side)
        .map(|(_, byte)| byte);
    let body = div()
        .font_family("monospace")
        .when_some(first, |body, byte| {
            let layout = text.layout().clone();
            let scroll = panel.scroll.clone();
            let pending = panel.reveal_change.clone();
            body.on_children_prepainted(move |_, window, _| {
                if !pending.get() {
                    return;
                }
                let Some(change) = layout.position_for_index(byte) else {
                    return;
                };
                pending.set(false);
                let viewport = scroll.bounds();
                let offset = scroll.offset().y;
                let next = change_offset(
                    change.y - viewport.top() - offset,
                    layout.line_height(),
                    viewport.size.height,
                    scroll.max_offset().y,
                );
                if next != offset {
                    scroll.set_offset(point(px(0.), next));
                    window.request_animation_frame();
                }
            })
        });
    let mut accessible = gpui::accesskit::Node::new(Role::Label);
    accessible.set_value(value);
    surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Card))
        .id(id)
        .relative()
        .p_2()
        .when(side_by_side, |card| card.flex_1().min_w_0())
        .role(Role::Group)
        .aria_label(label)
        .when_some(changed, |card, changed| card.aria_description(changed))
        .a11y_synthetic_children(move |builder| {
            let id = builder.synthetic_node_id(0);
            builder.push_child(id, accessible.clone());
        })
        .child(body.pt(px(VERSION_HEADER)).child(text))
        // Use the full card even when the other column has more lines.
        .child(version_header(p, &panel.scroll, mark, label))
}

/// Keep the heading inside its own version. In a stack the next heading
/// enters with its text, while the previous one leaves with its card.
fn header_top(start: Pixels, end: Pixels, viewport: Pixels) -> Pixels {
    viewport.min(end - px(VERSION_HEADER)).max(start)
}

fn version_header(
    p: Palette,
    scroll: &gpui::ScrollHandle,
    mark: Icon,
    label: &'static str,
) -> impl IntoElement {
    let scroll = scroll.clone();
    gpui::canvas(
        move |bounds, window, cx| {
            let top = header_top(bounds.top(), bounds.bottom(), scroll.bounds().top());
            // The card itself is translucent. Cover the passing text with
            // the same color the card makes over the dialog.
            let fill = surfaces::color(surfaces::recipe(p, SurfaceRole::Dialog).fill)
                .blend(surfaces::color(surfaces::recipe(p, SurfaceRole::Card).fill));
            let mut heading = div()
                .w(bounds.size.width)
                .h(px(VERSION_HEADER))
                .px_1()
                .bg(fill)
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(rgb(p.quiet))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text_lead(mark))
                .child(gpui::Text::new_inaccessible(label.into()))
                .into_any_element();
            heading.prepaint_as_root(
                point(bounds.left(), top),
                gpui::size(
                    gpui::AvailableSpace::MaxContent,
                    gpui::AvailableSpace::MaxContent,
                ),
                window,
                cx,
            );
            heading
        },
        |_, mut heading, window, cx| heading.paint(window, cx),
    )
    .absolute()
    .inset_2()
    .left_1()
    .right_1()
}

fn reading_page(height: Pixels) -> Pixels {
    (height - px(VERSION_HEADER)).max(px(1.))
}

/// Weight marks a change as well, so it never depends on color alone.
fn change_style(recipe: HighlightRecipe) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(surfaces::color(recipe.background)),
        color: Some(surfaces::color(recipe.foreground)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

/// Where to scroll so that a change `top` below the start of the content shows.
/// Stay at the start if it shows there. Otherwise keep one line above it.
fn change_offset(top: Pixels, line: Pixels, page: Pixels, limit: Pixels) -> Pixels {
    if top + line <= page {
        return px(0.);
    }
    let context = if reading_page(page) >= line * 3. {
        line
    } else {
        px(0.)
    };
    (px(VERSION_HEADER) + context - top).clamp(-limit, px(0.))
}

#[test]
fn stacked_headers_follow_their_own_card_through_the_transition() {
    let top = |start, end| header_top(px(start), px(end), px(100.));
    // Both versions are in view, then only the tail of the disk card.
    assert_eq!(top(-800., 160.), px(100.));
    assert_eq!(top(184., 1100.), px(184.));
    assert_eq!(top(-850., 110.), px(84.));
    assert_eq!(top(134., 1050.), px(134.));
    // The disk heading is gone before the draft pins.
    assert!(top(-900., 60.) + px(VERSION_HEADER) < px(100.));
    assert_eq!(top(84., 1000.), px(100.));
}

#[test]
fn far_down_change_clears_the_heading_and_paging_skips_no_text() {
    let line = px(24.);
    for height in [px(196.), px(494.)] {
        let change = px(VERSION_HEADER) + line * 54.;
        let limit = px(VERSION_HEADER) + line * 71. - height;
        let offset = change_offset(change, line, height, limit);
        assert_eq!(header_top(offset, offset + limit + height, px(0.)), px(0.));
        assert!(change + offset >= px(VERSION_HEADER) + line);
        assert!(change + offset + line <= height);
        let page = reading_page(height);
        let next = reading_offset("pagedown", px(0.), page, limit)
            .expect("Page Down returns a reading offset");
        assert_eq!(height + next, px(VERSION_HEADER));
        assert_eq!(reading_offset("pageup", next, page, limit), Some(px(0.)));
    }
}

#[test]
fn opening_shows_the_first_change_with_context_and_stays_put_when_it_fits() {
    let offset = |top, page| change_offset(px(top), px(20.), px(page), px(900.));
    assert_eq!(offset(80., 100.), px(0.));
    assert_eq!(offset(81., 100.), px(-35.));
    assert_eq!(offset(400., 50.), px(-374.));
    assert_eq!(offset(2_000., 100.), px(-900.));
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

#[test]
fn a_comparison_waits_for_either_end_of_composition() {
    use pell_views::{presentation::Presenter, window::Screen};
    for commit in [false, true] {
        let mut screen = Screen::Example(Presenter::untitled());
        let Screen::Example(p) = &mut screen else {
            unreachable!()
        };
        p.mark_source(&p.source_capture().expect("target"), None, "日", None)
            .expect("compose");
        assert!(composing(Some(&screen)));
        let Screen::Example(p) = &mut screen else {
            unreachable!()
        };
        let marked = p.source_capture().expect("mark");
        if commit {
            p.unmark_source(&marked).expect("commit");
        } else {
            p.cancel_source(&marked).expect("cancel");
        }
        assert_eq!(
            p.source_input().expect("input").text,
            if commit { "日" } else { "" }
        );
        assert!(!composing(Some(&screen)));
    }
}
