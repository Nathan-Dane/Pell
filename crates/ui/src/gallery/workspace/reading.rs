use super::{Action, FindControl, Scene, docs};
use gpui::{
    App, Bounds, Canvas, ClickEvent, ContentMask, Div, Element, ElementId, GlobalElementId,
    HighlightStyle, InspectorElementId, LayoutId, MouseButton, Pixels, Point, ScrollHandle, Size,
    Stateful, StyledText, TextLayout, UnderlineStyle, Window, WrappedLineLayout, canvas, div, fill,
    point, prelude::*, px, rgb,
};
use pell_design::appearance::HighlightTone;
use pell_views::tool::Tool;
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Control {
    Edit,
    Undo,
    SelectPassage,
    Wrap,
    ZoomIn,
    ZoomOut,
    ResetZoom,
}

impl Control {
    pub(super) const ALL: [Self; 7] = [
        Self::Edit,
        Self::Undo,
        Self::SelectPassage,
        Self::Wrap,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ResetZoom,
    ];

    /// Changes that only exist to fill the sample have no icon.
    pub(super) fn tool(self) -> Option<Tool> {
        match self {
            Self::Undo => Some(Tool::Undo),
            Self::Wrap => Some(Tool::WrapLines),
            Self::ZoomIn => Some(Tool::ZoomIn),
            Self::ZoomOut => Some(Tool::ZoomOut),
            Self::ResetZoom => Some(Tool::ResetZoom),
            Self::Edit | Self::SelectPassage => None,
        }
    }

    pub(super) fn project(self, search: &super::Search) -> Option<(&'static str, bool, Command)> {
        let view = search.view();
        let state = view.reading_state();
        Some(match self {
            Self::Edit => (
                if matches!(search.id, Some(super::DocumentId::Recovered(_))) {
                    docs::SIMULATE_RECOVERED_EDIT
                } else {
                    docs::SIMULATE_EDIT
                },
                false,
                Command::Edit(view.revision_target()?),
            ),
            Self::Undo => (
                super::library::en::UNDO_RECOVERED_EDIT,
                false,
                Command::Undo(view.undo_target()?),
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
    Undo(super::finder::copy::reading::RevisionTarget),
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

pub(super) fn scroll_margin(scroll: &ScrollHandle, delta: Point<Pixels>, horizontal: bool) -> bool {
    let delta = if !horizontal {
        point(px(0.), if delta.y == px(0.) { delta.x } else { delta.y })
    } else if delta.x.abs() > delta.y.abs() {
        point(delta.x, px(0.))
    } else {
        point(px(0.), delta.y)
    };
    let max = scroll.max_offset();
    let current = scroll.offset();
    let next = current + delta;
    let next = point(next.x.clamp(-max.x, px(0.)), next.y.clamp(-max.y, px(0.)));
    if next == current {
        return false;
    }
    scroll.set_offset(next);
    true
}

/// Keep text in layout while omitting lines cut by either edge of the reading clip.
pub(super) struct WholeLines {
    text: StyledText,
    layout: TextLayout,
}

impl WholeLines {
    pub(super) fn new(text: StyledText) -> Self {
        Self {
            layout: text.layout().clone(),
            text,
        }
    }
}

impl Element for WholeLines {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        self.text.id()
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.text.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .prepaint(id, inspector, bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = window.content_mask().bounds;
        let mask = partial_line_mask(self.layout.bounds(), visible, self.layout.line_height());
        window.with_content_mask(mask.map(|bounds| ContentMask { bounds }), |window| {
            self.text
                .paint(id, inspector, bounds, layout, prepaint, window, cx);
        });
    }
}

fn partial_line_mask(
    text: Bounds<Pixels>,
    mut visible: Bounds<Pixels>,
    line: Pixels,
) -> Option<Bounds<Pixels>> {
    if line <= px(0.) || (visible.top() <= text.top() && visible.bottom() >= text.bottom()) {
        return None;
    }
    let rows = |y: Pixels| f32::from(y - text.top()) / f32::from(line);
    let top = if visible.top() > text.top() {
        text.top() + line * (rows(visible.top()) - 0.001).ceil()
    } else {
        visible.top()
    };
    let bottom = if visible.bottom() < text.bottom() {
        text.top() + line * (rows(visible.bottom()) + 0.001).floor()
    } else {
        visible.bottom()
    };
    visible.origin.y = top;
    visible.size.height = (bottom - top).max(px(0.));
    Some(visible)
}

pub(super) fn end_clearance(viewport: Pixels, bottom: Pixels) -> Pixels {
    // At full scroll, the final line ends at the lower edge of the reading area.
    (viewport - bottom).max(px(0.))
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

#[derive(Default)]
struct Viewport {
    rendered: Option<Rendered>,
    last_reported: Point<Pixels>,
    pending: Option<RevealPosition>,
    back: Option<BackPosition>,
    /// Where the text stood when Find opened.
    origin: Option<BackPosition>,
    scrollable: bool,
    reveal_generation: usize,
}

struct RevealPosition {
    offset: usize,
    /// Bring the line to the top, even if it is on screen already.
    top: bool,
    back: Option<BackPosition>,
}

#[derive(Clone, Copy)]
struct BackPosition {
    anchor: usize,
    offset: Point<Pixels>,
    viewport: Size<Pixels>,
    extent: Point<Pixels>,
}

impl BackPosition {
    fn restore(
        self,
        anchor: usize,
        viewport: Size<Pixels>,
        extent: Point<Pixels>,
    ) -> Option<Point<Pixels>> {
        (self.anchor == anchor && self.viewport == viewport && self.extent == extent)
            .then_some(self.offset)
    }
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
        state.pending = Some(RevealPosition {
            offset,
            top: false,
            back: None,
        });
        state.reveal_generation += 1;
    }

    fn position(&self, state: &Viewport, anchor: usize) -> Option<BackPosition> {
        (state.rendered.is_some() && state.pending.is_none()).then(|| BackPosition {
            anchor,
            offset: self.scroll.offset(),
            viewport: self.scroll.bounds().size,
            extent: self.scroll.max_offset(),
        })
    }

    /// Go to a heading, with its section below it.
    pub(super) fn reveal_top(&self, offset: usize) {
        self.reveal(offset);
        if let Some(pending) = &mut self.state.borrow_mut().pending {
            pending.top = true;
        }
    }

    /// Whether the last layout had more text than room.
    pub(super) fn scrollable(&self) -> bool {
        self.state.borrow().scrollable
    }

    /// Where scrolling took the reader since the position was last recorded.
    pub(super) fn moved_to(&self) -> Option<usize> {
        self.state
            .borrow()
            .unreported_position(self.scroll.offset(), self.scroll.bounds())
    }

    pub(super) fn at_end(&self) -> bool {
        let y = self.scroll.offset().y;
        y < px(0.) && y <= -self.scroll.max_offset().y
    }

    pub(super) fn remember_back(&self, anchor: usize) {
        let mut state = self.state.borrow_mut();
        state.back = self.position(&state, anchor);
    }

    pub(super) fn remember_origin(&self, anchor: usize) {
        let mut state = self.state.borrow_mut();
        state.origin = self.position(&state, anchor);
    }

    pub(super) fn forget_origin(&self) {
        self.state.borrow_mut().origin = None;
    }

    #[cfg(test)]
    pub(super) fn begin_at(&self, anchor: usize) {
        self.state.borrow_mut().origin = Some(BackPosition {
            anchor,
            offset: Point::default(),
            viewport: Size::default(),
            extent: Point::default(),
        });
    }

    #[cfg(test)]
    pub(super) fn pending_offset(&self) -> Option<usize> {
        self.state
            .borrow()
            .pending
            .as_ref()
            .map(|reveal| reveal.offset)
    }

    #[cfg(test)]
    pub(super) fn has_origin(&self) -> bool {
        self.state.borrow().origin.is_some()
    }

    /// Put the text back exactly where it stood when Find opened, if the reader
    /// is still at the same place. Results beside it can have wrapped it anew.
    pub(super) fn restore_origin(&self, anchor: usize) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(origin) = state.origin.take().filter(|origin| origin.anchor == anchor) else {
            return false;
        };
        state.pending = Some(RevealPosition {
            offset: anchor,
            top: false,
            back: Some(origin),
        });
        state.reveal_generation += 1;
        true
    }

    pub(super) fn restore_back(&self, offset: usize) {
        let mut state = self.state.borrow_mut();
        let back = state.back.take();
        state.pending = Some(RevealPosition {
            offset,
            top: false,
            back,
        });
        state.reveal_generation += 1;
    }

    pub(super) fn forget_back_position(&self) {
        self.state.borrow_mut().back = None;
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
        // Deliberate scrolling can stay on the same byte within a partial line.
        state.origin = None;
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
        reveal_span: Option<Range<usize>>,
        snap_lines: bool,
    ) -> Canvas<()> {
        let scroll = self.scroll.clone();
        let viewport = self.state.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let mut state = viewport.borrow_mut();
                let position = scroll.offset();
                let y = position.y;
                if let Some(RevealPosition {
                    offset,
                    top: at_top,
                    back,
                }) = state.pending.take()
                {
                    let paragraph = paragraphs
                        .iter()
                        .find(|paragraph| offset <= paragraph.source.end);
                    if let Some(paragraph) = paragraph
                        && let Some(at) = paragraph
                            .layout
                            .position_for_index(offset.saturating_sub(paragraph.source.start))
                    {
                        let bounds = scroll.bounds();
                        let hit = reveal_span.as_ref().filter(|hit| {
                            (offset == hit.start || offset == hit.end)
                                && paragraph.source.start <= hit.start
                                && hit.end <= paragraph.source.end
                        });
                        let line_height = paragraph.layout.line_height();
                        let (line_y, reveal_height) = hit
                            .and_then(|hit| paragraph.hit_span(hit))
                            .map_or((at.y, line_height), |(top, height)| {
                                let available = bounds.size.height - guide;
                                (
                                    top,
                                    if height <= available {
                                        height
                                    } else {
                                        line_height
                                    },
                                )
                            });
                        let target_y = if offset == 0 {
                            px(0.)
                        } else {
                            let top = bounds.top() + guide;
                            let bottom = bounds.bottom();
                            let delta = reveal_delta(
                                line_y,
                                top,
                                bottom,
                                (complete_line && !at_top).then_some(reveal_height),
                            )
                            .clamp(-scroll.max_offset().y - y, -y);
                            let mut snapped = delta;
                            if snap_lines {
                                let edge = top - delta;
                                if let Some(first) = paragraphs.iter().find(|p| {
                                    let text = p.layout.bounds();
                                    text.top() < edge && edge < text.bottom()
                                }) {
                                    snapped = snap_reveal(
                                        delta,
                                        edge,
                                        first.layout.bounds().top(),
                                        first.layout.line_height(),
                                        (top - line_y).max(-scroll.max_offset().y - y)
                                            ..=(bottom - line_y - reveal_height).min(-y),
                                    );
                                }
                            }
                            y + snapped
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
                        let target = back
                            .and_then(|back| back.restore(offset, bounds.size, scroll.max_offset()))
                            .unwrap_or_else(|| point(target_x, target_y));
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
                // Only a finished layout tells whether the text needs a ruler.
                let scrollable = scroll.max_offset().y > px(0.);
                if std::mem::replace(&mut state.scrollable, scrollable) != scrollable {
                    window.defer(cx, |window, _| window.refresh());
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

fn snap_reveal(
    delta: Pixels,
    edge: Pixels,
    paragraph_top: Pixels,
    line: Pixels,
    allowed: std::ops::RangeInclusive<Pixels>,
) -> Pixels {
    if line <= px(0.) {
        return delta;
    }
    let row = f32::from(edge - paragraph_top) / f32::from(line);
    [row.floor(), row.ceil()]
        .map(|row| delta + (edge - paragraph_top - line * row))
        .into_iter()
        .filter(|candidate| allowed.contains(candidate))
        .min_by(|a, b| f32::from((*a - delta).abs()).total_cmp(&f32::from((*b - delta).abs())))
        .unwrap_or(delta)
}

#[test]
fn article_reveal_snaps_past_a_partial_top_line_only_if_the_target_still_fits() {
    let snap = |allowed| snap_reveal(px(0.), px(102.), px(90.), px(26.), allowed);
    assert_eq!(snap(px(-20.)..=px(0.)), px(-14.));
    assert_eq!(snap(px(-12.)..=px(15.)), px(12.));
    assert_eq!(snap(px(-10.)..=px(10.)), px(0.));
    let text = Bounds::new(point(px(0.), px(90.)), gpui::size(px(300.), px(78.)));
    let clip = Bounds::new(point(px(0.), px(102.)), gpui::size(px(300.), px(52.)));
    let whole = partial_line_mask(text, clip, px(26.)).expect("mask both partial edges");
    assert_eq!(whole.top(), px(116.));
    assert_eq!(whole.bottom(), px(142.));
}

#[test]
fn back_falls_back_to_the_byte_anchor_after_reflow() {
    let back = BackPosition {
        anchor: 18,
        offset: point(px(-48.), px(-13.)),
        viewport: gpui::size(px(360.), px(180.)),
        extent: point(px(580.), px(240.)),
    };
    assert_eq!(back.restore(19, back.viewport, back.extent), None);
    assert_eq!(
        back.restore(18, gpui::size(px(361.), px(180.)), back.extent),
        None
    );
    assert_eq!(
        back.restore(18, gpui::size(px(360.), px(181.)), back.extent),
        None
    );
    assert_eq!(
        back.restore(18, back.viewport, point(px(580.), px(241.))),
        None
    );
    let reading = Reading::new();
    reading.state.borrow_mut().back = Some(back);
    reading.forget_back_position();
    reading.restore_back(back.anchor);
    let reveal = reading
        .state
        .borrow_mut()
        .pending
        .take()
        .expect("byte reveal");
    assert_eq!(reveal.offset, back.anchor);
    assert!(reveal.back.is_none());
}

#[test]
fn a_heading_goes_to_the_top_and_a_match_only_into_view() {
    let reading = Reading::new();
    reading.reveal_top(40);
    let top = |reading: &Reading| {
        let pending = reading.state.borrow_mut().pending.take();
        pending.map(|reveal| (reveal.offset, reveal.top))
    };
    assert_eq!(top(&reading), Some((40, true)));
    reading.reveal(40);
    assert_eq!(top(&reading), Some((40, false)));
    let (guide, bottom) = (px(100.), px(300.));
    assert_eq!(reveal_delta(px(180.), guide, bottom, None), px(-80.));
    assert_eq!(reveal_delta(px(180.), guide, bottom, Some(px(26.))), px(0.));
    assert!(!reading.scrollable());
    assert!(!reading.at_end());
}

#[test]
fn cancelling_after_a_temporary_reflow_restores_the_partial_line() {
    for reflow_on_close in [false, true] {
        let mut scene = super::finder::search_scene("e");
        let origin = BackPosition {
            anchor: scene.search.view().anchor(),
            offset: point(px(-12.), px(-50.)),
            viewport: gpui::size(px(734.), px(240.)),
            extent: point(px(120.), px(450.)),
        };
        scene.search.reading.state.borrow_mut().origin = Some(origin);
        super::finder::show_results(&mut scene);
        scene.search.place_text(true);
        scene.close_find();
        scene.search.place_text(reflow_on_close);
        let pending = scene
            .search
            .reading
            .state
            .borrow_mut()
            .pending
            .take()
            .expect("restore");
        let back = pending.back.expect("original scroll");
        assert_eq!(
            back.restore(pending.offset, origin.viewport, origin.extent),
            Some(origin.offset)
        );
    }
}

#[test]
fn closing_find_restores_the_exact_scroll_only_at_the_same_place() {
    let origin = BackPosition {
        anchor: 18,
        offset: point(px(0.), px(-13.)),
        viewport: gpui::size(px(360.), px(180.)),
        extent: point(px(0.), px(240.)),
    };
    let reading = Reading::new();
    assert!(!reading.restore_origin(18));
    reading.state.borrow_mut().origin = Some(origin);
    // Wrapping the text anew forgets Back, not where Find began.
    reading.forget_back_position();
    assert!(reading.restore_origin(18));
    let reveal = reading.state.borrow_mut().pending.take();
    let reveal = reveal.expect("pending restore");
    let back = reveal.back.expect("exact position");
    assert_eq!(
        back.restore(reveal.offset, origin.viewport, origin.extent),
        Some(origin.offset)
    );
    // It applies once, and not after the reader scrolled.
    assert!(!reading.restore_origin(18));
    reading.state.borrow_mut().origin = Some(origin);
    assert!(!reading.restore_origin(40));
}

impl Viewport {
    fn unreported_position(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Option<usize> {
        let (rendered, at) = self.unreported_point(position, bounds)?;
        let visible_bottom = at.y + bounds.size.height - rendered.guide;
        rendered.position_at(
            at,
            (position.x < px(0.)).then_some((bounds.size.width, visible_bottom)),
        )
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
    fn position_at(&self, at: Point<Pixels>, panned: Option<(Pixels, Pixels)>) -> Option<usize> {
        let mut visible = self
            .paragraphs
            .iter()
            .filter(|paragraph| paragraph.layout.bounds().bottom() > at.y);
        if let Some((width, bottom)) = panned {
            for paragraph in visible.clone() {
                let bounds = paragraph.layout.bounds();
                if bounds.top() >= bottom {
                    break;
                }
                let line_y = (at.y - bounds.top()).max(px(0.));
                let line_height = paragraph.layout.line_height();
                let row = (f32::from(line_y) / f32::from(line_height)) as usize;
                let layouts = paragraph.layout.line_layouts();
                if let Some(line) = layouts.get(row)
                    && line.wrap_width.is_none()
                    && line.width() > width
                    && bounds.top() + line_height * (row + 1) <= bottom + px(0.01)
                {
                    let line_start: usize =
                        layouts.iter().take(row).map(|line| line.len() + 1).sum();
                    let byte = projected_byte(line, at.x - bounds.left());
                    return Some(paragraph.source.start + line_start + byte);
                }
            }
        }
        visible
            .next()
            .map(|paragraph| {
                let bounds = paragraph.layout.bounds();
                let at = point(at.x.max(bounds.left()), at.y.max(bounds.top()));
                let within = paragraph
                    .layout
                    .index_for_position(at)
                    .unwrap_or_else(|index| index);
                paragraph.source.start + within.min(paragraph.source.len())
            })
            .or_else(|| self.paragraphs.last().map(|last| last.source.end))
    }
}

fn projected_byte(line: &WrappedLineLayout, x: Pixels) -> usize {
    line.unwrapped_layout.closest_index_for_x(x.max(px(0.)))
}

impl Paragraph {
    fn hit_span(&self, hit: &Range<usize>) -> Option<(Pixels, Pixels)> {
        let line_height = self.layout.line_height();
        let hit = hit.start - self.source.start..hit.end - self.source.start;
        let layouts = self.layout.line_layouts();
        let (first, last) = hit_rows(layouts.iter().map(|line| line.as_ref()), hit)?;
        Some((
            self.layout.bounds().top() + line_height * first,
            line_height * (last - first + 1),
        ))
    }
}

fn hit_rows<'a>(
    layouts: impl Iterator<Item = &'a WrappedLineLayout>,
    hit: Range<usize>,
) -> Option<(usize, usize)> {
    let mut line_start = 0;
    let mut row = 0;
    let mut first = None;
    let mut last = 0;
    for line in layouts {
        let mut start = line_start;
        let line_end = line_start + line.len();
        let ends = line
            .wrap_boundaries()
            .iter()
            .map(|wrap| line_start + line.runs()[wrap.run_ix].glyphs[wrap.glyph_ix].index)
            .chain([line_end]);
        for end in ends {
            if start < hit.end && end > hit.start {
                first.get_or_insert(row);
                last = row;
            }
            start = end;
            row += 1;
        }
        line_start = line_end + 1;
    }
    first.map(|first| (first, last))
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
fn marker_back_restores_a_partial_vertical_row_in_wrapped_and_unwrapped_reading() {
    for (x, horizontal_extent) in [(px(0.), px(0.)), (px(-43.), px(580.))] {
        marker_back_from_partial_row(x, horizontal_extent);
    }
}

#[cfg(test)]
fn marker_back_from_partial_row(x: Pixels, horizontal_extent: Pixels) {
    use super::finder::copy::{Finder, HARBOR_NOTES};

    let mut find = Finder::new(HARBOR_NOTES);
    find.bind_reading(HARBOR_NOTES, None);
    let open = find.view().open_from_reading();
    find.activate(open).expect("open Find");
    let target = find.view().target();
    assert!(find.set_query(&target, "tide"));
    let pane = Bounds::new(point(px(54.), px(89.)), gpui::size(px(300.), px(180.)));
    let reading = Reading::new();
    *reading.state.borrow_mut() = Viewport {
        rendered: Some(Rendered {
            paragraphs: Vec::new(),
            position: point(px(0.), px(0.)),
            guide: px(0.),
        }),
        ..Viewport::default()
    };
    assert!(
        reading
            .state
            .borrow()
            .unreported_point(point(px(0.), px(0.)), pane)
            .is_none()
    );
    let position = point(x, px(-13.));
    let state = reading.state.borrow();
    let (_, point_at) = state
        .unreported_point(position, pane)
        .expect("pan reported");
    assert_eq!(point_at.y - pane.top(), px(13.));
    drop(state);
    let text = find.view().text();
    let body_start = text.find("\n\n").expect("body paragraph") + 2;
    let body = text[body_start..].lines().next().expect("body line");
    let line = if horizontal_extent == px(0.) {
        fixture_line(body, &[12])
    } else {
        fixture_line(body, &[])
    };
    let within_line = line
        .index_for_position(point_at - pane.origin, px(20.))
        .unwrap_or_else(|byte| byte);
    let panned_byte = body_start + within_line;
    assert_eq!(within_line, if horizontal_extent == px(0.) { 0 } else { 4 });
    let viewport = find.begin_viewport_report();
    assert!(find.record_reading(&viewport, panned_byte, None, Default::default()));
    let extent = point(horizontal_extent, px(240.));
    reading.state.borrow_mut().back = Some(BackPosition {
        anchor: panned_byte,
        offset: position,
        viewport: pane.size,
        extent,
    });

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
    let anchor = find
        .activate(back)
        .expect("Back")
        .reveal
        .expect("reading anchor");
    assert_eq!(anchor, panned_byte);
    reading.restore_back(anchor);
    let reveal = reading
        .state
        .borrow_mut()
        .pending
        .take()
        .expect("pending Back reveal");
    assert_eq!(reveal.offset, panned_byte);
    assert_eq!(
        reveal
            .back
            .expect("saved viewport")
            .restore(anchor, pane.size, extent),
        Some(position)
    );
}

#[cfg(test)]
fn fixture_line(text: &str, wraps: &[usize]) -> WrappedLineLayout {
    use gpui::{FontId, GlyphId, LineLayout, ShapedGlyph, ShapedRun, WrapBoundary};
    use std::sync::Arc;

    WrappedLineLayout {
        unwrapped_layout: Arc::new(LineLayout {
            width: px(10.) * text.chars().count(),
            len: text.len(),
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs: text
                    .char_indices()
                    .enumerate()
                    .map(|(column, (index, _))| ShapedGlyph {
                        id: GlyphId(0),
                        position: point(px(10.) * column, px(0.)),
                        index,
                        is_emoji: false,
                    })
                    .collect(),
            }],
            ..LineLayout::default()
        }),
        wrap_boundaries: wraps
            .iter()
            .map(|&glyph_ix| WrapBoundary {
                run_ix: 0,
                glyph_ix,
            })
            .collect(),
        wrap_width: None,
    }
}

#[test]
fn an_unwrapped_find_edit_keeps_the_whole_word_inside_the_pane_after_reflow() {
    use super::{DocumentId, Workspace};

    fn round_trip(scene: &mut Workspace) {
        for id in [DocumentId::IslandNotes, DocumentId::HarborNotes] {
            let switch = scene.documents.view().switch(id).expect("open tab");
            assert!(scene.documents.activate(switch));
            scene.search.bind_document(&scene.documents.view(), false);
        }
    }

    fn assert_visible(scene: &Workspace, word: &str) {
        assert!(!scene.search.wrap);
        let span = scene.search.reveal_span().expect("edit span");
        let text = scene.search.view().text();
        assert_eq!(&text[span.clone()], word);
        assert_eq!(scene.search.reading.pending_offset(), Some(span.end));
        assert!(scene.search.highlights().next().is_none());

        let paragraph = text.rsplit("\n\n").next().expect("last paragraph");
        let base = text.len() - paragraph.len();
        let line = fixture_line(paragraph, &[]);
        let pane = pell_design::placement::workspace::reading(430., 430.);
        let left = px(pane.left);
        let right = left + px(pane.width);
        let scale = scene.search.view().reading_state().zoom().factor();
        let x = |byte| left + line.unwrapped_layout.x_for_index(byte - base) * scale;
        let (start, end) = (x(span.start), x(span.end));
        assert!(end > right);
        for pan in [px(0.), left - end] {
            let delta = reveal_span_delta(start + pan, end + pan, left, right);
            assert!(start + pan + delta >= left);
            assert!(end + pan + delta <= right);
        }
    }

    let mut scene = super::finder::search_scene("tide");
    scene.search.change_reading(Command::Wrap).expect("unwrap");
    for _ in 0..4 {
        scene.search.change_reading(Command::ZoomIn).expect("zoom");
    }
    for word in ["gauge", "marker"] {
        if !scene.search.finding() {
            let open = scene.search.view().open_from_reading();
            scene
                .activate_find(FindControl::Open.into(), open)
                .expect("Find");
        }
        let edit = scene.search.view().revision_target().expect("Harbor");
        scene
            .search
            .change_reading(Command::Edit(edit))
            .expect("edit");
        scene.close_find();
        scene.search.place_text(true);
        assert_visible(&scene, word);
        round_trip(&mut scene);
        assert_visible(&scene, word);
    }

    // Moving away from the edit retires its span even across another tab trip.
    let open = scene.search.view().open_from_reading();
    scene
        .activate_find(FindControl::Open.into(), open)
        .expect("Find");
    let target = scene.search.view().target();
    assert!(scene.search.finder.set_query(&target, "tide"));
    let next = scene.search.view().next().expect("tide");
    scene
        .activate_find(FindControl::Next.into(), next)
        .expect("next");
    scene.close_find();
    round_trip(&mut scene);
    assert!(scene.search.view().edit_span().is_none());
}

#[test]
fn wrapped_unicode_hit_reveals_both_lines_and_hides_a_partial_following_line() {
    let line = fixture_line("aé tide", &[1, 4]);
    assert_eq!(projected_byte(&line, px(20.)), 3);
    assert_eq!(hit_rows([&line].into_iter(), 1..4), Some((1, 1)));
    let (first, last) = hit_rows([&line].into_iter(), 1..6).expect("hit crosses wrap");
    assert_eq!((first, last), (1, 2));
    let delta = reveal_delta(
        px(155.),
        px(97.),
        px(205.),
        Some(px(30.) * (last - first + 1)),
    );
    assert_eq!(delta, px(-10.));
    let paragraph = Bounds::new(point(px(54.), px(115.)), gpui::size(px(300.), px(90.)));
    let visible = Bounds::new(point(px(54.), px(97.)), gpui::size(px(300.), px(82.)));
    let whole = partial_line_mask(paragraph, visible, px(30.)).expect("four-pixel sliver");
    assert_eq!(whole.bottom(), px(175.));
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
fn a_reveal_under_the_find_row_leaves_visible_lines_still() {
    let geometry = pell_design::placement::workspace::reading(430., 430.);
    let line = px(1.57 * geometry.text);
    let (row, bottom) = (px(93.), super::large::reading_bottom(px(390.)));
    let top = super::large::reading_top(px(geometry.top), Some(row));
    assert!(top > row);
    assert!(top + line * 3. <= bottom);
    // A line the row would touch moves clear of it. The next ones stay.
    assert_eq!(reveal_delta(row, top, bottom, Some(line)), top - row);
    assert_eq!(reveal_delta(top, top, bottom, Some(line)), px(0.));
    assert_eq!(reveal_delta(bottom - line, top, bottom, Some(line)), px(0.));
}
