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

/// The lines and command that the row shows while it searches.
pub(super) fn progress_height(progress: Option<Progress>) -> f32 {
    progress.map_or(0., |progress| {
        let lines = if progress.phase == Phase::Complete {
            1.
        } else {
            2.
        };
        let action = progress_action(progress.phase).map_or(0., |_| CONTROL_HEIGHT);
        lines * STATUS_LINE + action
    })
}

/// Where text stops above the footer.
pub(super) fn reading_bottom(viewport: Pixels) -> Pixels {
    viewport - px(FOOTER_INSET + GROUP + REVEAL_GAP)
}

/// Where a line that the reader goes to can start, below the Find row.
pub(super) fn reading_top(guide: Pixels, find: Option<Pixels>) -> Pixels {
    find.map_or(guide, |bottom| guide.max(bottom + px(REVEAL_GAP)))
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

    /// `find` is the lower edge of the Find row while it is open.
    pub(super) fn raw_layout(
        &self,
        guide: Pixels,
        find: Option<Pixels>,
        bottom: Pixels,
    ) -> Option<RawLayout> {
        if !self.is_raw() {
            return None;
        }
        let (start, bytes) = self.example.raw_page();
        let within = (self.example.view().anchor() - start).min(bytes.len() - 1);
        let rows = bytes.len().div_ceil(RAW_COLUMNS);
        // Move the block toward the header, or the row below it, when space is
        // tight. The heading always takes the first line and the page retains
        // its byte boundaries.
        let above = reading_top(px(TOP + GROUP + 4.), find);
        let top = guide
            .min(bottom - px((rows + 1) as f32 * RAW_LINE))
            .max(above);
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
                self.match_scroll().set_offset(point(px(0.), px(0.)));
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
fn compact_end_reveal_keeps_context_and_fits_the_raw_page_below_find() {
    use pell_design::placement::workspace;

    let active = Summary::Matches {
        count: 1,
        current: Some(1),
    };
    let complete = Progress {
        phase: Phase::Complete,
        scanned: 49152,
        total: 49152,
    };
    assert!(visible_progress(complete, active).is_none());
    for (width, height) in [(430., 390.), (430., 420.65), (740., 540.)] {
        let guide = reading_top(px(workspace::reading(width, width).top), Some(px(93.)));
        assert!(guide >= px(93. + REVEAL_GAP));
        let bottom = reading_bottom(px(height));
        assert!(guide + px(9. * RAW_LINE) <= bottom);

        let tail = super::reading::end_clearance(px(height), bottom);
        let last_line_bottom = px(1800.);
        let scroll = last_line_bottom + tail - px(height);
        assert!(f32::from(last_line_bottom - scroll - bottom).abs() < 0.01);
    }
}

#[test]
fn compact_reveals_clear_the_progress_lines_and_their_command() {
    let searching = Progress {
        phase: Phase::Searching,
        scanned: 4096,
        total: 49152,
    };
    assert_eq!(progress_height(None), 0.);
    let busy = progress_height(Some(searching));
    assert_eq!(busy, 2. * STATUS_LINE + CONTROL_HEIGHT);
    let top = reading_top(px(89.), Some(px(93. + busy)));
    assert_eq!(top, px(93. + busy + REVEAL_GAP));
    assert!(top + px(2. * RAW_LINE) <= reading_bottom(px(390.)));
    assert_eq!(reading_top(px(89.), None), px(89.));
}

#[test]
fn restarting_a_cancelled_search_returns_local_matches_to_the_top() {
    let mut search = super::finder::Search::new();
    search.id = Some(pell_views::presentation::gallery_documents::DocumentId::HarborNotes);
    let mut large = Large::default();
    let open = large.example.view().open_from_reading();
    large.example.activate(open).expect("open Find");
    let target = large.example.view().target();
    assert!(large.example.set_query(&target, "tide"));
    let batch = large.example.work().expect("first batch").scan();
    assert!(large.example.deliver(batch));
    search.large = Some(large);
    search.list = true;
    assert!(search.lists());
    let scrolled = point(px(0.), px(-69.));
    search.match_scroll().set_offset(scrolled);
    assert!(search.toggle_search(Phase::Searching));
    assert_eq!(search.match_scroll().offset(), scrolled);
    assert!(search.toggle_search(Phase::Cancelled));
    assert_eq!(search.match_scroll().offset(), point(px(0.), px(0.)));
}

#[test]
fn cancelled_find_reveals_the_boundary_byte_on_entry_navigation_and_resize() {
    let mut large = Large::default();
    let open = large.example.view().open_from_reading();
    large.example.activate(open).expect("open Find");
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
    let find = Some(px(93. + progress_height(Some(large.example.progress()))));
    let shown = |large: &Large, height| {
        let bottom = reading_bottom(px(height));
        let raw = large.raw_layout(guide, find, bottom).expect("raw layout");
        assert!(raw.top >= reading_top(px(0.), find));
        assert!(raw.top + px((raw.rows.len() + 1) as f32 * RAW_LINE) <= bottom);
        raw.rows
    };
    for height in [340., 390., 420., 420.65, 540.] {
        let rows = shown(&large, height);
        assert!(rows.contains(&((anchor - page_start) / RAW_COLUMNS)));
        assert_eq!(page_start + (rows.end - 1) * RAW_COLUMNS, 0x0FF8);
    }
    // A short window drops the first rows of the page, not the match.
    assert!(shown(&large, 340.).start > 0);
    assert_eq!(shown(&large, 540.), 0..8);

    let next = large.example.view().next().expect("wrap to first hit");
    large.example.activate(next).expect("select first hit");
    assert_eq!(large.example.raw_page().0, 0);
    assert_eq!(shown(&large, 340.).start, 0);
    let next = large.example.view().next().expect("boundary hit again");
    large
        .example
        .activate(next)
        .expect("select boundary hit again");
    assert_eq!(large.example.raw_page().0, page_start);
    assert_eq!(
        large.example.set_presentation(Presentation::Wrapped),
        anchor
    );
}
