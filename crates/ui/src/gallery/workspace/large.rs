use super::{
    Action, Key, Scene,
    finder::Control,
    reading::{Paragraph, Reading},
};
use crate::{ButtonKind, Host, island};
use gpui::{
    Context, Div, HighlightStyle, Role, Stateful, StyledText, Task, Window, div, point, prelude::*,
    px, rgb,
};
use pell_design::appearance::HighlightTone;
use pell_views::presentation::gallery_find::progress::{self, Example, Phase, Presentation};
use std::{fmt::Write as _, time::Duration};

#[derive(Default)]
pub(super) struct Large {
    pub(super) example: Example,
    pub(super) task: Option<Task<()>>,
}

impl Large {
    pub(super) fn is_raw(&self) -> bool {
        self.example.presentation() == Presentation::Raw
    }

    pub(super) fn can_toggle_search(&self) -> bool {
        matches!(
            self.example.progress().phase,
            Phase::Searching | Phase::Cancelled
        )
    }
}

impl super::Search {
    pub(super) fn toggle_raw(&mut self) {
        self.report_viewport();
        let Some(large) = &mut self.large else {
            return;
        };
        let presentation = if large.is_raw() {
            Presentation::Wrapped
        } else {
            Presentation::Raw
        };
        let anchor = large.example.set_presentation(presentation);
        self.reading = Reading::new();
        if presentation == Presentation::Wrapped {
            self.reading.reveal(anchor);
        }
    }

    pub(super) fn toggle_search(&mut self, phase: Phase) -> bool {
        let Some(large) = &mut self.large else {
            return false;
        };
        if large.example.progress().phase != phase {
            return false;
        }
        match phase {
            Phase::Searching => large.example.cancel(),
            Phase::Cancelled => {
                if !large.example.restart() {
                    return false;
                }
                self.wrapped = false;
                self.panel.scroll.set_offset(point(px(0.), px(0.)));
                true
            }
            _ => false,
        }
    }

    pub(super) fn update_large_task(&mut self, window: &Window, cx: &Context<Host>) {
        let Some(large) = &mut self.large else {
            return;
        };
        large.task = large.example.work().map(|mut work| {
            let executor = cx.background_executor().clone();
            cx.spawn_in(window, async move |host, cx| {
                loop {
                    // Yield between batches so the synthetic progress and partial hits
                    // remain visible long enough to inspect or cancel.
                    executor.timer(Duration::from_millis(250)).await;
                    let batch = executor.spawn(async move { work.scan() }).await;
                    let next = host.update_in(cx, |host, _, cx| {
                        let large = host.workspace.as_mut()?.search.large.as_mut()?;
                        if !large.example.deliver(batch) {
                            return None;
                        }
                        cx.notify();
                        large.example.work()
                    });
                    let Ok(Some(next)) = next else {
                        break;
                    };
                    work = next;
                }
            })
        });
    }

    pub(super) fn reveal(&self, offset: usize) {
        if self.large.as_ref().is_some_and(Large::is_raw) {
            self.reading.scroll.set_offset(point(px(0.), px(0.)));
        } else {
            self.reading.reveal(offset);
        }
    }
}

impl Scene<'_, '_> {
    pub(super) fn large_sample(&self) -> Stateful<Div> {
        let selected = self.scene.sample.is_none();
        self.button(
            Key::Large,
            progress::SAMPLE,
            if selected {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            },
            Action::Large,
        )
        .aria_selected(selected)
        .child(progress::SAMPLE)
    }

    pub(super) fn large_presentation(&self) -> Div {
        let large = self.scene.search.large.as_ref().expect("Large sample");
        let raw = large.is_raw();
        let label = if raw {
            progress::RETURN_TO_TEXT
        } else {
            Presentation::Raw.label()
        };
        island(self.p).child(
            self.button(
                Key::LargePresentation,
                label,
                ButtonKind::Quiet,
                Action::LargePresentation,
            )
            .child(label),
        )
    }

    pub(super) fn large_progress(&self) -> Option<Stateful<Div>> {
        let large = self.scene.search.large.as_ref()?;
        let progress = large.example.progress();
        if progress.phase == Phase::Idle {
            return None;
        }
        let label = progress.label();
        let toggle = match progress.phase {
            Phase::Searching => Some(progress::CANCEL),
            Phase::Cancelled => Some(progress::RESTART),
            _ => None,
        };
        Some(
            div()
                .id("workspace-search-progress")
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(3.))
                .px(px(6.))
                .text_size(px(pell_design::LABEL_SIZE))
                .text_color(rgb(self.p.quiet))
                .child(
                    div()
                        .id("workspace-search-progress-label")
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .child(label),
                )
                .children(toggle.map(|label| {
                    self.button(
                        Control::SearchProgress.into(),
                        label,
                        ButtonKind::Quiet,
                        Action::LargeSearch(progress.phase),
                    )
                    .child(label)
                })),
        )
    }

    pub(super) fn large_document(&self, paragraphs: &mut Vec<Paragraph>) -> Div {
        let large = self.scene.search.large.as_ref().expect("Large sample");
        let view = large.example.view();
        let text = div()
            .flex()
            .flex_col()
            .font_family("monospace")
            .text_size(px(13.))
            .line_height(px(18.));
        if large.is_raw() {
            let (start, bytes) = large.example.raw_page();
            let anchor = view.anchor();
            let colors = self.p.theme.highlight(HighlightTone::Cool);
            return text
                .child(
                    div()
                        .text_color(rgb(self.p.quiet))
                        .child(progress::raw_position(anchor)),
                )
                .children(bytes.chunks(8).enumerate().map(|(index, bytes)| {
                    let row_start = start + index * 8;
                    let mut row = format!("{row_start:04X}  ");
                    for byte in bytes {
                        write!(row, "{byte:02X} ").expect("write byte into string");
                    }
                    let selected = anchor
                        .checked_sub(row_start)
                        .filter(|&offset| offset < bytes.len())
                        .map(|offset| 6 + offset * 3);
                    StyledText::new(row).with_highlights(selected.map(|index| {
                        (
                            index..index + 2,
                            HighlightStyle {
                                color: Some(rgb(colors.foreground.rgb).into()),
                                background_color: Some(rgb(colors.background.rgb).into()),
                                ..Default::default()
                            },
                        )
                    }))
                }));
        }
        let body = view.text();
        text.children(body.lines().map(|line| {
            let (line, layout) = self.search_text(body, line);
            paragraphs.push(layout);
            div().min_h(px(18.)).child(line)
        }))
    }
}
