use crate::{Host, Palette, surfaces};
use gpui::{
    Context, Div, KeyDownEvent, Pixels, Role, ScrollEvent, Window, accesskit, div, prelude::*, px,
};
use pell_design::BODY_SIZE;
use pell_views::gallery_review::Example;
use std::ops::Range;

const LINE_HEIGHT: f32 = 18.;
const FONT: &str = "monospace";

fn wrapped_slices(text: &str, boundaries: impl IntoIterator<Item = usize>) -> Vec<&str> {
    // Glyph order may differ from UTF-8 order in bidirectional text.
    let mut ends: Vec<_> = boundaries
        .into_iter()
        .filter(|&end| end > 0 && end < text.len() && text.is_char_boundary(end))
        .collect();
    ends.sort_unstable();
    ends.dedup();
    ends.push(text.len());
    let mut start = 0;
    ends.into_iter()
        .map(|end| &text[std::mem::replace(&mut start, end)..end])
        .collect()
}

fn fit_slices<'a>(
    slices: impl IntoIterator<Item = &'a str>,
    mut fits: impl FnMut(&str) -> bool,
) -> Vec<&'a str> {
    let mut fitted = Vec::new();
    for slice in slices {
        if fits(slice) {
            fitted.push(slice);
            continue;
        }

        // A logical slice reconstructed from visual wrap offsets can reshape
        // wider. Search grapheme prefixes, keeping only measured fitting ends.
        let ends = Example::grapheme_ends(slice);
        let mut first = 0;
        let mut start = 0;
        while first < ends.len() {
            let mut end = first;
            let mut low = first + 1;
            let mut high = ends.len();
            while low < high {
                let mid = low + (high - low) / 2;
                if fits(&slice[start..ends[mid]]) {
                    end = mid;
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            // Always make progress, including for a single oversized grapheme.
            fitted.push(&slice[start..ends[end]]);
            start = ends[end];
            first = end + 1;
        }
    }
    fitted
}

fn text_value(value: &str) -> accesskit::Node {
    let mut node = accesskit::Node::new(Role::Label);
    node.set_value(value);
    node
}

#[derive(Default)]
pub(super) struct Reader {
    first: usize,
}

impl Reader {
    pub(super) fn reset(&mut self) {
        self.first = 0;
    }

    fn page(&self, lines: usize, rows: usize) -> Range<usize> {
        let visible = rows.min(lines);
        let first = self.first.min(lines - visible);
        first..first + visible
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
        let display = value.strip_suffix('\n').unwrap_or(value);
        let mut run = window.text_style().to_run(display.len());
        run.font = gpui::font(FONT);
        let shaped = window.text_system().shape_text(
            display.to_owned().into(),
            px(BODY_SIZE),
            std::slice::from_ref(&run),
            Some(width),
            None,
        );
        let visual_lines: Vec<_> = match &shaped {
            Ok(shaped) if !shaped.is_empty() => shaped
                .iter()
                .flat_map(|line| {
                    wrapped_slices(
                        &line.text,
                        line.wrap_boundaries().iter().map(|boundary| {
                            line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index
                        }),
                    )
                })
                .collect(),
            _ => display.split('\n').collect(),
        };
        let measure = |line: &str, size| {
            let mut run = run.clone();
            run.len = line.len();
            window
                .text_system()
                .shape_line(line.to_owned().into(), size, &[run], None)
                .width
        };
        let fit_width = (width - px(1. / window.scale_factor())).max(px(1.));
        let visual_lines = fit_slices(visual_lines, |line| {
            measure(line, px(BODY_SIZE)) <= fit_width
        });
        let lines = visual_lines.len();
        let scene = self.review.as_ref().expect("review scene");
        let page = scene.reader.page(lines, rows);
        let first = page.start;
        let visible = page.len();
        let epoch = scene.epoch;
        // Only mount the selected whole lines. No translated multi-line layout
        // can drift against a clipped viewport at fractional display scales.
        let accessible = text_value(value);
        let viewport = div()
            .id("review-reading")
            .relative()
            .role(Role::Group)
            .aria_label(label)
            .a11y_synthetic_children(move |builder| {
                let id = builder.synthetic_node_id(0);
                builder.push_child(id, accessible.clone());
            })
            .w(width)
            .flex()
            .flex_col()
            .line_height(px(LINE_HEIGHT))
            .font_family(FONT)
            .text_size(px(BODY_SIZE))
            .children(visual_lines[page].iter().map(|line| {
                // A fallback font may draw an indivisible cluster wider than
                // the pane. Fit that cluster without discarding any of it.
                let measured = measure(line, px(BODY_SIZE));
                let font_size = if measured > fit_width {
                    px(BODY_SIZE * (fit_width / measured))
                } else {
                    px(BODY_SIZE)
                };
                div()
                    .flex_none()
                    .min_h(px(LINE_HEIGHT))
                    .whitespace_nowrap()
                    .text_size(font_size)
                    .child(gpui::Text::new_inaccessible((*line).to_owned().into()))
            }));
        let header = super::row().justify_between().child(if rows == 1 {
            super::quiet(p, label).line_height(px(16.))
        } else {
            super::name(label)
        });
        let text_slot = |viewport: gpui::AnyElement| {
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
                .child(text_slot(viewport.into_any_element()));
        }

        let tab_navigation = self.tab_navigation;
        let focus = self.button_focus(super::READING, cx).clone();
        let key_focus = focus.clone();
        let cue = Example::reading_position(first + 1, first + visible, lines);
        let viewport = viewport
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
        let viewport = self.review_reveal(super::READING, viewport);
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
            .child(text_slot(viewport.into_any_element()))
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
fn mixed_direction_rows_are_remeasured_and_keep_the_final_sentinel() {
    let tail = " END";
    let body = "Latin אבגדהוזחטיכלמנסעפצקרשת ".repeat(12);
    let text = format!("{body}{tail}");
    let visual_offsets = [body.len(), "Latin ".len()];
    let candidates = wrapped_slices(&text, visual_offsets);
    // Model independent reshaping with a larger Hebrew glyph advance.
    let measure = |line: &str| {
        line.chars()
            .map(|ch| if ch.is_ascii() { 1 } else { 2 })
            .sum::<usize>()
    };
    let width = 12;
    assert!(candidates.iter().any(|slice| measure(slice) > width));
    let rows = fit_slices(candidates, |slice| measure(slice) <= width);
    assert!(rows.iter().all(|slice| measure(slice) <= width));
    assert_eq!(rows.concat(), text);
    let mut reader = Reader::default();
    reader.move_to(Movement::End, rows.len(), 1);
    assert_eq!(&rows[reader.page(rows.len(), 1)], &[tail]);
    assert_eq!(text_value(&text).value(), Some(text.as_str()));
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

#[test]
fn end_selects_only_the_tail_of_a_long_wrapped_value() {
    // Recorded Windows 110 DPI repro: 799 characters over 16 visual rows.
    // Supply byte boundaries here to exercise selection independently of font fallback.
    let tail = "TAIL-END-29E.";
    let value = format!("{}{tail}", "x".repeat(799 - tail.len()));
    let lines = wrapped_slices(&value, (1..=15).map(|row| row * 52));
    let mut reader = Reader::default();
    reader.move_to(Movement::End, lines.len(), 1);
    assert_eq!(&lines[reader.page(lines.len(), 1)], &[&value[780..]]);
    assert!(lines[reader.first].ends_with(tail));
    assert_eq!(text_value(&value).value(), Some(value.as_str()));
}

#[test]
fn wrapped_unicode_slices_preserve_the_original_utf8() {
    let value = "é界🙂e\u{301}尾";
    let boundaries = [8, 2, 5, 5, 6, 12];
    let lines = wrapped_slices(value, boundaries);
    assert_eq!(lines, ["é", "界", "🙂e\u{301}", "尾"]);
    assert_eq!(lines.concat(), value);
}
