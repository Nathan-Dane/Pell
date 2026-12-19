use super::Insets;
use crate::{ControlId, Host, Palette, heading};
use gpui::{Bounds, Context, Div, FontWeight, Pixels, Size, Stateful, Window, div, prelude::*, px};
use pell_design::{NOTE_LINE_HEIGHT, NOTE_SIZE};
use pell_views::presentation::Line;

const TASK_FOCUS_GAP: f32 = 4.;

#[derive(PartialEq)]
pub(crate) struct NoteFocus {
    id: ControlId,
    size: Size<Pixels>,
    insets: Insets,
}

fn reveal_task(task: Bounds<Pixels>, client: Bounds<Pixels>, insets: Insets) -> Pixels {
    let top = client.top() + insets.above;
    let last_top = client.bottom() - insets.below - task.size.height;
    task.top().clamp(top, last_top.max(top)) - task.top()
}

impl Host {
    pub(super) fn note(
        &mut self,
        p: Palette,
        lines: Vec<Line>,
        insets: Insets,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut page = div()
            .flex()
            .flex_col()
            .text_size(px(NOTE_SIZE))
            .line_height(px(NOTE_LINE_HEIGHT))
            .px(insets.side)
            .pt(insets.start)
            .pb(insets.end);
        let mut focused = None;
        for (index, line) in lines.into_iter().enumerate() {
            page = match line {
                Line::Heading(title) => page.child(
                    heading(title)
                        .mb_3()
                        .line_height(px(40.))
                        .text_size(px(32.))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
                Line::Task(item) => {
                    if item.activation.is_some()
                        && self.button_focus(item.id, cx).is_focused(window)
                    {
                        focused = Some((
                            index,
                            NoteFocus {
                                id: item.id,
                                size: window.viewport_size(),
                                insets,
                            },
                        ));
                    }
                    page.child(
                        self.tracked_button(p, item, None, cx)
                            // Keep the checkbox flush with prose in every focus state.
                            .pl(px(TASK_FOCUS_GAP))
                            .ml(px(-2. - TASK_FOCUS_GAP))
                            .flex_none(),
                    )
                }
                Line::Paragraph(i, text) => {
                    page.child(div().mb_3().child(gpui::text!(id = ("paragraph", i), text)))
                }
            };
        }
        // Reveal only on focus or geometry changes, leaving wheel reading alone.
        let previous = self.note_focus.take();
        if let Some((index, focus)) = focused {
            if previous.as_ref() != Some(&focus) {
                let scroll = self.note_scroll.clone();
                page = page.on_children_prepainted(move |children, window, _| {
                    let delta = reveal_task(children[index], scroll.bounds(), insets);
                    if delta != px(0.) {
                        let mut offset = scroll.offset();
                        offset.y += delta;
                        scroll.set_offset(offset);
                        window.request_animation_frame();
                    }
                });
            }
            self.note_focus = Some(focus);
        }
        div()
            .id("note-viewport")
            .track_scroll(&self.note_scroll)
            .size_full()
            .overflow_y_scroll()
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{document_insets, status};
    use super::*;
    use gpui::size;

    #[test]
    fn note_task_reveal_clears_both_islands() {
        let client = Bounds::new(gpui::point(px(0.), px(0.)), size(px(430.), px(390.)));
        let width = client.size.width.into();
        let mut lower = status::lower(width, 220., None, false, false);
        // Feedback and disclosure measured to three 16 px lines.
        status::grow_document(&mut lower, 48.);
        let insets = document_insets(width, true, lower);
        assert_eq!(insets.below, px(86.));
        let delta = |y| {
            reveal_task(
                Bounds::new(gpui::point(px(16.), px(y)), size(px(180.), px(32.))),
                client,
                insets,
            )
        };
        assert_eq!(delta(20.), px(47.));
        assert_eq!(delta(200.), px(0.));
        assert_eq!(delta(320.), px(-48.));
    }
}
