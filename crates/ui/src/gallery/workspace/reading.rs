use super::{Action, FindControl, Scene, docs};
use gpui::{
    Bounds, Canvas, ClickEvent, Div, HighlightStyle, MouseButton, Pixels, Point, ScrollHandle,
    Stateful, StyledText, TextLayout, UnderlineStyle, canvas, div, fill, point, prelude::*, px,
    rgb,
};
use pell_design::appearance::HighlightTone;
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Control {
    Edit,
    SelectPassage,
    Wrap,
    ZoomIn,
    ZoomOut,
    ResetZoom,
}

impl Control {
    pub(super) const ALL: [Self; 6] = [
        Self::Edit,
        Self::SelectPassage,
        Self::Wrap,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ResetZoom,
    ];

    pub(super) fn project(self, search: &super::Search) -> Option<(&'static str, bool, Command)> {
        let view = search.view();
        let state = view.reading_state();
        Some(match self {
            Self::Edit => (
                docs::SIMULATE_EDIT,
                false,
                Command::Edit(view.revision_target()?),
            ),
            Self::SelectPassage => (
                if state.selection().is_some() {
                    docs::CLEAR_READING_SELECTION
                } else {
                    docs::SELECT_PASSAGE
                },
                false,
                Command::SelectPassage,
            ),
            Self::Wrap => (docs::WRAP_LINES, search.wrap, Command::Wrap),
            Self::ZoomIn if state.zoom() != state.zoom().larger() => {
                (docs::ZOOM_IN, false, Command::ZoomIn)
            }
            Self::ZoomOut if state.zoom() != state.zoom().smaller() => {
                (docs::ZOOM_OUT, false, Command::ZoomOut)
            }
            Self::ResetZoom if state.zoom() != Default::default() => {
                (docs::RESET_ZOOM, false, Command::ResetZoom)
            }
            _ => return None,
        })
    }
}

#[derive(Clone)]
pub(super) enum Command {
    Edit(super::finder::copy::reading::RevisionTarget),
    SelectPassage,
    Wrap,
    ZoomIn,
    ZoomOut,
    ResetZoom,
}

pub(super) struct Reading {
    pub(super) scroll: ScrollHandle,
    state: Rc<RefCell<Viewport>>,
}

pub(super) fn end_clearance(viewport: Pixels, bottom: Pixels) -> Pixels {
    // At full scroll, the final line ends at the lower edge of the reading area.
    (viewport - bottom).max(px(0.))
}

pub(super) fn quick_find_reveal_guide(guide: Pixels, quick_top: Pixels, line: Pixels) -> Pixels {
    guide.min((quick_top - line).max(px(0.)))
}

fn reveal_delta(y: Pixels, top: Pixels, bottom: Pixels, line: Option<Pixels>) -> Pixels {
    let target = line.map_or(top, |line| y.clamp(top, (bottom - line).max(top)));
    target - y
}

#[test]
fn compact_match_reveal_scrolls_only_until_the_whole_line_is_visible() {
    let (top, bottom, line) = (px(85.), px(225.), Some(px(28.)));
    assert_eq!(reveal_delta(px(130.), top, bottom, line), px(0.));
    assert_eq!(reveal_delta(px(210.), top, bottom, line), px(-13.));
    assert_eq!(reveal_delta(px(75.), top, bottom, line), px(10.));
}

#[test]
fn compact_warning_reveal_keeps_a_whole_match_line_above_quick_find() {
    let compact_height = px(320.);
    let warning_band = px(50.);
    let quick_top = super::large::reading_bottom(compact_height - warning_band, Some((5., None)));
    let line = px(28.);
    let guide = quick_find_reveal_guide(px(130.), quick_top, line);
    assert!(guide < px(130.));
    assert_eq!(guide + line, quick_top);
    assert_eq!(
        compact_height - warning_band - end_clearance(compact_height - warning_band, guide),
        guide
    );
}

#[derive(Default)]
struct Viewport {
    rendered: Option<Rendered>,
    last_reported: Point<Pixels>,
    pending: Option<usize>,
    reveal_generation: usize,
}

struct Rendered {
    paragraphs: Vec<Paragraph>,
    position: Point<Pixels>,
    guide: Pixels,
}

#[derive(Clone)]
pub(super) struct Paragraph {
    source: Range<usize>,
    layout: TextLayout,
}

impl Reading {
    pub(super) fn new() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            state: Rc::default(),
        }
    }

    pub(super) fn reveal(&self, offset: usize) {
        let mut state = self.state.borrow_mut();
        state.pending = Some(offset);
        state.reveal_generation += 1;
    }

    pub(super) fn scroll_key(&self, key: &str) -> bool {
        let current = self.scroll.offset();
        let horizontal = self.scroll.max_offset().x;
        if horizontal > px(0.) && matches!(key, "left" | "right") {
            let mut state = self.state.borrow_mut();
            state.pending = None;
            state.reveal_generation += 1;
            let step = if key == "left" { px(24.) } else { px(-24.) };
            self.scroll.set_offset(point(
                (current.x + step).clamp(-horizontal, px(0.)),
                current.y,
            ));
            return true;
        }
        let floor = -self.scroll.max_offset().y;
        let page = (self.scroll.bounds().size.height - px(64.)).max(px(32.));
        let next = match key {
            "up" => current.y + px(24.),
            "down" => current.y - px(24.),
            "pageup" => current.y + page,
            "pagedown" => current.y - page,
            "home" => px(0.),
            "end" => floor,
            _ => return false,
        };
        let mut state = self.state.borrow_mut();
        state.pending = None;
        state.reveal_generation += 1;
        self.scroll
            .set_offset(point(self.scroll.offset().x, next.clamp(floor, px(0.))));
        true
    }

    pub(super) fn take_position(&self) -> Option<usize> {
        let mut state = self.state.borrow_mut();
        let position = self.scroll.offset();
        let offset = state.unreported_position(position, self.scroll.bounds())?;
        state.last_reported = position;
        Some(offset)
    }

    /// Sibling of the scroller so its paint can use the completed text layouts.
    pub(super) fn observe(
        &self,
        paragraphs: Vec<Paragraph>,
        guide: Pixels,
        complete_line: bool,
        horizontal: bool,
        current_match: Option<Range<usize>>,
    ) -> Canvas<()> {
        let scroll = self.scroll.clone();
        let viewport = self.state.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let mut state = viewport.borrow_mut();
                let position = scroll.offset();
                let y = position.y;
                if let Some(offset) = state.pending.take() {
                    let paragraph = paragraphs
                        .iter()
                        .find(|paragraph| offset <= paragraph.source.end);
                    if let Some(paragraph) = paragraph
                        && let Some(at) = paragraph
                            .layout
                            .position_for_index(offset.saturating_sub(paragraph.source.start))
                    {
                        let bounds = scroll.bounds();
                        let hit = current_match.as_ref().filter(|hit| {
                            (offset == hit.start || offset == hit.end)
                                && paragraph.source.start <= hit.start
                                && hit.end <= paragraph.source.end
                        });
                        let line_height = paragraph.layout.line_height();
                        let line_y = hit
                            .and_then(|hit| {
                                // At a wrap boundary, the byte at the start of the hit can
                                // map to the trailing edge of the preceding line.
                                paragraph
                                    .layout
                                    .position_for_index(hit.start + 1 - paragraph.source.start)
                            })
                            .map_or(at.y, |start| start.y);
                        let target_y = if offset == 0 {
                            px(0.)
                        } else {
                            let delta = reveal_delta(
                                line_y,
                                bounds.top() + guide,
                                bounds.bottom(),
                                complete_line.then_some(line_height),
                            );
                            (y + delta).clamp(-scroll.max_offset().y, px(0.))
                        };
                        let target_x = if horizontal {
                            let delta = if let Some(hit) = hit
                                && let Some(start) = paragraph
                                    .layout
                                    .position_for_index(hit.start - paragraph.source.start)
                                && let Some(end) = paragraph
                                    .layout
                                    .position_for_index(hit.end - paragraph.source.start)
                            {
                                reveal_span_delta(start.x, end.x, bounds.left(), bounds.right())
                            } else {
                                bounds.left() - at.x
                            };
                            (position.x + delta).clamp(-scroll.max_offset().x, px(0.))
                        } else {
                            position.x
                        };
                        let target = point(target_x, target_y);
                        // Paint owns a coherent layout snapshot. Apply only if no
                        // scrolling or newer reveal intervenes before delivery.
                        if target != position {
                            let scroll = scroll.clone();
                            let viewport = viewport.clone();
                            let generation = state.reveal_generation;
                            window.defer(cx, move |window, _| {
                                let mut state = viewport.borrow_mut();
                                if scroll.offset() == position
                                    && state.reveal_generation == generation
                                {
                                    scroll.set_offset(target);
                                    state.last_reported = target;
                                    window.refresh();
                                }
                            });
                        }
                    }
                    state.last_reported = position;
                }
                state.rendered = Some(Rendered {
                    paragraphs: paragraphs.clone(),
                    position,
                    guide,
                });
            },
        )
    }
}

impl Viewport {
    fn unreported_position(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Option<usize> {
        let (rendered, at) = self.unreported_point(position, bounds)?;
        rendered.position_at(at)
    }

    fn unreported_point(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Option<(&Rendered, Point<Pixels>)> {
        if self.pending.is_some() || position == self.last_reported {
            return None;
        }
        let rendered = self.rendered.as_ref()?;
        let at = bounds.origin + point(px(0.), rendered.guide) - (position - rendered.position);
        Some((rendered, at))
    }
}

impl Rendered {
    fn position_at(&self, at: Point<Pixels>) -> Option<usize> {
        self.paragraphs
            .iter()
            .find_map(|paragraph| {
                let bounds = paragraph.layout.bounds();
                if at.y >= bounds.bottom() {
                    return None;
                }
                let at = point(at.x.max(bounds.left()), at.y.max(bounds.top()));
                let within = paragraph
                    .layout
                    .index_for_position(at)
                    .unwrap_or_else(|index| index);
                Some(paragraph.source.start + within.min(paragraph.source.len()))
            })
            .or_else(|| self.paragraphs.last().map(|last| last.source.end))
    }
}

impl Scene<'_, '_> {
    pub(super) fn search_text(
        &self,
        body: &'static str,
        text: &'static str,
    ) -> (StyledText, Paragraph) {
        // Every fragment is a slice of the same immutable document.
        let start = text.as_ptr() as usize - body.as_ptr() as usize;
        let source = start..start + text.len();
        let selection = self
            .shows_document_find()
            .then(|| self.scene.search.view().reading_state().selection())
            .flatten()
            .and_then(|selection| {
                let (a, b) = (selection.anchor.byte, selection.head.byte);
                intersect(&source, &(a.min(b)..a.max(b)))
            });
        let hits = self
            .scene
            .search
            .highlights()
            .filter(|_| self.shows_document_find())
            .filter_map(|(hit, current)| {
                let range = intersect(&source, &hit)?;
                let tone = if current {
                    HighlightTone::Cool
                } else {
                    HighlightTone::Warm
                };
                let colors = self.p.theme.highlight(tone);
                Some((
                    range,
                    HighlightStyle {
                        color: Some(rgb(colors.foreground.rgb).into()),
                        background_color: Some(rgb(colors.background.rgb).into()),
                        ..Default::default()
                    },
                ))
            });
        let text = StyledText::new(text);
        let text = match selection {
            Some(selection) => text.with_highlights(overlay_selection(
                hits,
                selection,
                rgb(self.p.accent).into(),
            )),
            None => text.with_highlights(hits),
        };
        let layout = text.layout().clone();
        (text, Paragraph { source, layout })
    }

    pub(super) fn position_markers(&self) -> Stateful<Div> {
        let view = self.scene.search.view();
        let length = view.text().len().max(1) as f32;
        let hits = Rc::new(view.hits().collect::<Vec<_>>());
        let painted_hits = hits.clone();
        let palette = self.p;
        let viewport = self.scene.search.reading.state.clone();
        let scroll = self.scene.search.reading.scroll.clone();
        let anchor = view.anchor();
        let rail = Rc::new(Cell::new(None));
        let paint_rail = rail.clone();
        let marks = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                paint_rail.set(Some(bounds));
                let state = viewport.borrow();
                let anchor = state
                    .unreported_position(scroll.offset(), scroll.bounds())
                    .unwrap_or(anchor);
                let at = |offset| point(bounds.left() + px(10.), marker_y(bounds, length, offset));
                for hit in painted_hits.iter() {
                    let tone = if hit.current {
                        HighlightTone::Cool
                    } else {
                        HighlightTone::Warm
                    };
                    let recipe = palette.theme.highlight(tone);
                    window.paint_quad(fill(
                        gpui::Bounds::new(at(hit.range.start), gpui::size(px(3.), px(3.))),
                        rgb(recipe.foreground.rgb),
                    ));
                }
                window.paint_quad(fill(
                    gpui::Bounds::new(
                        at(anchor) - point(px(7.), px(0.)),
                        gpui::size(px(5.), px(2.)),
                    ),
                    rgb(palette.accent),
                ));
            },
        )
        .size_full();
        let epoch = self.scene.epoch;
        div()
            .id("reading-markers")
            .child(marks)
            .when(!hits.is_empty(), |rail_element| {
                rail_element.on_click(self.cx.listener(move |host, event, window, cx| {
                    let ClickEvent::Mouse(click) = event else {
                        return;
                    };
                    let Some(bounds) = rail.get() else { return };
                    if click.up.button != MouseButton::Left || !bounds.contains(&click.up.position)
                    {
                        return;
                    }
                    if let Some(hit) = nearest_marker(&hits, bounds, length, click.up.position.y) {
                        host.workspace_action(
                            epoch,
                            FindControl::Marker.into(),
                            Action::Find(hit.select.clone()),
                            window,
                            cx,
                        );
                    }
                }))
            })
    }
}

fn reveal_span_delta(start: Pixels, end: Pixels, left: Pixels, right: Pixels) -> Pixels {
    let (start, end) = (start.min(end), start.max(end));
    left.max(start - (end - right).max(px(0.))) - start
}

fn marker_y(bounds: Bounds<Pixels>, length: f32, offset: usize) -> Pixels {
    bounds.top() + (bounds.size.height - px(4.)).max(px(0.)) * (offset as f32 / length)
}

fn nearest_marker(
    hits: &[super::finder::copy::Hit],
    bounds: Bounds<Pixels>,
    length: f32,
    y: Pixels,
) -> Option<&super::finder::copy::Hit> {
    hits.iter()
        .map(|hit| {
            (
                hit,
                (f32::from(y - marker_y(bounds, length, hit.range.start)) - 1.5).abs(),
            )
        })
        .filter(|(_, distance)| *distance <= 6.)
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(hit, _)| hit)
}

fn overlay_selection(
    hits: impl Iterator<Item = (Range<usize>, HighlightStyle)>,
    selection: Range<usize>,
    ink: gpui::Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    // StyledText needs ordered, non-overlapping runs. Split the hit where the
    // independent selection starts or ends so both cues survive the overlap.
    let mut runs = Vec::new();
    let underline = Some(UnderlineStyle {
        thickness: px(2.),
        color: Some(ink),
        wavy: false,
    });
    let mut cursor = selection.start;
    for (hit, style) in hits {
        let gap_end = hit.start.min(selection.end);
        if cursor < gap_end {
            runs.push((
                cursor..gap_end,
                HighlightStyle {
                    underline,
                    ..Default::default()
                },
            ));
        }
        let start = hit.start.max(selection.start);
        let end = hit.end.min(selection.end);
        if start < end {
            if hit.start < start {
                runs.push((hit.start..start, style));
            }
            runs.push((start..end, HighlightStyle { underline, ..style }));
            if end < hit.end {
                runs.push((end..hit.end, style));
            }
        } else {
            runs.push((hit, style));
        }
        cursor = cursor.max(end);
    }
    if cursor < selection.end {
        runs.push((
            cursor..selection.end,
            HighlightStyle {
                underline,
                ..Default::default()
            },
        ));
    }
    runs
}

fn intersect(fragment: &Range<usize>, hit: &Range<usize>) -> Option<Range<usize>> {
    let start = fragment.start.max(hit.start);
    let end = fragment.end.min(hit.end);
    (start < end).then(|| start - fragment.start..end - fragment.start)
}

#[test]
fn marker_click_picks_the_displayed_hit_and_back_restores_the_live_anchor() {
    use super::finder::copy::{Finder, HARBOR_NOTES};

    let mut find = Finder::new(HARBOR_NOTES);
    find.bind_reading(HARBOR_NOTES, None);
    let open = find.view().open_from_reading();
    find.activate(open).expect("open Find");
    let target = find.view().target();
    assert!(find.set_query(&target, "tide"));
    let pane = Bounds::new(point(px(54.), px(89.)), gpui::size(px(300.), px(180.)));
    let state = Viewport {
        rendered: Some(Rendered {
            paragraphs: Vec::new(),
            position: point(px(0.), px(0.)),
            guide: px(0.),
        }),
        ..Viewport::default()
    };
    assert!(
        state
            .unreported_point(point(px(0.), px(0.)), pane)
            .is_none()
    );
    let (_, point_at) = state
        .unreported_point(point(px(-40.), px(0.)), pane)
        .expect("horizontal-only pan reported");
    // Fixed-width ASCII geometry isolates the scroll translation from font shaping.
    let panned_byte = (f32::from(point_at.x - pane.left()) / 10.) as usize;
    assert_eq!(point_at.y, pane.top());
    assert_eq!(panned_byte, 4);
    let viewport = find.begin_viewport_report();
    assert!(find.record_reading(&viewport, panned_byte, None, Default::default()));

    let bounds = Bounds::new(point(px(0.), px(90.)), gpui::size(px(16.), px(250.)));
    let length = find.view().text().len() as f32;
    let hits: Vec<_> = find.view().hits().collect();
    let second = hits[1].range.start;
    assert!(nearest_marker(&hits, bounds, length, bounds.bottom()).is_none());
    let marker = nearest_marker(
        &hits,
        bounds,
        length,
        marker_y(bounds, length, second) + px(1.),
    )
    .expect("second displayed marker");
    assert_eq!(
        find.activate(marker.select.clone()).expect("jump").reveal,
        Some(second)
    );
    let back = find.view().back().expect("Back to live viewport");
    assert_eq!(find.activate(back).expect("Back").reveal, Some(panned_byte));
}

#[test]
fn article_reveal_keeps_visible_lines_still_and_clears_the_popup() {
    let top = px(97.);
    let line = px(30.);
    for bottom in [px(285.), px(530.)] {
        assert_eq!(reveal_delta(top + px(20.), top, bottom, Some(line)), px(0.));
        assert_eq!(
            reveal_delta(bottom - line + px(10.), top, bottom, Some(line)),
            px(-10.)
        );
        assert_eq!(reveal_delta(top - px(8.), top, bottom, Some(line)), px(8.));
    }
    for right in [px(285.), px(520.)] {
        assert_eq!(reveal_span_delta(px(80.), px(110.), px(54.), right), px(0.));
        assert_eq!(
            reveal_span_delta(right - px(10.), right + px(20.), px(54.), right),
            px(-20.)
        );
        assert_eq!(reveal_span_delta(px(34.), px(78.), px(54.), right), px(20.));
    }
}

#[test]
fn selection_underline_and_current_match_share_the_overlap() {
    let hit = HighlightStyle {
        background_color: Some(rgb(0x151515).into()),
        ..Default::default()
    };
    let runs = overlay_selection(
        [(2..6, hit), (9..12, hit)].into_iter(),
        4..10,
        rgb(0xabcdef).into(),
    );
    assert_eq!(
        runs.iter()
            .map(|(range, _)| range.clone())
            .collect::<Vec<_>>(),
        [2..4, 4..6, 6..9, 9..10, 10..12]
    );
    assert!(runs[1].1.underline.is_some());
    assert_eq!(runs[1].1.background_color, hit.background_color);
    assert!(runs[2].1.background_color.is_none());
}

#[test]
fn match_ranges_map_into_each_rendered_fragment() {
    assert_eq!(intersect(&(10..20), &(8..13)), Some(0..3));
    assert_eq!(intersect(&(10..20), &(18..22)), Some(8..10));
    assert_eq!(intersect(&(10..20), &(8..10)), None);
}

#[test]
fn compact_quick_find_leaves_scroll_room_to_reveal_the_final_line() {
    let viewport = px(390.);
    let geometry = pell_design::placement::workspace::reading(430., 430.);
    let guide = px(geometry.top);
    let line_height = px(1.57 * geometry.text);
    let tail = end_clearance(viewport, guide);
    let last_line = px(290.);
    let last_line_bottom = last_line + line_height;
    let max_scroll = last_line_bottom + tail - viewport;
    let reveal_scroll = last_line - guide;
    assert!(max_scroll >= reveal_scroll);
    assert!(guide + line_height < viewport - px(170.));
    let line_at_full_scroll = last_line - max_scroll;
    assert!(line_at_full_scroll > px(0.));
    assert!((f32::from(last_line_bottom - max_scroll - guide)).abs() < 0.01);
}
