use super::Scene;
use gpui::{
    Canvas, HighlightStyle, Pixels, ScrollHandle, StyledText, TextLayout, canvas, fill, point, px,
    rgb,
};
use pell_design::appearance::HighlightTone;
use std::{cell::RefCell, ops::Range, rc::Rc};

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
    last_reported_y: Pixels,
    pending: Option<usize>,
    reveal_generation: usize,
}

struct Rendered {
    paragraphs: Vec<Paragraph>,
    y: Pixels,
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
        let current = self.scroll.offset().y;
        let floor = -self.scroll.max_offset().y;
        let page = (self.scroll.bounds().size.height - px(64.)).max(px(32.));
        let next = match key {
            "up" => current + px(24.),
            "down" => current - px(24.),
            "pageup" => current + page,
            "pagedown" => current - page,
            "home" => px(0.),
            "end" => floor,
            _ => return false,
        };
        let mut state = self.state.borrow_mut();
        state.pending = None;
        state.reveal_generation += 1;
        self.scroll
            .set_offset(point(px(0.), next.clamp(floor, px(0.))));
        true
    }

    pub(super) fn take_position(&self) -> Option<usize> {
        let mut state = self.state.borrow_mut();
        let scroll_y = self.scroll.offset().y;
        if state.pending.is_some() || scroll_y == state.last_reported_y {
            return None;
        }
        let rendered = state.rendered.as_ref()?;
        let visible_top = self.scroll.bounds().top() + rendered.guide - (scroll_y - rendered.y);
        let offset = rendered.position_at(visible_top);
        state.last_reported_y = scroll_y;
        offset
    }

    /// Sibling of the scroller so its paint can use the completed text layouts.
    pub(super) fn observe(
        &self,
        paragraphs: Vec<Paragraph>,
        guide: Pixels,
        match_line: Option<Pixels>,
    ) -> Canvas<()> {
        let scroll = self.scroll.clone();
        let viewport = self.state.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let mut state = viewport.borrow_mut();
                let y = scroll.offset().y;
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
                        let target_y = if offset == 0 {
                            px(0.)
                        } else {
                            let delta = reveal_delta(
                                at.y,
                                bounds.top() + guide,
                                bounds.bottom(),
                                match_line,
                            );
                            (y + delta).clamp(-scroll.max_offset().y, px(0.))
                        };
                        // Paint owns a coherent layout snapshot. Apply only if no
                        // scrolling or newer reveal intervenes before delivery.
                        if target_y != y {
                            let scroll = scroll.clone();
                            let viewport = viewport.clone();
                            let generation = state.reveal_generation;
                            window.defer(cx, move |window, _| {
                                let mut state = viewport.borrow_mut();
                                if scroll.offset().y == y && state.reveal_generation == generation {
                                    scroll.set_offset(point(px(0.), target_y));
                                    state.last_reported_y = target_y;
                                    window.refresh();
                                }
                            });
                        }
                    }
                    state.last_reported_y = y;
                }
                state.rendered = Some(Rendered {
                    paragraphs: paragraphs.clone(),
                    y,
                    guide,
                });
            },
        )
    }
}

impl Rendered {
    fn position_at(&self, y: Pixels) -> Option<usize> {
        self.paragraphs
            .iter()
            .find_map(|paragraph| {
                let bounds = paragraph.layout.bounds();
                if y >= bounds.bottom() {
                    return None;
                }
                if y <= bounds.top() {
                    return Some(paragraph.source.start);
                }
                let at = point(bounds.left(), y);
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
        let text = StyledText::new(text).with_highlights(
            self.scene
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
                }),
        );
        let layout = text.layout().clone();
        (text, Paragraph { source, layout })
    }

    pub(super) fn position_markers(&self) -> Canvas<()> {
        let view = self.scene.search.view();
        let length = view.text().len().max(1) as f32;
        let hits: Vec<_> = self.scene.search.highlights().collect();
        let palette = self.p;
        let viewport = self.scene.search.reading.state.clone();
        let scroll = self.scene.search.reading.scroll.clone();
        let anchor = view.anchor();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let state = viewport.borrow();
                let anchor = if scroll.offset().y == state.last_reported_y {
                    anchor
                } else {
                    state
                        .rendered
                        .as_ref()
                        .and_then(|rendered| {
                            rendered.position_at(scroll.bounds().top() + rendered.guide)
                        })
                        .unwrap_or(anchor)
                };
                let height = (bounds.size.height - px(4.)).max(px(0.));
                let at = |offset| bounds.origin + point(px(0.), height * (offset as f32 / length));
                for (range, current) in &hits {
                    let tone = if *current {
                        HighlightTone::Cool
                    } else {
                        HighlightTone::Warm
                    };
                    let recipe = palette.theme.highlight(tone);
                    window.paint_quad(fill(
                        gpui::Bounds::new(at(range.start), gpui::size(px(3.), px(3.))),
                        rgb(recipe.foreground.rgb),
                    ));
                }
                window.paint_quad(fill(
                    gpui::Bounds::new(at(anchor), gpui::size(px(5.), px(2.))),
                    rgb(palette.accent),
                ));
            },
        )
    }
}

fn intersect(fragment: &Range<usize>, hit: &Range<usize>) -> Option<Range<usize>> {
    let start = fragment.start.max(hit.start);
    let end = fragment.end.min(hit.end);
    (start < end).then(|| start - fragment.start..end - fragment.start)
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
