use super::{
    Action, Key, Scene,
    finder::Control,
    reading::{Paragraph, Reading},
};
use crate::{ButtonKind, Host, island};
use gpui::{
    Context, Div, Pixels, Role, Stateful, Task, Text, Window, div, point, prelude::*, px, rgb,
};
use pell_design::{
    CONTROL_HEIGHT,
    appearance::HighlightTone,
    placement::{GROUP, TOP},
};
use pell_views::presentation::gallery_find::{
    Summary,
    progress::{self, Example, Phase, Presentation, Progress},
};
use std::{ops::Range, time::Duration};

pub(super) const HEADER_WIDTH: f32 = 152.;
pub(super) const FOOTER_INSET: f32 = 12.;
pub(super) const FOOTER_GAP: f32 = 6.;
pub(super) const SUMMARY_TOP: f32 = 3.;
pub(super) const STATUS_LINE: f32 = 17.;
const RAW_LINE: f32 = 17.;
const RAW_COLUMNS: usize = 8;
const REVEAL_GAP: f32 = 8.;

fn visible_progress(progress: Progress, summary: Summary) -> Option<Progress> {
    if matches!(
        summary,
        Summary::Matches {
            count: 1,
            current: Some(1)
        }
    ) && progress.phase == Phase::Complete
    {
        return None;
    }
    (progress.phase != Phase::Idle).then_some(progress)
}

fn progress_action(phase: Phase) -> Option<&'static str> {
    match phase {
        Phase::Searching => Some(progress::CANCEL),
        Phase::Cancelled => Some(progress::RESTART),
        _ => None,
    }
}

pub(super) fn reading_bottom(viewport: Pixels, quick: Option<(f32, Option<Progress>)>) -> Pixels {
    let quick_height = quick.map_or(0., |(inset, progress)| {
        let status_height = progress.map_or(0., |progress| {
            let lines = if progress.phase == Phase::Complete {
                1.
            } else {
                2.
            };
            let action = progress_action(progress.phase).map_or(0., |_| CONTROL_HEIGHT);
            lines * STATUS_LINE + action
        });
        FOOTER_GAP + 2. * inset + CONTROL_HEIGHT + SUMMARY_TOP + 2. * STATUS_LINE + status_height
    });
    viewport - px(FOOTER_INSET + GROUP + quick_height + REVEAL_GAP)
}

#[derive(Default)]
pub(super) struct Large {
    pub(super) example: Example,
    pub(super) task: Option<Task<()>>,
}

pub(super) struct RawLayout {
    pub(super) top: Pixels,
    rows: Range<usize>,
}

impl Large {
    pub(super) fn is_raw(&self) -> bool {
        self.example.presentation() == Presentation::Raw
    }

    pub(super) fn raw_layout(&self, guide: Pixels, bottom: Pixels) -> Option<RawLayout> {
        if !self.is_raw() {
            return None;
        }
        let (start, bytes) = self.example.raw_page();
        let within = (self.example.view().anchor() - start).min(bytes.len() - 1);
        let rows = bytes.len().div_ceil(RAW_COLUMNS);
        // Move the block toward the header when space is tight. The heading
        // always takes the first line and the page retains its byte boundaries.
        let header_bottom = px(TOP + GROUP + 4.);
        let top = guide
            .min(bottom - px((rows + 1) as f32 * RAW_LINE))
            .max(header_bottom);
        let capacity = ((f32::from(bottom - top) / RAW_LINE).floor() as usize)
            .saturating_sub(1)
            .clamp(1, rows);
        let first = (within / RAW_COLUMNS + 1).saturating_sub(capacity);
        Some(RawLayout {
            top,
            rows: first..first + capacity,
        })
    }

    pub(super) fn can_toggle_search(&self) -> bool {
        matches!(
            self.example.progress().phase,
            Phase::Searching | Phase::Cancelled
        )
    }
}

impl super::Search {
    pub(super) fn visible_progress(&self) -> Option<Progress> {
        visible_progress(
            self.large.as_ref()?.example.progress(),
            self.view().summary(),
        )
    }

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
        self.reading.reveal(anchor);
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
        island(self.p).w_full().child(
            self.button(
                Key::LargePresentation,
                label,
                ButtonKind::Quiet,
                Action::LargePresentation,
            )
            .w_full()
            .child(label),
        )
    }

    pub(super) fn large_progress(&self) -> Option<Stateful<Div>> {
        let progress = self.scene.search.visible_progress()?;
        let (state, counts) = progress.lines()?;
        let label = progress.label();
        Some(
            div()
                .id("workspace-search-progress")
                .flex()
                .flex_col()
                .items_start()
                .flex_none()
                .w_full()
                .min_w_0()
                .px(px(12.))
                .text_size(px(pell_design::LABEL_SIZE))
                .line_height(px(STATUS_LINE))
                .text_color(rgb(self.p.quiet))
                .child(
                    div()
                        .id("workspace-search-progress-label")
                        .role(Role::Status)
                        .aria_label(label)
                        .w_full()
                        .min_w_0()
                        .child(div().child(Text::new_inaccessible(state.into())))
                        .children(
                            counts.map(|counts| div().child(Text::new_inaccessible(counts.into()))),
                        ),
                )
                .children(progress_action(progress.phase).map(|label| {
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

    pub(super) fn large_document(
        &self,
        paragraphs: &mut Vec<Paragraph>,
        raw: Option<&RawLayout>,
    ) -> Div {
        let large = self.scene.search.large.as_ref().expect("Large sample");
        let view = large.example.view();
        let text = div()
            .flex()
            .flex_col()
            .font_family("monospace")
            .text_size(px(13.))
            .line_height(px(18.));
        if let Some(raw) = raw {
            let (start, bytes) = large.example.raw_page();
            let anchor = view.anchor();
            let colors = self.p.theme.highlight(HighlightTone::Cool);
            let position = progress::raw_position(anchor);
            return text
                .line_height(px(RAW_LINE))
                .child(
                    div()
                        .id("workspace-raw-position")
                        .role(Role::Label)
                        .h(px(RAW_LINE))
                        .flex_none()
                        .aria_label(position.clone())
                        .aria_value(position.clone())
                        .text_color(rgb(self.p.quiet))
                        .child(Text::new_inaccessible(position.into())),
                )
                .children(
                    bytes
                        .chunks(RAW_COLUMNS)
                        .enumerate()
                        .skip(raw.rows.start)
                        .take(raw.rows.len())
                        .map(|(index, bytes)| {
                            let row_start = start + index * RAW_COLUMNS;
                            let offset = format!("{row_start:04X}");
                            let cells: Vec<_> =
                                bytes.iter().map(|byte| format!("{byte:02X}")).collect();
                            let row = format!("{offset} {}", cells.join(" "));
                            div()
                                .id(("workspace-raw-row", index))
                                .role(Role::Label)
                                .h(px(RAW_LINE))
                                .flex_none()
                                .aria_label(row.clone())
                                .aria_value(row)
                                .flex()
                                .child(
                                    div()
                                        .w(px(52.))
                                        .flex_none()
                                        .text_color(rgb(self.p.quiet))
                                        .child(Text::new_inaccessible(offset.into())),
                                )
                                .children(cells.into_iter().enumerate().map(|(index, cell)| {
                                    div()
                                        .w(px(23.))
                                        .flex_none()
                                        .text_center()
                                        .when(row_start + index == anchor, |cell| {
                                            cell.text_color(rgb(colors.foreground.rgb))
                                                .bg(rgb(colors.background.rgb))
                                        })
                                        .child(Text::new_inaccessible(cell.into()))
                                }))
                        }),
                );
        }
        let body = view.text();
        text.children(body.lines().map(|line| {
            let (line, layout) = self.search_text(body, line);
            paragraphs.push(layout);
            div().min_h(px(18.)).child(line)
        }))
    }
}

#[test]
fn compact_end_reveal_keeps_context_and_fits_the_raw_page_above_quick_find() {
    use pell_design::placement::{TOP, workspace};

    let active = Summary::Matches {
        count: 1,
        current: Some(1),
    };
    let complete = Progress {
        phase: Phase::Complete,
        scanned: 49152,
        total: 49152,
    };
    let progress = visible_progress(complete, active);
    assert!(progress.is_none());
    for (width, height) in [(430., 390.), (430., 420.65), (740., 540.)] {
        let guide = px(workspace::reading(width, width).top);
        assert!(guide >= px(TOP + GROUP + REVEAL_GAP));
        let bottom = reading_bottom(px(height), Some((5., progress)));
        assert!(guide + px(9. * RAW_LINE) <= bottom);

        let tail = super::reading::end_clearance(px(height), bottom);
        let last_line_bottom = px(1800.);
        let scroll = last_line_bottom + tail - px(height);
        assert!(f32::from(last_line_bottom - scroll - bottom).abs() < 0.01);
    }
}

#[test]
fn compact_reveal_band_accounts_for_two_progress_lines_and_the_action() {
    let viewport = px(390.);
    let searching = Progress {
        phase: Phase::Searching,
        scanned: 4096,
        total: 49152,
    };
    let simple = reading_bottom(viewport, Some((5., None)));
    let busy = reading_bottom(viewport, Some((5., Some(searching))));
    assert_eq!(simple - busy, px(2. * STATUS_LINE + CONTROL_HEIGHT));
    assert!(busy >= px(89. + 18. + REVEAL_GAP));
}

#[test]
fn cancelled_quick_find_reveals_the_boundary_byte_on_entry_navigation_and_resize() {
    let mut large = Large::default();
    let open = large.example.view().open_from_reading();
    large.example.activate(open).expect("open Quick Find");
    let target = large.example.view().target();
    assert!(large.example.set_query(&target, "tide"));
    let batch = large.example.work().expect("first batch").scan();
    assert!(large.example.deliver(batch));
    assert!(large.example.cancel());

    let second = large.example.view().previous().expect("last available hit");
    large.example.activate(second).expect("select boundary hit");
    let anchor = large.example.set_presentation(Presentation::Raw);
    assert_eq!(anchor, 4094);
    let (page_start, _) = large.example.raw_page();
    assert_eq!(page_start, 4032);
    let guide = px(89.);
    let progress = Some((5., Some(large.example.progress())));
    let band_bottom = |height| reading_bottom(px(height), progress);
    for (height, expected) in [(390., 2..8), (420., 0..8), (420.65, 0..8), (540., 0..8)] {
        let bottom = band_bottom(height);
        let raw = large.raw_layout(guide, bottom).expect("raw layout");
        assert_eq!(raw.rows, expected);
        assert!(raw.top >= px(TOP + GROUP + 4.));
        assert!(raw.top + px((raw.rows.len() + 1) as f32 * RAW_LINE) <= bottom);
        assert_eq!(page_start + (raw.rows.end - 1) * RAW_COLUMNS, 0x0FF8);
        assert!(raw.rows.contains(&((anchor - page_start) / RAW_COLUMNS)));
    }
    let next = large.example.view().next().expect("wrap to first hit");
    large.example.activate(next).expect("select first hit");
    assert_eq!(large.example.raw_page().0, 0);
    let raw = large
        .raw_layout(guide, band_bottom(390.))
        .expect("raw layout");
    assert_eq!(raw.rows, 0..6);
    let next = large.example.view().next().expect("boundary hit again");
    large
        .example
        .activate(next)
        .expect("select boundary hit again");
    assert_eq!(large.example.raw_page().0, page_start);
    let raw = large
        .raw_layout(guide, band_bottom(390.))
        .expect("raw layout");
    assert_eq!(raw.rows, 2..8);
    assert_eq!(page_start + raw.rows.start * RAW_COLUMNS, 0x0FD0);
    assert_eq!(
        large.example.set_presentation(Presentation::Wrapped),
        anchor
    );
}
