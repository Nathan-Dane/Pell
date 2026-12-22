use super::{Insets, passive_clearance};
use crate::{ControlId, Host, Palette, heading};
use gpui::{
    Bounds, Context, Div, FontWeight, Pixels, ScrollHandle, Size, Stateful, Window, div,
    prelude::*, px, rgb,
};
use pell_design::{NOTE_LINE_HEIGHT, NOTE_SIZE};
use pell_views::presentation::{Line, State};
use std::{cell::Cell, rc::Rc};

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

fn note_page(insets: Insets) -> Div {
    div()
        .flex()
        .flex_col()
        .text_size(px(NOTE_SIZE))
        .line_height(px(NOTE_LINE_HEIGHT))
        .px(insets.side)
        .pt(insets.start)
        .pb(insets.end)
}

fn title_style<E: Styled>(heading: E) -> E {
    heading
        .mb_3()
        .line_height(px(40.))
        .text_size(px(32.))
        .font_weight(FontWeight::SEMIBOLD)
}

fn passive_task_row() -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(10.))
        .min_h(px(pell_design::CONTROL_HEIGHT))
        .pl(px(TASK_FOCUS_GAP))
        .border_2()
        .border_color(gpui::transparent_black())
        .ml(px(-2. - TASK_FOCUS_GAP))
}

impl Host {
    pub(super) fn note_paint_only(
        &self,
        p: Palette,
        lines: Vec<Line>,
        insets: Insets,
        caption: Option<Bounds<Pixels>>,
        viewport: Bounds<Pixels>,
        backdrop_offset: Rc<Cell<Option<Pixels>>>,
    ) -> Stateful<Div> {
        let rows = lines.into_iter().map(|line| match line {
            Line::Heading(title) => {
                title_style(div()).child(gpui::Text::new_inaccessible(title.into()))
            }
            Line::Paragraph(_, text) => div()
                .mb_3()
                .child(gpui::Text::new_inaccessible(text.into())),
            Line::Task(item) => {
                let done = matches!(item.state, State::Checked(true));
                passive_task_row()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .mt(px((NOTE_LINE_HEIGHT - 16.) / 2.))
                            .text_size(px(12.))
                            .line_height(px(14.))
                            .rounded(px(
                                p.theme.shape.control_radius * (5. / pell_design::CONTROL_RADIUS)
                            ))
                            .border_1()
                            .border_color(rgb(p.accent))
                            .when(done, |el| {
                                el.bg(rgb(p.accent))
                                    .text_color(rgb(p.on_accent))
                                    .child(gpui::Text::new_inaccessible("✓".into()))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .when(done, |el| el.text_color(rgb(p.quiet)).line_through())
                            .child(gpui::Text::new_inaccessible(item.label.into())),
                    )
            }
        });
        // GPUI clamps this private offset against the newly laid-out rows.
        // Overflow hidden retains the offset without registering scroll input.
        let scroll = ScrollHandle::new();
        scroll.set_offset(self.note_scroll.offset());
        let shift_for = move |offset| {
            passive_clearance(
                caption,
                viewport,
                insets.side,
                viewport.top() + insets.start + offset,
            )
        };
        let shift = shift_for(backdrop_offset.get().unwrap_or_else(|| scroll.offset().y));
        let measured = scroll.clone();
        div()
            .on_children_prepainted(move |_, window, _| {
                let offset = measured.offset().y;
                backdrop_offset.set(Some(offset));
                if shift_for(offset) != shift {
                    window.request_animation_frame();
                }
            })
            .id("note-backdrop")
            .absolute()
            .left_0()
            .top(shift)
            .track_scroll(&scroll)
            .size_full()
            .overflow_hidden()
            .child(crate::viewport::clip_note(note_page(insets).children(rows)))
    }

    pub(super) fn note(
        &mut self,
        p: Palette,
        lines: Vec<Line>,
        insets: Insets,
        pane: Size<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut page = note_page(insets);
        let mut focused = None;
        for (index, line) in lines.into_iter().enumerate() {
            page = match line {
                Line::Heading(title) => page.child(title_style(heading(title))),
                Line::Task(item) => {
                    if item.activation.is_some()
                        && self.button_focus(item.id, cx).is_focused(window)
                    {
                        focused = Some((
                            index,
                            NoteFocus {
                                id: item.id,
                                size: pane,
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
            .child(crate::viewport::clip_note(page))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{document_insets, status};
    use super::*;
    use gpui::size;

    #[test]
    fn passive_task_keeps_the_live_row_height_and_focus_inset() {
        let mut row = passive_task_row();
        let style = row.style();
        assert_eq!(
            style.min_size.height,
            Some(px(pell_design::CONTROL_HEIGHT).into())
        );
        assert_eq!(style.padding.left, Some(px(TASK_FOCUS_GAP).into()));
        assert_eq!(style.margin.left, Some(px(-2. - TASK_FOCUS_GAP).into()));
    }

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
