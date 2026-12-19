use crate::{Host, Palette, surfaces};
use gpui::{Context, Div, KeyDownEvent, Pixels, Role, ScrollEvent, Window, div, prelude::*, px};
use pell_design::BODY_SIZE;
use pell_views::gallery_review::Example;

const LINE_HEIGHT: f32 = 18.;
const FONT: &str = "monospace";

#[derive(Default)]
pub(super) struct Reader {
    first: usize,
}

impl Reader {
    pub(super) fn reset(&mut self) {
        self.first = 0;
    }

    fn move_to(&mut self, movement: Movement, lines: usize, visible: usize) {
        let last = lines.saturating_sub(visible);
        let first = self.first.min(last);
        self.first = match movement {
            Movement::Up => first.saturating_sub(1),
            Movement::Down => (first + 1).min(last),
            Movement::Previous => first.saturating_sub(visible),
            Movement::Next => (first + visible).min(last),
            Movement::Start => 0,
            Movement::End => last,
        };
    }
}

#[derive(Clone, Copy)]
enum Movement {
    Up,
    Down,
    Previous,
    Next,
    Start,
    End,
}

impl Movement {
    fn key(event: &KeyDownEvent) -> Option<Self> {
        if event.keystroke.modifiers.modified() {
            return None;
        }
        match event.keystroke.key.as_str() {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "pageup" => Some(Self::Previous),
            "pagedown" => Some(Self::Next),
            "home" => Some(Self::Start),
            "end" => Some(Self::End),
            _ => None,
        }
    }
}

pub(super) struct Text<'a> {
    pub label: &'static str,
    pub value: &'a str,
    pub width: Pixels,
    pub rows: usize,
    pub center_line: bool,
}

impl Host {
    pub(super) fn review_reader(
        &mut self,
        text: Text<'_>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let Text {
            label,
            value,
            width,
            rows,
            center_line,
        } = text;
        let value = value.strip_suffix('\n').unwrap_or(value);
        let mut run = window.text_style().to_run(value.len());
        run.font = gpui::font(FONT);
        let lines = window
            .text_system()
            .shape_text(
                value.to_owned().into(),
                px(BODY_SIZE),
                &[run],
                Some(width),
                None,
            )
            .map_or(1, |lines| {
                lines
                    .iter()
                    .map(|line| line.wrap_boundaries().len() + 1)
                    .sum::<usize>()
                    .max(1)
            });
        let visible = rows.min(lines);
        let scene = self.review.as_ref().expect("review scene");
        let first = scene.reader.first.min(lines - visible);
        let epoch = scene.epoch;
        // Keep a fixed width across shaping and painting. Page the clipped text
        // by complete line heights. The text node retains the full value.
        let viewport = div()
            .id("review-reading")
            .relative()
            .w(width)
            .h(px(LINE_HEIGHT * visible as f32))
            .overflow_hidden()
            .line_height(px(LINE_HEIGHT))
            .font_family(FONT)
            .text_size(px(BODY_SIZE))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(-LINE_HEIGHT * first as f32))
                    .w(width)
                    .child(gpui::text!(id = "review-text", value.to_owned())),
            );
        let header = super::row().justify_between().child(if rows == 1 {
            super::quiet(p, label).line_height(px(16.))
        } else {
            super::name(label)
        });
        let text_slot = |viewport| {
            div()
                .flex()
                .flex_col()
                .justify_center()
                .when(center_line, |slot| {
                    slot.min_h(px(pell_design::CONTROL_HEIGHT))
                })
                .child(viewport)
        };
        if lines <= rows {
            return super::stack()
                .gap(px(4.))
                .child(header)
                .child(text_slot(viewport));
        }

        let tab_navigation = self.tab_navigation;
        let focus = self.button_focus(("review-reading", 0), cx).clone();
        let key_focus = focus.clone();
        let cue = Example::reading_position(first + 1, first + visible, lines);
        let viewport = viewport
            .role(Role::Group)
            .aria_label(label)
            .aria_description(cue.clone())
            .focusable()
            .tab_stop(true)
            .track_focus(&focus)
            .when(tab_navigation, |panel| {
                panel.child(surfaces::focus_cue(&focus, 4., p.theme.focus_ring().stroke))
            })
            .on_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
                if key_focus.is_focused(window)
                    && let Some(movement) = Movement::key(event)
                    && host.page_review_text(epoch, movement, lines, visible, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(move |host, event: &ScrollEvent, window, cx| {
                let dy = event.delta.pixel_delta(window.line_height()).y;
                let movement = if dy > px(0.) {
                    Movement::Up
                } else {
                    Movement::Down
                };
                if dy != px(0.) && host.page_review_text(epoch, movement, lines, visible, cx) {
                    cx.stop_propagation();
                }
            }));
        super::stack()
            .gap(px(4.))
            .child(
                header.child(
                    div()
                        .id("review-reading-position")
                        .role(Role::Status)
                        .text_size(px(12.))
                        .text_color(gpui::rgb(p.quiet))
                        .a11y_synthetic_children(|b| {
                            b.parent_node().set_live(gpui::accesskit::Live::Polite)
                        })
                        .child(gpui::text!(id = "review-line-range", cue)),
                ),
            )
            .child(text_slot(viewport))
    }

    fn page_review_text(
        &mut self,
        epoch: u64,
        movement: Movement,
        lines: usize,
        visible: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let scene = self.review.as_mut().expect("review scene");
        if epoch != scene.epoch {
            return false;
        }
        scene.reader.move_to(movement, lines, visible);
        cx.notify();
        true
    }
}

#[test]
fn paging_reaches_the_last_whole_line_and_clamps_after_reflow() {
    let mut reader = Reader::default();
    reader.move_to(Movement::Next, 5, 2);
    assert_eq!(reader.first, 2);
    reader.move_to(Movement::Next, 5, 2);
    assert_eq!(reader.first, 3);
    reader.move_to(Movement::End, 2, 1);
    assert_eq!(reader.first, 1);
    reader.move_to(Movement::Start, 2, 1);
    assert_eq!(reader.first, 0);
}
