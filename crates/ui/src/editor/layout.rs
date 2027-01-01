use super::{
    Anchor, Editor, Insets, Presenter, SourceCapture, SourceChange, SourceInput, SourceStyle, at,
    line_height,
};
use crate::Palette;
use crate::caret::{animation::Frame, settle::Shifts, visual::Lines};
use crate::content::line::{MovingLine, TextRole, paint_line, shape};
use crate::frame::{CLEAR, passive_clearance};
use crate::surfaces::{Layer, Source};
use crate::viewport::{self, ButtonFade, visible_rows};
use gpui::{
    App, Bounds, ContentMask, LineLayout, Pixels, Point, TextAlign, TextRun, Window, fill, point,
    px, rgb, size,
};

use pell_views::presentation::find::{Find, FindReply, Hits};
use pell_views::presentation::{
    SourceBinding, SourceRow, files::labels::START_WRITING, source_rows,
};
use std::{ops::Range, rc::Rc, sync::Arc};

mod blocks;
mod caret;
mod glyphs;
#[cfg(windows)]
pub(super) mod retention;
mod splice;

// Include the trailing boundary in the same nearest-position comparison as
// glyph origins. A click just inside the last glyph still belongs before it.
fn nearest(
    source: SourceRow,
    x: Pixels,
    width: Pixels,
    glyphs: impl Iterator<Item = (usize, Pixels)>,
) -> usize {
    glyphs
        .map(|(index, position)| (source.start + index, position))
        .chain([(source.end, width)])
        .min_by_key(|(_, position)| (*position - x).abs())
        .expect("row always has a trailing stop")
        .0
}

#[derive(Clone)]
pub(super) struct Row {
    source: SourceRow,
    // ShapedLine also embeds space for decorations, even on empty rows.
    line: Arc<LineLayout>,
}

#[derive(Default)]
pub(super) struct RowMetrics {
    blocks: Vec<blocks::Entry>,
    glyphs: glyphs::Cache,
    // These metrics own exactly one immutable text projection. A splice
    // starts with fresh metrics even when it retains every visible row.
    pub(super) accessible: std::cell::OnceCell<gpui::SharedString>,
    len: usize,
    bytes: usize,
    width: Pixels,
}

impl RowMetrics {
    pub fn measure(input: &SourceInput, ink: u32, window: &Window) -> Rc<Self> {
        let shape = row_shaper(input, ink, window);
        let rows = source_rows(&input.text).map(|source| {
            let text = &input.text[source.start..source.end];
            let line = shape(text);
            blocks::Kept::new(Row { source, line }, text)
        });
        Rc::new(Self::from_kept(rows))
    }

    /// Rows measure the displayed text, so a composition is never blank.
    pub fn is_blank(&self, input: &SourceCapture) -> bool {
        self.bytes == 0 && !input.is_marked()
    }
}

fn row_shaper(
    input: &SourceCapture,
    ink: u32,
    window: &Window,
) -> impl Fn(&str) -> Arc<LineLayout> {
    let size = row_size(input);
    move |text| shape(text, size, ink, window)
}

fn row_size(input: &SourceCapture) -> Pixels {
    px(14. * input.viewport().zoom.factor())
}

fn row_style(input: &SourceCapture, ink: u32, len: usize) -> (Pixels, TextRun) {
    (row_size(input), TextRole::Mono.run(ink, len))
}

pub(super) fn clamp_offset(offset: Point<Pixels>, maximum: Point<Pixels>) -> Point<Pixels> {
    point(
        offset.x.clamp(px(0.), maximum.x),
        offset.y.clamp(px(0.), maximum.y),
    )
}

fn clear_of_dock(bounds: Bounds<Pixels>, insets: Insets) -> Bounds<Pixels> {
    let left = (bounds.left() + insets.leading).min(bounds.right());
    Bounds::from_corners(point(left, bounds.top()), bounds.bottom_right())
}

fn scroll_limit(
    bounds: Bounds<Pixels>,
    insets: Insets,
    width: Pixels,
    rows: usize,
    height: Pixels,
) -> Point<Pixels> {
    point(
        (insets.side + width + px(2. + CLEAR) - bounds.size.width).max(px(0.)),
        (insets.start + height * rows as f32 + insets.end - bounds.size.height).max(px(0.)),
    )
}

fn scroll_position(
    offset: Point<Pixels>,
    maximum: Point<Pixels>,
    bounds: Bounds<Pixels>,
    insets: Insets,
    caret: Option<Point<Pixels>>,
    height: Pixels,
) -> Point<Pixels> {
    let Some(caret) = caret else {
        return clamp_offset(offset, maximum);
    };
    let reveal = |at: Pixels, low: Pixels, high: Pixels| at - at.clamp(low, high.max(low));
    let adjustment = point(
        reveal(
            caret.x,
            bounds.left() + insets.side.max(px(CLEAR)),
            bounds.right() - px(CLEAR + 2.),
        ),
        reveal(
            caret.y,
            bounds.top() + insets.above,
            bounds.bottom() - insets.below - height,
        ),
    );
    clamp_offset(offset + adjustment, maximum)
}

fn tracked_caret(tracking: bool, input: &SourceCapture) -> Option<usize> {
    (tracking || input.is_marked()).then_some(input.selection().head.byte)
}

fn page_rows(visible: Pixels, height: Pixels) -> usize {
    ((visible / height) as usize).saturating_sub(1).max(1)
}

fn page_offset(offset: Pixels, maximum: Pixels, from: usize, to: usize, height: Pixels) -> Pixels {
    (offset + height * (to as f32 - from as f32)).clamp(px(0.), maximum)
}

// Walk glyphs once, matching LineLayout::x_for_index without a scan per
// character. AccessKit consumes physical bounds and run-relative advances.
fn describe(
    node: &mut gpui::accesskit::Node,
    line: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    end: Pixels,
    scale: f32,
    glyphs: impl Iterator<Item = (usize, Pixels)>,
) {
    let physical = |p: Pixels| f32::from(p) * scale;
    let left = line.left().clamp(clip.left(), clip.right());
    let top = line.top().clamp(clip.top(), clip.bottom());
    let bottom = line.bottom().clamp(clip.top(), clip.bottom());
    // AccessKit stops traversing a range at a run with missing geometry.
    // Keep hidden runs as zero-area rectangles and collapse hidden stops.
    let right = if top == bottom {
        left
    } else {
        (line.left() + end.max(px(2.))).clamp(clip.left(), clip.right())
    };
    let position = |x: Pixels| physical((line.left() + x).clamp(left, right) - left);
    let mut glyphs = glyphs.peekable();
    let mut positions = Vec::with_capacity(node.character_lengths().len());
    let mut byte = 0;
    for len in node.character_lengths() {
        while glyphs.peek().is_some_and(|(index, _)| *index < byte) {
            glyphs.next();
        }
        let x = glyphs.peek().map_or(line.size.width, |(_, x)| *x);
        positions.push(position(x));
        byte += usize::from(*len);
    }
    let widths = positions
        .iter()
        .skip(1)
        .copied()
        .chain([position(end)])
        .zip(&positions)
        .map(|(next, x)| (next - x).max(0.))
        .collect::<Vec<_>>();
    node.set_bounds(gpui::accesskit::Rect {
        x0: physical(left).into(),
        y0: physical(top).into(),
        x1: physical(right).into(),
        y1: physical(bottom).into(),
    });
    node.set_text_direction(gpui::accesskit::TextDirection::LeftToRight);
    node.set_character_positions(positions);
    node.set_character_widths(widths);
}

/// Only the kit retains the partial row and the space before the first row.
#[derive(Clone, Copy)]
pub(super) struct ReadingPosition {
    binding: SourceBinding,
    pub height: Pixels,
    row_top: Pixels,
    row: usize,
}

impl ReadingPosition {
    fn capture(
        binding: SourceBinding,
        y: Pixels,
        padding: Pixels,
        height: Pixels,
        last: usize,
    ) -> (Self, usize) {
        let distance = y - padding;
        let row = ((distance / height) as usize).min(last);
        (
            Self {
                binding,
                height,
                row,
                row_top: padding + height * row as f32,
            },
            row,
        )
    }

    fn resolve(
        self,
        y: Pixels,
        input: &SourceCapture,
        padding: Pixels,
        height: Pixels,
        mapped_row: impl FnOnce() -> usize,
    ) -> Pixels {
        if self.binding.same_binding(input.binding()) {
            if self.height == height {
                return y;
            }
            // The committed anchor can lag a page or drag until paint.
            self.restore(y, self.row, padding, height)
        } else if !input.is_marked() {
            self.restore(y, mapped_row(), padding, height)
        } else {
            y
        }
    }

    fn restore(self, y: Pixels, row: usize, padding: Pixels, height: Pixels) -> Pixels {
        // Preserve the natural inset separately from a scrolled first row.
        if y == px(0.) && row == 0 {
            return px(0.);
        }
        // Include wheel or page movement since the last paint.
        let within = y - self.row_top;
        let scaled = if (row == 0 && within < px(0.)) || self.height == height {
            within
        } else {
            height * (within / self.height)
        };
        padding + height * row as f32 + scaled
    }
}

pub(super) struct Layout {
    palette: Palette,
    rows: Rc<RowMetrics>,
    bounds: Bounds<Pixels>,
    insets: Insets,
    pub offset: Point<Pixels>,
    pub(super) height: Pixels,
    pub maximum: Point<Pixels>,
    paint_clearance: Pixels,
    // Style of the hint in a blank editor. The hint never becomes a row.
    hint: Option<(Pixels, TextRun)>,
}

// Only a live canvas can publish its rows, after adopting the painted scroll
// position. Keep the lightweight target, never the full source projection.
pub(super) struct Measured {
    pub layout: Rc<Layout>,
    pub metrics: ReadingPosition,
    pub reading: Anchor,
    pub input: SourceCapture,
    tracking: bool,
    pace: caret::Pace,
    scale: f32,
    text_system: Rc<gpui::WindowTextSystem>,
}

impl Measured {
    fn matches_window(&self, window: &Window) -> bool {
        self.scale == window.scale_factor() && Rc::ptr_eq(&self.text_system, window.text_system())
    }

    fn exact_rows(&self, input: &SourceCapture) -> Option<Rc<RowMetrics>> {
        same_rows(input, &self.input, self.metrics.binding).then(|| self.layout.rows.clone())
    }

    pub fn reusable_rows(
        &self,
        presenter: &Presenter,
        input: &SourceCapture,
        ink: u32,
        window: &Window,
    ) -> Option<Rc<RowMetrics>> {
        if !self.matches_window(window) {
            return None;
        }
        self.exact_rows(input).or_else(|| {
            self.layout.rows.splice(
                presenter,
                &self.input,
                input,
                row_shaper(input, ink, window),
            )
        })
    }

    pub fn new(
        input: SourceCapture,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        window: &Window,
        rows: Rc<RowMetrics>,
    ) -> Self {
        let layout = Rc::new(Layout::for_editor(&input, bounds, editor, rows));
        let (metrics, reading) = layout.reading_position(input.binding());
        Self {
            layout,
            metrics,
            reading,
            input,
            tracking: editor.track_caret,
            pace: caret::Pace::Live,
            scale: window.scale_factor(),
            text_system: window.text_system().clone(),
        }
    }

    pub fn reuse(
        &self,
        presenter: &Presenter,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        window: &Window,
    ) -> Option<SourceCapture> {
        let metrics = editor.offset_metrics?;
        if !self.matches_window(window)
            || self.layout.height != line_height(self.input.viewport().zoom, editor.style.spacing)
            || self.tracking != editor.track_caret
            || editor.bounds != Some(bounds)
            || editor.displayed_offset != self.layout.offset
            || editor.maximum != self.layout.maximum
            || !self
                .layout
                .matches_viewport(bounds, editor.insets, editor.offset)
            || !metrics.binding.same_binding(self.metrics.binding)
            || metrics.height != self.metrics.height
            || metrics.row != self.metrics.row
            || metrics.row_top != self.metrics.row_top
        {
            return None;
        }
        live_capture(presenter, &self.input, self.reading)
    }
}

// Selection and scrolling affect placement. The capture compares the exact
// snapshot and any transient replacement, including its committed range.
fn same_rows(input: &SourceCapture, painted: &SourceCapture, binding: SourceBinding) -> bool {
    input.binding().same_binding(binding)
        && input.viewport().zoom == painted.viewport().zoom
        && input.change_from(painted) != SourceChange::Text
}

fn live_capture(
    presenter: &Presenter,
    painted: &SourceCapture,
    reading: Anchor,
) -> Option<SourceCapture> {
    presenter.source_window(painted, 0..0, 0).ok()?;
    let live = presenter.source_capture()?;
    let mut viewport = painted.viewport();
    if !painted.is_marked() {
        viewport.reading = reading;
    }
    (live.viewport() == viewport && live.change_from(painted) == SourceChange::Unchanged)
        .then_some(live)
}

pub(super) fn find_ranges<'a>(
    presenter: &Presenter,
    input: &SourceCapture,
    find: &Find,
    reply: &'a FindReply,
) -> Option<&'a [Range<usize>]> {
    let capture = input.find_capture().ok()?;
    // The episode accepts selection changes, but a retired canvas may not
    // use its old selection to decide which match to underline.
    presenter.source_utf16_offset(input, 0).ok()?;
    let Hits::Text(hits) = reply.hits() else {
        return None;
    };
    (!hits.is_empty() && reply.matches(find, &capture)).then_some(hits)
}

impl Layout {
    pub(super) fn for_interaction(
        presenter: &Presenter,
        input: &SourceCapture,
        editor: &Editor,
        window: &Window,
    ) -> Option<Self> {
        Some(Self::for_interaction_in(
            presenter,
            input,
            editor.bounds?,
            editor,
            window,
        ))
    }

    pub(super) fn for_interaction_in(
        presenter: &Presenter,
        input: &SourceCapture,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        window: &Window,
    ) -> Self {
        // Events can arrive between paints. Only reuse exact rows, never their placement.
        let reused = editor
            .measured
            .as_ref()
            .filter(|frame| frame.matches_window(window))
            .and_then(|frame| frame.exact_rows(input));
        let (rows, _) = super::frame_content(
            reused,
            false,
            || presenter.source_input().expect("active source"),
            |full| RowMetrics::measure(full, editor.style.palette.ink, window),
        );
        Self::for_editor(input, bounds, editor, rows)
    }

    fn matches_viewport(
        &self,
        bounds: Bounds<Pixels>,
        insets: Insets,
        offset: Point<Pixels>,
    ) -> bool {
        self.bounds == bounds && self.insets == insets && self.offset == offset
    }

    pub(super) fn for_editor(
        input: &SourceCapture,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        rows: Rc<RowMetrics>,
    ) -> Self {
        let insets = editor.insets;
        let mut layout = Self::place(
            input,
            bounds,
            insets,
            editor.offset,
            editor.offset_metrics,
            editor.style,
            rows,
        );
        let caret =
            tracked_caret(editor.track_caret, input).map(|byte| layout.reveal_position(byte));
        layout.offset = scroll_position(
            layout.offset,
            layout.maximum,
            layout.content_bounds(),
            insets,
            caret,
            layout.height,
        );
        if let Some(cover) = editor.find_cover
            && editor.track_caret
            && !input.is_marked()
        {
            // Search matches are single-line. Respect both ends, including
            // reversed visual order, without changing ordinary text insets.
            let range = input.selected();
            let start = layout.reveal_position(range.start);
            let end = layout.reveal_position(range.end);
            let left = start.x.min(end.x);
            let right = start.x.max(end.x).max(left + px(2.));
            let pane = layout.content_bounds();
            if right - left <= pane.size.width - px(2. * CLEAR) {
                let shift = (left - pane.left() - px(CLEAR)).min(px(0.))
                    + (right - pane.right() + px(CLEAR)).max(px(0.));
                layout.offset.x = (layout.offset.x + shift).clamp(px(0.), layout.maximum.x);
            }
            let visible = layout.visible_rects(range).next();
            if let Some(hit) = visible
                && hit.left() < px(cover.right())
                && hit.right() > px(cover.left)
                && hit.bottom() > px(cover.top)
                && hit.top() < px(cover.bottom())
            {
                let delta = px(cover.bottom() + CLEAR) - hit.top();
                if delta <= layout.offset.y && hit.bottom() + delta <= pane.bottom() - insets.below
                {
                    layout.offset.y -= delta;
                }
            }
        }
        layout
    }

    pub(super) fn with_viewport(
        input: &SourceInput,
        bounds: Bounds<Pixels>,
        insets: Insets,
        offset: Point<Pixels>,
        offset_metrics: Option<ReadingPosition>,
        style: SourceStyle,
        window: &Window,
    ) -> Self {
        Self::place(
            input,
            bounds,
            insets,
            offset,
            offset_metrics,
            style,
            RowMetrics::measure(input, style.palette.ink, window),
        )
    }

    fn place(
        input: &SourceCapture,
        bounds: Bounds<Pixels>,
        insets: Insets,
        offset: Point<Pixels>,
        offset_metrics: Option<ReadingPosition>,
        SourceStyle { palette, spacing }: SourceStyle,
        rows: Rc<RowMetrics>,
    ) -> Self {
        let height = line_height(input.viewport().zoom, spacing);
        let maximum = scroll_limit(
            clear_of_dock(bounds, insets),
            insets,
            rows.width,
            rows.len(),
            height,
        );
        let hint = rows
            .is_blank(input)
            .then(|| row_style(input, palette.quiet, START_WRITING.len()));
        let mut layout = Self {
            palette,
            rows,
            bounds,
            insets,
            maximum,
            height,
            offset,
            paint_clearance: px(0.),
            hint,
        };
        if let Some(previous) = offset_metrics {
            layout.offset.y = previous.resolve(offset.y, input, insets.start, height, || {
                layout.row(input.viewport().reading.byte)
            });
        }
        layout
    }

    pub(super) fn clear_passive_caption(mut self, mask: Option<Bounds<Pixels>>) -> Self {
        self.offset = clamp_offset(self.offset, self.maximum);
        // Keep the live scroll phase while clearing the native caption on the modal backdrop.
        if let Some(caption) = mask {
            let origin = self.origin(0);
            let side = if caption.left() <= self.bounds.left() {
                (origin.x - self.bounds.left()).max(px(0.))
            } else {
                px(0.)
            };
            self.paint_clearance = passive_clearance(mask, self.bounds, side, origin.y);
        }
        self
    }

    pub(super) fn reading_position(&self, binding: SourceBinding) -> (ReadingPosition, Anchor) {
        let (position, index) = ReadingPosition::capture(
            binding,
            self.offset.y,
            self.insets.start,
            self.height,
            self.rows.len() - 1,
        );
        (position, at(self.rows.at(index).source.start))
    }

    fn row(&self, byte: usize) -> usize {
        self.rows.owner(byte)
    }

    pub fn is_row_start(&self, byte: usize) -> bool {
        self.rows.at(self.row(byte)).source.start == byte
    }

    fn origin(&self, row: usize) -> Point<Pixels> {
        self.bounds.origin - self.offset
            + point(
                self.insets.leading + self.insets.side,
                self.insets.start + self.height * row as f32,
            )
    }

    // Reveal runs on every frame, including the first after a splice.
    // Use the immutable paint-order stops before asking the hit cache.
    fn reveal_position(&self, byte: usize) -> Point<Pixels> {
        let index = self.row(byte);
        let row = self.rows.at(index);
        self.origin(index) + point(self.paint_x(index, &row, byte), px(0.))
    }

    fn paint_x(&self, index: usize, row: &blocks::RowRef<'_>, byte: usize) -> Pixels {
        let column = row.source.column(byte);
        row.visual()
            .and_then(|v| v.indexed_input(row.line, column))
            .unwrap_or_else(|| self.rows.glyphs.x_for_index(index, row.line, column))
    }

    fn position(&self, byte: usize) -> Point<Pixels> {
        let index = self.row(byte);
        let row = self.rows.at(index);
        let x = self
            .rows
            .glyphs
            .x_for_index(index, row.line, row.source.column(byte));
        self.origin(index) + point(x, px(0.))
    }

    fn closest(&self, index: usize, x: Pixels) -> usize {
        let row = self.rows.at(index);
        self.rows
            .glyphs
            .closest(index, row.source, row.line, x - self.origin(index).x)
    }

    pub fn caret(&self, byte: usize) -> Bounds<Pixels> {
        Bounds::new(self.position(byte), size(px(2.), self.height))
    }

    pub fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        self.content_bounds().localize(&pos)?;
        Some(self.drag_hit(pos))
    }

    pub(super) fn drag_hit(&self, pos: Point<Pixels>) -> usize {
        let first_top = self.origin(0).y;
        let visible = visible_rows(self.bounds, first_top, self.height, self.rows.len());
        let index = ((pos.y - first_top) / self.height) as usize;
        let first = visible.start.min(self.rows.len() - 1);
        let last = visible.end.saturating_sub(1).max(first);
        let visible = self.content_bounds();
        self.closest(
            index.clamp(first, last),
            pos.x.clamp(visible.left(), visible.right()),
        )
    }

    /// The part of the canvas beside a dock. Text is painted beyond it, but
    /// reveals, answers presses and reports its position only within it.
    pub(super) fn content_bounds(&self) -> Bounds<Pixels> {
        clear_of_dock(self.bounds, self.insets)
    }

    pub fn vertical(
        &self,
        byte: usize,
        up: bool,
        page: bool,
        goal: Option<Pixels>,
    ) -> (usize, Pixels, Option<Pixels>) {
        let i = self.row(byte);
        let x = goal.unwrap_or_else(|| self.position(byte).x - self.origin(i).x);
        let count = if page {
            page_rows(
                self.bounds.size.height - self.insets.above - self.insets.below,
                self.height,
            )
        } else {
            1
        };
        let next = if up {
            i.saturating_sub(count)
        } else {
            (i + count).min(self.rows.len() - 1)
        };
        let target = if i == next {
            byte
        } else {
            self.closest(next, self.origin(next).x + x)
        };
        let scroll = page.then(|| page_offset(self.offset.y, self.maximum.y, i, next, self.height));
        (target, x, scroll)
    }

    pub(super) fn describe_row(&self, index: usize, node: &mut gpui::accesskit::Node, scale: f32) {
        let row = self.rows.at(index);
        let glyphs = row
            .line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| (glyph.index, glyph.position.x));
        let end = row.line.width
            + if row.source.next > row.source.end {
                px(6.)
            } else {
                px(0.)
            };
        describe(
            node,
            Bounds::new(self.origin(index), size(row.line.width, self.height)),
            self.content_bounds(),
            end,
            scale,
            glyphs,
        );
    }

    fn visible_rect_rows(&self) -> Range<usize> {
        let rows = self.rows.len();
        let mut visible = visible_rows(self.bounds, self.origin(0).y, self.height, rows);
        // Division and the painted origins can round differently at fractional zoom.
        let above = |i| self.origin(i).y + self.height <= self.bounds.top();
        let below = |i| self.origin(i).y >= self.bounds.bottom();
        while visible.start > 0 && !above(visible.start - 1) {
            visible.start -= 1;
        }
        while visible.start < rows && above(visible.start) {
            visible.start += 1;
        }
        while visible.end < rows && !below(visible.end) {
            visible.end += 1;
        }
        while visible.end > 0 && below(visible.end - 1) {
            visible.end -= 1;
        }
        visible
    }

    // Keep full row bounds for painting so the mask clips the underline in place.
    fn rects(&self, range: Range<usize>) -> impl Iterator<Item = Bounds<Pixels>> {
        let first = self.row(range.start);
        let last = self.row(range.end);
        let visible = self.visible_rect_rows();
        (first.max(visible.start)..(last + 1).min(visible.end)).filter_map(move |i| {
            let row = self.rows.at(i);
            if !range.is_empty() && range.end == row.source.start {
                return None;
            }
            let x = self.paint_x(i, &row, range.start);
            let end = if i < last {
                row.line.width + px(6.)
            } else {
                self.paint_x(i, &row, range.end)
            };
            Some(Bounds::new(
                self.origin(i) + point(x.min(end), px(0.)),
                size((end - x).abs().max(px(2.)), self.height),
            ))
        })
    }

    pub(super) fn visible_rects(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = Bounds<Pixels>> {
        let clip = self.content_bounds();
        self.rects(range)
            .filter(move |rect| rect.intersects(&clip))
            .map(move |rect| rect.intersect(&clip))
    }

    pub fn paint(
        &self,
        input: &SourceCapture,
        motion: Option<&Frame>,
        find: Option<&[Range<usize>]>,
        layer: &Layer,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Source> {
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.bounds,
            }),
            |window| {
                let clip = window.content_mask().bounds;
                let mut source = layer.record(clip, window.scale_factor());
                self.paint_live(input, motion, find, &mut source, window, cx);
                source
            },
        )
    }

    fn paint_live(
        &self,
        input: &SourceCapture,
        motion: Option<&Frame>,
        find: Option<&[Range<usize>]>,
        source: &mut Option<Source>,
        window: &mut Window,
        cx: &mut App,
    ) {
        fn solid(
            bounds: Bounds<Pixels>,
            ink: u32,
            source: &mut Option<Source>,
            window: &mut Window,
        ) {
            window.paint_quad(fill(bounds, rgb(ink)));
            if let Some(source) = source {
                source.rect(bounds, ink, 1.);
            }
        }
        let rows = caret::Rows::new(self, window.content_mask().bounds.origin);
        let mut underline = None;
        if let Some(hits) = find {
            let clip = window.content_mask().bounds;
            let ink = self
                .palette
                .theme
                .highlight(pell_design::appearance::HighlightTone::Warm);
            let selected = input.selected();
            for index in rows.visible_in(clip) {
                let row = self.rows.at(index);
                let first = hits.partition_point(|hit| hit.end <= row.source.start);
                let end = hits.partition_point(|hit| hit.start < row.source.end);
                if first >= end {
                    continue;
                }
                let origin = self.origin(index);
                let matches = glyphs::matches(
                    &rows,
                    index,
                    &hits[first..end],
                    &selected,
                    clip.left()..clip.right(),
                );
                for span in matches.background {
                    solid(
                        Bounds::new(
                            point(span.start, origin.y),
                            size(span.end - span.start, self.height),
                        ),
                        ink.background.rgb,
                        source,
                        window,
                    );
                }
                // The Find field accepts a single line.
                if !matches.current.is_empty() {
                    underline = Some((index, matches.current));
                }
            }
        }
        if let Some(frame) = motion {
            let visible = rows.visible_in(window.content_mask().bounds);
            rows.painter(source, window)
                .highlights(frame, &rows, visible, None);
        } else {
            rows.paint_selection(input.selected(), false, source, window);
        }
        let shifts = motion.and_then(Frame::shifts);
        self.paint_text(
            px(0.),
            shifts.as_ref(),
            source.as_mut(),
            window,
            cx,
            |index, shifts, source, window| {
                let Some((_, clusters)) = underline.as_ref().filter(|(row, _)| *row == index)
                else {
                    return;
                };
                let bottom = self.origin(index).y + self.height;
                let ink = self.palette.accent;
                let mut spans = clusters
                    .iter()
                    .map(|(byte, span)| (shifts.and_then(|s| s.at(index, *byte)), span.clone()))
                    .peekable();
                while let Some((shift, mut span)) = spans.next() {
                    while let Some((_, next)) = spans.next_if(|(s, next)| {
                        *s == shift && next.start <= span.end && next.start >= span.start
                    }) {
                        span.end = span.end.max(next.end);
                    }
                    let (dx, dy, alpha) = shift.map_or((0., 0., 1.), |s| (s.x, s.y, s.opacity));
                    let bounds = Bounds::new(
                        point(span.start + px(dx), bottom - px(2.) + px(dy)),
                        size(span.end - span.start, px(2.)),
                    );
                    window.paint_quad(fill(bounds, rgb(ink).opacity(alpha)));
                    if let Some(source) = source {
                        source.rect(bounds, ink, alpha);
                    }
                }
            },
        );
        if let Some(mark) = input.marked() {
            for rect in self.rects(mark) {
                solid(
                    Bounds::new(
                        point(rect.left(), rect.bottom() - px(2.)),
                        size(rect.size.width, px(2.)),
                    ),
                    self.palette.accent,
                    source,
                    window,
                );
            }
        }
        if let Some(frame) = motion {
            rows.painter(source, window).pose(frame, false, None);
        }
        self.paint_scroll_thumb(source.as_mut(), window);
    }

    fn scroll_thumb(&self) -> Option<Bounds<Pixels>> {
        viewport::content_thumb(
            self.bounds,
            self.insets.above,
            self.insets.below,
            self.maximum.y,
            self.offset.y,
        )
    }

    fn paint_scroll_thumb(&self, source: Option<&mut Source>, window: &mut Window) {
        if let Some(thumb) = self.scroll_thumb() {
            viewport::paint_scroll_thumb(thumb, self.palette.quiet, window);
            if let Some(source) = source {
                source.rect(
                    thumb,
                    self.palette.quiet,
                    pell_design::appearance::SCROLL_THUMB_OPACITY,
                );
            }
        }
    }

    fn paint_rows(&self, clearance: Pixels) -> Range<usize> {
        // The shifted mask clips passive glyphs. Narrowing the candidate span
        // to that mask can drop a partial row when fractional origins round.
        let first_top = self.origin(0).y + clearance;
        visible_rows(self.bounds, first_top, self.height, self.rows.len())
    }

    fn paint_text(
        &self,
        clearance: Pixels,
        shifts: Option<&Shifts<'_>>,
        mut source: Option<&mut Source>,
        window: &mut Window,
        cx: &mut App,
        mut after_row: impl FnMut(usize, Option<&Shifts<'_>>, &mut Option<&mut Source>, &mut Window),
    ) {
        let shift = point(px(0.), clearance);
        let fade = ButtonFade::current(window);
        let bottom = window.content_mask().bounds.bottom();
        if let Some((font_size, run)) = &self.hint
            && self.origin(0).y + clearance < bottom
        {
            let line = window.text_system().shape_line(
                START_WRITING.into(),
                *font_size,
                std::slice::from_ref(run),
                None,
            );
            let origin = self.origin(0) + shift;
            if let Some(source) = source.as_deref_mut() {
                source.line(origin, self.height, &line, self.palette.quiet);
            }
            line.paint(origin, self.height, TextAlign::Left, None, window, cx)
                .expect("paint blank editor hint");
        }
        for i in self.paint_rows(clearance) {
            let origin = self.origin(i) + shift;
            if origin.y >= bottom {
                break;
            }
            let row = self.rows.at(i);
            let slice = row.visual().and_then(|v| {
                v.paint_slice(row.line, origin.x, window.content_mask().bounds, window)
            });
            let line = slice.as_ref().unwrap_or(row.line);
            if let Some(shifts) = shifts.filter(|s| {
                s.affects(i)
                    && (line.len < crate::caret::visual::LONG || slice.is_some())
                    && self.line(i).is_some_and(|l| l.safe())
            }) {
                MovingLine {
                    line,
                    row: i,
                    start: row.source.start,
                    origin,
                    height: self.height,
                    palette: self.palette,
                    fade,
                }
                .paint(shifts, source.as_deref_mut(), window)
                .expect("paint shifted source row");
                after_row(i, Some(shifts), &mut source, window);
                continue;
            }
            if let Some(source) = source.as_deref_mut() {
                source.line(origin, self.height, line, self.palette.ink);
            }
            paint_line(
                line,
                origin,
                self.height,
                self.palette.ink,
                fade,
                window,
                cx,
            )
            .expect("paint measured source row");
            after_row(i, None, &mut source, window);
        }
    }

    pub(super) fn paint_passive(&self, layer: &Layer, window: &mut Window, cx: &mut App) {
        let shifted = Bounds::new(
            self.bounds.origin + point(px(0.), self.paint_clearance),
            self.bounds.size,
        );
        let bounds = self.bounds.intersect(&shifted);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let mut source = layer.record(window.content_mask().bounds, window.scale_factor());
            self.paint_text(
                self.paint_clearance,
                None,
                source.as_mut(),
                window,
                cx,
                |_, _, _, _| {},
            );
            self.paint_scroll_thumb(source.as_mut(), window);
            if let Some(source) = source {
                layer.publish(source);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_design::SOURCE_LINE_HEIGHT as HEIGHT;

    fn newline_layout(text: &str, bounds: Bounds<Pixels>) -> Layout {
        Layout {
            palette: Palette::for_scheme(crate::ColorScheme::Light),
            rows: Rc::new(RowMetrics::new(
                source_rows(text)
                    .map(|source| Row {
                        source,
                        line: Arc::default(),
                    })
                    .collect(),
            )),
            bounds,
            insets: Insets::default(),
            offset: Point::default(),
            height: px(HEIGHT),
            maximum: Point::default(),
            paint_clearance: px(0.),
            hint: None,
        }
    }

    #[test]
    fn fresh_and_repeated_reveal_visit_only_logarithmic_stops() {
        let n = 1_000_000;
        let mut layout = newline_layout("", Bounds::new(Point::default(), size(px(640.), px(80.))));
        layout.offset.x = px(199_900.);
        let points: Vec<_> = (0..n).map(|i| (i, i as f32)).collect();
        let line = crate::caret::visual::tests::shape(n, n as f32, &[&points]);
        layout.rows = Rc::new(RowMetrics::new(Box::new([Row {
            source: SourceRow {
                start: 0,
                end: n,
                next: n,
            },
            line: Arc::new(line),
        }])));
        let index = layout
            .rows
            .at(0)
            .visual()
            .expect("million-byte row is indexed");
        let line = layout.rows.at(0).line;
        let x = line.x_for_index(200_000);
        let end = line.x_for_index(200_001);
        let expected = Bounds::new(
            layout.origin(0) + point(x, px(0.)),
            size((end - x).max(px(2.)), layout.height),
        );
        for _ in 0..4 {
            let marked = layout
                .rects(200_000..200_001)
                .next()
                .expect("visible preedit");
            assert_eq!(marked, expected);
            assert!((2..=44).contains(&index.take_visits()));
            let at = layout.reveal_position(200_000);
            assert_eq!(at.x, layout.origin(0).x + px(200_000.));
            assert!((1..=22).contains(&index.take_visits()));
        }
    }

    #[test]
    fn paint_decoration_matches_row_style_for_utf8_and_empty_rows() {
        let input = Presenter::untitled().source_input().expect("source");
        let text = "a\r\n中🦀\n";
        for source in source_rows(text) {
            let bytes = text[source.start..source.end].len();
            for ink in [0x123456, 0xabcdef] {
                let (_, run) = row_style(&input, ink, bytes);
                let decoration = crate::content::line::row_decoration(bytes, ink);
                assert_eq!(decoration.len as usize, run.len);
                assert_eq!(decoration.color, run.color);
                assert_eq!(decoration.background_color, run.background_color);
                assert_eq!(decoration.underline, run.underline);
                assert_eq!(decoration.strikethrough, run.strikethrough);
            }
        }
    }

    #[test]
    fn hint_marks_only_blank_unmarked_text_at_the_first_row() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(740.), px(510.)));
        let insets = Insets {
            side: px(72.),
            start: px(89.),
            ..Default::default()
        };
        let place = |p: &Presenter| {
            let input = p.source_input().expect("source");
            Layout::place(
                &input,
                bounds,
                insets,
                Point::default(),
                None,
                SourceStyle {
                    palette: Palette::for_scheme(crate::ColorScheme::Light),
                    spacing: Default::default(),
                },
                newline_layout(&input.text, bounds).rows,
            )
        };
        let mut p = Presenter::untitled();
        let title = p.title();
        let blank = p.source_capture().expect("blank");
        let layout = place(&p);
        let (font_size, run) = layout.hint.as_ref().expect("blank hint");
        assert_eq!(*font_size, px(14.));
        assert_eq!(run.len, START_WRITING.len());
        assert_eq!(run.color, gpui::Hsla::from(rgb(layout.palette.quiet)));
        assert_eq!(layout.origin(0), point(px(82.), px(109.)));
        assert_eq!(layout.caret(0).origin, layout.origin(0));
        assert_eq!((layout.rows.len(), layout.maximum), (1, Point::default()));

        p.mark_source(&blank, None, "中", None).expect("compose");
        assert!(place(&p).hint.is_none());
        let mark = p.source_capture().expect("marked");
        p.cancel_source(&mark).expect("cancel");
        assert!(place(&p).hint.is_some());

        for (key, factor) in [("-", 0.7), ("+", 2.)] {
            for _ in 0..15 {
                let input = p.source_capture().expect("zoom");
                let zoom = super::super::zoom_key(input.viewport().zoom, key).expect("key");
                p.zoom_source(&input, zoom).expect("zoom");
            }
            let layout = place(&p);
            assert_eq!(
                layout.hint.as_ref().expect("zoomed hint").0,
                px(14. * factor)
            );
            assert_eq!(layout.origin(0), point(px(82.), px(109.)));
        }

        let after = p.source_input().expect("unchanged");
        assert_eq!(after.text, "");
        assert!(after.binding().same_binding(blank.binding()));
        assert_eq!(after.change_from(&blank), SourceChange::Unchanged);
        assert_eq!(p.title(), title);

        p.insert_source(&after, None, "\n").expect("newline");
        assert!(place(&p).hint.is_none());
    }

    #[test]
    fn text_scrolls_beneath_a_dock_but_reveals_and_answers_beside_it() {
        let bounds = Bounds::new(Point::default(), size(px(900.), px(400.)));
        let mut layout = newline_layout("one\ntwo", bounds);
        layout.insets = Insets {
            leading: px(274.),
            side: px(16.),
            ..Default::default()
        };
        let insets = layout.insets;
        let beside = layout.content_bounds();
        assert_eq!((beside.left(), beside.right()), (px(274.), px(900.)));
        assert_eq!(layout.origin(0).x, px(290.));
        layout.maximum = scroll_limit(beside, insets, px(1200.), 2, px(HEIGHT));
        // The end of the line stops clear of the window's right edge.
        assert_eq!(
            layout.origin(0).x + px(1200.) - layout.maximum.x,
            bounds.right() - px(2. + CLEAR)
        );
        // Text keeps its canvas position beneath the dock.
        layout.offset.x = px(200.);
        assert_eq!(layout.origin(0).x, px(90.));
        assert_eq!(layout.bounds, bounds);
        assert!(!layout.paint_rows(px(0.)).is_empty());
        assert_eq!(layout.hit(point(px(100.), px(5.))), None);
        assert!(layout.hit(point(px(300.), px(5.))).is_some());
        // A caret hidden by the dock comes back beside it.
        let hidden = point(px(120.), px(5.));
        let revealed = scroll_position(
            layout.offset,
            layout.maximum,
            beside,
            insets,
            Some(hidden),
            px(HEIGHT),
        );
        assert_eq!(hidden.x + layout.offset.x - revealed.x, px(290.));
    }

    #[test]
    fn caret_input_rectangles_and_hits_shift_once_with_the_pane() {
        let mut p = Presenter::untitled();
        let empty = p.source_capture().expect("active");
        p.insert_source(&empty, None, "\n\n\n").expect("seed");
        let input = p.source_capture().expect("typed");
        p.mark_source(&input, None, "\n", None).expect("compose");
        let input = p.source_input().expect("marked");
        let mark = input.marked().expect("composition");
        let insets = Insets {
            leading: px(0.),
            side: px(116.),
            start: px(92.),
            end: px(132.),
            above: px(67.),
            below: px(74.),
        };
        let place = |leading| {
            // The canvas always spans the window. Only the insets know the dock.
            let insets = Insets {
                leading: px(leading),
                ..insets
            };
            let bounds = Bounds::new(Point::default(), size(px(828. + leading), px(200.)));
            let rows = newline_layout(&input.text, bounds).rows;
            let palette = Palette::for_scheme(crate::ColorScheme::Light);
            let mut layout = Layout::place(
                &input,
                bounds,
                insets,
                Point::default(),
                None,
                SourceStyle {
                    palette,
                    spacing: Default::default(),
                },
                rows,
            );
            let caret = tracked_caret(true, &input).map(|byte| layout.position(byte));
            layout.offset = scroll_position(
                layout.offset,
                layout.maximum,
                layout.content_bounds(),
                insets,
                caret,
                layout.height,
            );
            layout
        };
        let (closed, docked) = (place(0.), place(252.));
        let shift = point(px(252.), px(0.));
        // Revealing the composition scrolls both panes by the same amount.
        assert!(closed.offset.y > px(0.));
        assert_eq!(docked.offset, closed.offset);
        assert_eq!(docked.maximum, closed.maximum);
        for byte in 0..=input.text.len() {
            assert_eq!(docked.caret(byte), closed.caret(byte) + shift);
        }
        // Native candidate placement reads these rectangles in window coordinates.
        let rects = |layout: &Layout| layout.visible_rects(mark.clone()).collect::<Vec<_>>();
        let expected = rects(&closed);
        assert!(!expected.is_empty());
        assert_eq!(
            rects(&docked),
            expected
                .into_iter()
                .map(|rect| rect + shift)
                .collect::<Vec<_>>()
        );
        for y in [10., 90., 190.] {
            let at = point(px(130.), px(y));
            assert!(closed.hit(at).is_some());
            assert_eq!(docked.hit(at + shift), closed.hit(at));
            assert_eq!(docked.hit(at), None);
        }
    }

    #[test]
    fn scroll_thumb_stays_between_the_islands_and_reaches_both_ends() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(430.), px(400.)));
        let mut layout = newline_layout("", bounds);
        layout.insets.above = px(68.);
        layout.insets.below = px(82.);
        assert_eq!(layout.scroll_thumb(), None);
        layout.maximum.y = px(400.);
        let thumb = |y| Bounds::new(point(px(435.), px(y)), size(px(3.), px(125.)));
        assert_eq!(layout.scroll_thumb(), Some(thumb(88.)));
        layout.offset.y = px(400.);
        assert_eq!(layout.scroll_thumb(), Some(thumb(213.)));
        layout.insets.below = px(400.);
        assert_eq!(layout.scroll_thumb(), None);
    }

    #[test]
    fn measured_row_keeps_only_source_offsets_and_one_layout_pointer() {
        assert_eq!(
            size_of::<Row>(),
            size_of::<SourceRow>() + size_of::<usize>()
        );
    }

    #[test]
    fn reusable_frame_projects_only_for_accessibility_and_keeps_its_rows() {
        let mut p = Presenter::untitled();
        let initial = p.source_capture().expect("active");
        p.insert_source(&initial, None, "a\rb").expect("seed");
        let (rows, value) = super::super::frame_content(
            None,
            false,
            || p.source_input().expect("cold"),
            |full| newline_layout(&full.text, Bounds::default()).rows,
        );
        assert!(value.is_none());
        let painted = p.source_capture().expect("painted");
        p.select_source_utf16(&painted, 0..0).expect("move");
        let moved = p.source_capture().expect("moved");
        p.remember_source_row(&moved, at(2)).expect("scroll");
        let live = p.source_capture().expect("scrolled");
        let (warm, value) = super::super::frame_content(
            same_rows(&live, &painted, painted.binding()).then(|| rows.clone()),
            false,
            || panic!("reused rows need no text"),
            |_| panic!("unexpected measurement"),
        );
        assert!(Rc::ptr_eq(&warm, &rows));
        assert!(value.is_none());
        let (active, value) = super::super::frame_content(
            Some(warm),
            true,
            || p.source_input().expect("activation"),
            |_| panic!("activation can reuse the same rows"),
        );
        assert!(Rc::ptr_eq(&active, &rows));
        assert_eq!(value.as_deref(), Some("a\nb"));
        let (_, again) = super::super::frame_content(
            Some(active),
            true,
            || panic!("a tick cannot project the same document again"),
            |_| panic!("unexpected measurement"),
        );
        assert_eq!(again, value);
    }

    #[test]
    fn retired_selection_allows_fresh_placement_but_changed_text_requires_measurement() {
        let mut p = Presenter::untitled();
        let empty = p.source_capture().expect("active");
        p.insert_source(&empty, None, "\n\n\n").expect("seed");
        let painted = p.source_input().expect("paint");
        let old = newline_layout(
            &painted.text,
            Bounds::new(Point::default(), size(px(100.), px(4. * HEIGHT))),
        );
        p.select_source_utf16(&painted, 2..2).expect("move");
        let live = p.source_capture().expect("live");
        assert!(p.source_window(&painted, 0..0, 0).is_err());
        let exact = |input: &SourceCapture| {
            same_rows(input, &painted, painted.binding()).then(|| old.rows.clone())
        };
        let (rows, _) = super::super::frame_content(
            exact(&live),
            false,
            || panic!("placement needs no projection"),
            |_| panic!("placement needs no measurement"),
        );
        let bounds = Bounds::new(point(px(8.), px(12.)), size(px(100.), px(HEIGHT)));
        let placed = Layout::place(
            &live,
            bounds,
            Insets::default(),
            point(px(0.), px(HEIGHT)),
            None,
            SourceStyle {
                palette: Palette::for_scheme(crate::ColorScheme::Light),
                spacing: Default::default(),
            },
            rows,
        );
        assert!(Rc::ptr_eq(&placed.rows, &old.rows));
        assert_eq!(placed.maximum.y, px(3. * HEIGHT));
        let head = tracked_caret(true, &live).expect("tracked");
        assert_eq!(placed.caret(head).top(), bounds.top() + px(HEIGHT));

        p.insert_source(&live, None, "\n").expect("edit");
        let edited = p.source_capture().expect("edited");
        let (fresh, _) = super::super::frame_content(
            exact(&edited),
            false,
            || p.source_input().expect("project"),
            |full| newline_layout(&full.text, bounds).rows,
        );
        assert!(!Rc::ptr_eq(&fresh, &old.rows));
        assert_eq!(fresh.len(), 5);
    }

    #[test]
    fn row_reuse_ignores_selection_but_checks_binding_revision_zoom_and_preedit() {
        let mut p = Presenter::untitled();
        let empty = p.source_capture().expect("empty");
        p.insert_source(&empty, None, "a\nb").expect("seed");
        let input = p.source_capture().expect("paint");
        assert!(!same_rows(&input, &empty, empty.binding()));
        p.select_source_utf16(&input, 0..0).expect("move");
        let moved = p.source_capture().expect("moved");
        assert!(same_rows(&moved, &input, input.binding()));
        let other = Presenter::untitled().source_capture().expect("other");
        assert!(!same_rows(&moved, &input, other.binding()));
        let zoom = moved.viewport().zoom;
        p.zoom_source(&moved, zoom.larger()).expect("zoom");
        let zoomed = p.source_capture().expect("zoomed");
        assert!(!same_rows(&zoomed, &moved, moved.binding()));
        p.zoom_source(&moved, zoom).expect("reset");
        p.mark_source(&moved, None, "中", None).expect("mark");
        let mark = p.source_capture().expect("marked");
        assert!(!same_rows(&mark, &moved, moved.binding()));
        assert!(same_rows(&mark, &mark, mark.binding()));
        p.mark_source(&mark, None, "界", None).expect("replace");
        let replaced = p.source_capture().expect("replaced");
        assert!(!same_rows(&replaced, &mark, mark.binding()));
    }

    #[test]
    fn shared_rows_keep_offscreen_width_but_recompute_scroll_limits() {
        let mut p = Presenter::untitled();
        let empty = p.source_capture().expect("empty");
        p.insert_source(&empty, None, "a\nb\nc\nwide")
            .expect("seed");
        let input = p.source_input().expect("paint");
        let rows = Rc::new(RowMetrics::new(
            source_rows(&input.text)
                .map(|source| Row {
                    source,
                    line: Arc::new(LineLayout {
                        width: px(if source.start == 6 { 401.5 } else { 8. }),
                        ..Default::default()
                    }),
                })
                .collect(),
        ));
        let place = |width| {
            Layout::place(
                &input,
                Bounds::new(Point::default(), size(px(width), px(HEIGHT))),
                Insets::default(),
                point(px(12.), px(0.)),
                None,
                SourceStyle {
                    palette: Palette::for_scheme(crate::ColorScheme::Light),
                    spacing: Default::default(),
                },
                rows.clone(),
            )
        };
        let narrow = place(100.);
        let wide = place(600.);
        assert!(Rc::ptr_eq(&narrow.rows, &wide.rows));
        assert!(!narrow.paint_rows(px(0.)).contains(&3));
        assert_eq!(narrow.maximum.x, px(401.5 + 2. + CLEAR - 100.));
        assert_eq!(wide.maximum.x, px(0.));
    }

    #[test]
    fn painted_rows_require_the_adopted_viewport_and_live_target() {
        let mut p = Presenter::untitled();
        let initial = p.source_capture().expect("active");
        p.insert_source(&initial, None, "a\nb").expect("seed");
        let input = p.source_input().expect("paint");
        let reading = at(2);
        assert!(live_capture(&p, &input, reading).is_none());
        p.remember_source_row(&input, reading).expect("adopt");
        assert!(live_capture(&p, &input, reading).is_some());
        let zoom = input.viewport.zoom;
        p.zoom_source(&input, zoom.larger()).expect("zoom");
        assert!(live_capture(&p, &input, reading).is_none());
        p.zoom_source(&input, zoom).expect("reset");
        p.select_source_utf16(&input, 0..0).expect("move");
        let moved = p.source_capture().expect("moved");
        p.select_source(&moved, input.selection).expect("return");
        assert!(live_capture(&p, &input, reading).is_none());
        let current = p.source_capture().expect("returned");
        p.mark_source(&current, None, "中", None).expect("mark");
        let mark = p.source_capture().expect("marked");
        // A projected row inside preedit is never adopted as committed reading.
        assert!(live_capture(&p, &mark, at(0)).is_some());
        p.mark_source(&mark, None, "界", None).expect("replace");
        assert!(live_capture(&p, &mark, at(0)).is_none());
    }

    #[test]
    fn geometry_requires_the_same_origin_size_insets_and_scroll() {
        let bounds = Bounds::new(Point::default(), size(px(80.), px(40.)));
        let layout = newline_layout("\n", bounds);
        let offset = layout.offset;
        let mut insets = layout.insets;
        assert!(layout.matches_viewport(bounds, insets, offset));
        let mut changed = bounds;
        changed.origin.x += px(1.);
        assert!(!layout.matches_viewport(changed, insets, offset));
        changed = bounds;
        changed.size.height += px(1.);
        assert!(!layout.matches_viewport(changed, insets, offset));
        assert!(!layout.matches_viewport(bounds, insets, point(px(0.), px(1.))));
        insets.above += px(1.);
        assert!(!layout.matches_viewport(bounds, insets, offset));
    }

    #[test]
    fn fractional_zoom_keeps_slivers_at_both_viewport_edges() {
        let text = "\n".repeat(200);
        let height = px(HEIGHT * 1.1);
        let bounds = Bounds::new(Point::default(), size(px(80.), height * 3.));
        let mut layout = newline_layout(&text, bounds);
        layout.height = height;
        layout.insets.start = px(89.);
        layout.offset.y = layout.insets.start + height * 101.;

        let clearance = px(36.);
        assert!(layout.paint_rows(clearance).contains(&100));

        let expected = (0..text.len())
            .map(|i| Bounds::new(layout.origin(i), size(px(6.), height)))
            .filter(|rect| rect.intersects(&bounds))
            .collect::<Vec<_>>();
        assert_eq!(expected.len(), 5);
        assert_eq!(layout.rects(0..text.len()).collect::<Vec<_>>(), expected);
        assert!(
            layout
                .visible_rects(0..text.len())
                .eq(expected.iter().map(|rect| rect.intersect(&bounds)))
        );
    }

    #[test]
    fn range_rects_visit_only_visible_rows_and_match_full_range_clipping() {
        // Each newline occupies six pixels, with an empty final row after the last.
        let text = "\n".repeat(10_000);
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(80.), px(48.)));
        let mut layout = newline_layout(&text, bounds);
        layout.offset = point(px(1.25), px(5000. * HEIGHT + 5.5));
        let all = 0..text.len();
        let rects = layout.rects(all.clone());
        assert_eq!(rects.size_hint().1, Some(3));
        let painted = rects.collect::<Vec<_>>();
        assert_eq!(painted.len(), 3);
        assert!(painted[0].top() < bounds.top());
        assert!(painted[2].bottom() > bounds.bottom());
        assert_eq!(painted[2].size.width, px(6.));

        for range in [all, 0..4999, 5003..text.len(), 0..5001, 5001..5001] {
            let expected = (range.start..=range.end)
                .filter(|&i| range.is_empty() || i != range.end)
                .map(|i| {
                    let width = if range.is_empty() { px(2.) } else { px(6.) };
                    Bounds::new(layout.origin(i), size(width, layout.height))
                })
                .filter(|rect| rect.intersects(&bounds))
                .map(|rect| rect.intersect(&bounds));
            assert!(
                layout.visible_rects(range.clone()).eq(expected),
                "{range:?}"
            );
        }
    }

    #[test]
    fn partial_rows_remain_visible_while_automatic_reveal_uses_clearance() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(430.), px(420.)));
        let insets = Insets {
            leading: px(0.),
            side: px(34.4),
            start: px(89.),
            end: px(132.),
            above: px(68.),
            below: px(86.),
        };
        let height = px(HEIGHT);
        let width = px(492.);
        let rows = 32;
        let maximum = scroll_limit(bounds, insets, width, rows, height);
        let reveal =
            |offset, caret| scroll_position(offset, maximum, bounds, insets, caret, height);
        let first = bounds.origin + point(insets.side, insets.start);
        let end = first + point(width, height * (rows - 1) as f32);
        let offset = reveal(Point::default(), Some(end));
        assert_eq!(end.x - offset.x, bounds.right() - px(CLEAR + 2.));
        assert_eq!(end.y - offset.y + height, bounds.bottom() - insets.below);
        assert!(end.y - maximum.y + height <= bounds.bottom() - insets.end);
        let home = reveal(offset, Some(first - offset));
        assert_eq!(home.x, px(0.));
        assert_eq!(first.y - home.y, bounds.top() + insets.above);

        let wheel = point(px(55.), insets.start + height * 3. + px(5.));
        assert_eq!(reveal(wheel, None), wheel);
        let panned = first - wheel;
        assert_eq!(visible_rows(bounds, panned.y, height, rows), 3..21);
        let row = |index: f32| {
            Bounds::new(panned + point(px(0.), height * index), size(width, height))
                .intersect(&bounds)
        };
        assert_eq!(
            row(3.),
            Bounds::new(bounds.origin, size(bounds.size.width, px(19.)))
        );
        assert_eq!(
            row(20.),
            Bounds::new(
                point(bounds.left(), px(423.)),
                size(bounds.size.width, px(17.))
            )
        );
    }

    #[test]
    fn passive_viewport_preserves_the_reading_offset_until_it_needs_clamping() {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(430.), px(390.)));
        let offset = point(px(40.), px(300.));
        let clamped =
            |maximum| scroll_position(offset, maximum, bounds, Insets::default(), None, px(HEIGHT));
        assert_eq!(clamped(point(px(60.), px(600.))), offset);
        assert_eq!(clamped(point(px(0.), px(220.))), point(px(0.), px(220.)));
    }

    #[test]
    fn paging_keeps_the_caret_row_at_its_original_height_until_clamped() {
        let line = px(26.4);
        let rows = page_rows(px(250.), line);
        assert_eq!(rows, 8);
        let maximum = px(900.);
        let y = page_offset(px(0.), maximum, 0, rows, line);
        assert_eq!(y, line * 8.);
        assert_eq!(page_offset(y, maximum, rows, 0, line), px(0.));
        assert_eq!(page_offset(px(890.), maximum, 40, 42, line), maximum);
        assert_eq!(page_offset(px(1.), maximum, 2, 0, line), px(0.));
    }

    #[test]
    fn text_run_geometry_tracks_zoom_scale_scroll_and_crlf() {
        use gpui::accesskit::{Node, Role};
        let mut node = Node::new(Role::TextRun);
        node.set_character_lengths(vec![4, 1, 2]);
        describe(
            &mut node,
            Bounds::new(point(px(-8.), px(10.)), size(px(38.), px(48.))),
            Bounds::new(point(px(-10.), px(0.)), size(px(100.), px(80.))),
            px(44.),
            1.5,
            [(0, px(0.)), (4, px(24.))].into_iter(),
        );
        assert_eq!(node.character_positions(), Some([0., 36., 57.].as_slice()));
        assert_eq!(node.character_widths(), Some([36., 21., 9.].as_slice()));
        let b = node.bounds().expect("physical bounds");
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (-12., 15., 54., 87.));
        assert_eq!(page_rows(px(249.), px(48.)), 4);
        assert_eq!(page_rows(px(1.), px(48.)), 1);
    }

    #[test]
    fn text_run_ranges_clip_after_scroll_and_pan_without_losing_characters() {
        use gpui::accesskit::{Node, Role};
        let clip = Bounds::new(point(px(16.), px(64.)), size(px(16.), px(48.)));
        let run = |y| {
            let mut node = Node::new(Role::TextRun);
            node.set_value("abcd\r\n");
            node.set_character_lengths([1, 1, 1, 1, 2]);
            describe(
                &mut node,
                Bounds::new(point(px(4.), px(y)), size(px(32.), px(24.))),
                clip,
                px(38.),
                1.5,
                [(0, px(0.)), (1, px(8.)), (2, px(16.)), (3, px(24.))].into_iter(),
            );
            assert_eq!(node.value(), Some("abcd\r\n"));
            assert_eq!(node.character_lengths(), &[1, 1, 1, 1, 2]);
            node
        };
        let visible = run(60.);
        let bounds = visible.bounds().expect("clipped run");
        assert_eq!(
            (bounds.x0, bounds.y0, bounds.x1, bounds.y1),
            (24., 96., 48., 126.)
        );
        assert_eq!(
            visible.character_positions(),
            Some([0., 0., 6., 18., 24.].as_slice())
        );
        assert_eq!(
            visible.character_widths(),
            Some([0., 6., 12., 6., 0.].as_slice())
        );

        let hidden = run(40.);
        let bounds = hidden.bounds().expect("hidden run still has geometry");
        assert_eq!(
            (bounds.x0, bounds.y0, bounds.x1, bounds.y1),
            (24., 96., 24., 96.)
        );
        assert_eq!(hidden.character_positions(), Some([0.; 5].as_slice()));
        assert_eq!(hidden.character_widths(), Some([0.; 5].as_slice()));
    }

    #[test]
    fn zoom_then_page_or_drag_before_paint_converts_each_offset_once() {
        let input = pell_views::presentation::Presenter::source_fixture()
            .source_input()
            .expect("source");
        let padding = px(60.);
        let old = px(24.);
        let new = px(26.4);
        let y = padding + old * 100.;
        let (before, _) = ReadingPosition::capture(input.binding, y, padding, old, 200);
        let zoomed = before.resolve(y, &input, padding, new, || 100);
        let paged = page_offset(zoomed, px(9000.), 108, 120, new);
        for offset in [paged, zoomed + px(7.)] {
            let (metrics, row) = ReadingPosition::capture(input.binding, offset, padding, new, 200);
            let pending = metrics.resolve(offset, &input, padding, new, || 100);
            assert_eq!(pending, offset);
            assert_eq!(
                metrics.resolve(pending, &input, padding, old, || 100),
                metrics.restore(offset, row, padding, old)
            );
        }
    }

    #[test]
    fn reading_position_keeps_top_padding_partial_rows_and_detached_zoom() {
        let input = pell_views::presentation::Presenter::source_fixture()
            .source_input()
            .expect("source");
        let capture = |y| ReadingPosition::capture(input.binding, px(y), px(60.), px(24.), 50);
        let (top, row) = capture(0.);
        assert_eq!(row, 0);
        assert_eq!(top.restore(px(0.), row, px(80.), px(48.)), px(0.));
        let (first, row) = capture(60.);
        assert_eq!(row, 0);
        assert_eq!(first.restore(px(60.), row, px(80.), px(48.)), px(80.));
        let (manual, row) = capture(306.);
        assert_eq!(row, 10);
        assert_eq!(manual.restore(px(306.), row, px(60.), px(24.)), px(306.));
        // A wheel step arrived before the zoom frame.
        assert_eq!(manual.restore(px(330.), row, px(60.), px(48.)), px(600.));
        assert_eq!(manual.restore(px(282.), row, px(60.), px(48.)), px(504.));
        // Two rows inserted above the reading anchor during a view switch.
        let y = manual.restore(px(306.), row + 2, px(60.), px(48.));
        assert_eq!(y, px(648.));
        let bounds = Bounds::new(Point::default(), size(px(500.), px(400.)));
        let maximum = point(px(0.), px(900.));
        let offset = point(px(0.), y);
        let adjust =
            |caret| scroll_position(offset, maximum, bounds, Insets::default(), caret, px(48.));
        assert_eq!(adjust(None), offset);
        assert_eq!(adjust(Some(point(px(30.), -y))).y, px(0.));
    }

    #[test]
    fn spacing_and_zoom_reposition_marked_text_without_changing_the_capture() {
        use pell_views::preferences::LineSpacing::*;
        let mut presenter = Presenter::untitled();
        let initial = presenter.source_capture().expect("active");
        presenter
            .zoom_source(&initial, initial.viewport().zoom.larger())
            .expect("zoom");
        let blank = presenter.source_capture().expect("zoomed");
        presenter
            .mark_source(&blank, None, "文\n", None)
            .expect("preedit");
        let input = presenter.source_input().expect("marked");
        let bounds = Bounds::new(Point::default(), size(px(430.), px(390.)));
        let rows = newline_layout(&input.text, bounds).rows;
        for (spacing, base) in [(Compact, 20.), (Standard, HEIGHT), (Relaxed, 29.)] {
            let style = SourceStyle {
                palette: Palette::for_scheme(crate::ColorScheme::Dark),
                spacing,
            };
            let layout = Layout::place(
                &input,
                bounds,
                Insets::default(),
                Point::default(),
                None,
                style,
                rows.clone(),
            );
            let height = px(base * input.viewport().zoom.factor());
            let caret = layout.caret(input.text.len());
            assert_eq!(caret.top(), height);
            assert_eq!(caret.size.height, height);
            assert_eq!(
                layout.hit(point(px(0.), height + px(1.))),
                Some(input.text.len())
            );
        }
        let after = presenter.source_capture().expect("still composing");
        assert!(after.is_marked());
        assert_eq!(after.change_from(&input), SourceChange::Unchanged);
        assert!(after.binding().same_binding(blank.binding()));
    }

    #[test]
    fn zoom_limits_and_final_line_use_the_same_metrics() {
        let mut zoom = super::super::Zoom::default();
        for key in ["-", "+", "0"] {
            for _ in 0..15 {
                zoom = super::super::zoom_key(zoom, key).expect("zoom key");
            }
            let scale = match key {
                "-" => 0.7,
                "+" => 2.,
                _ => 1.,
            };
            assert_eq!(line_height(zoom, Default::default()), px(HEIGHT * scale));
            let bounds = Bounds::new(Point::default(), size(px(430.), px(390.)));
            let max = scroll_limit(
                bounds,
                Insets::default(),
                px(0.),
                50,
                line_height(zoom, Default::default()),
            );
            assert_eq!(
                max.y,
                line_height(zoom, Default::default()) * 50. - bounds.size.height
            );
        }
    }

    #[test]
    fn resize_and_stacked_status_protect_tracked_and_marked_carets() {
        let mut presenter = pell_views::presentation::Presenter::source_fixture();
        let input = presenter.source_input().expect("source");
        assert_eq!(tracked_caret(false, &input), None);
        assert_eq!(tracked_caret(true, &input), Some(input.selection.head.byte));
        presenter
            .mark_source(&input, None, "文", None)
            .expect("preedit");
        let marked = presenter.source_input().expect("marked input");
        assert_eq!(
            tracked_caret(false, &marked),
            Some(marked.selection.head.byte)
        );

        let small = Bounds::new(point(px(0.), px(0.)), size(px(430.), px(390.)));
        let mut insets = Insets {
            leading: px(0.),
            side: px(16.),
            start: px(67.),
            end: px(74.),
            above: px(67.),
            below: px(74.),
        };
        let rows = source_rows(&"x\n".repeat(12)).count();
        let caret = point(px(516.), insets.start + px((rows - 1) as f32 * HEIGHT));
        let maximum = scroll_limit(small, insets, px(500.), rows, px(HEIGHT));
        let offset = scroll_position(
            Point::default(),
            maximum,
            small,
            insets,
            Some(caret),
            px(HEIGHT),
        );
        assert_eq!(caret.x - offset.x, small.right() - px(CLEAR + 2.));
        assert_eq!(
            caret.y - offset.y,
            small.bottom() - insets.below - px(HEIGHT)
        );

        // A refusal changes only the space occupied by the disclosure and history.
        insets.below = px(124.);
        insets.end = insets.below;
        let maximum = scroll_limit(small, insets, px(500.), rows, px(HEIGHT));
        let adjusted = scroll_position(
            offset,
            maximum,
            small,
            insets,
            Some(caret - offset),
            px(HEIGHT),
        );
        assert_eq!(adjusted, offset + point(px(0.), px(50.)));
        assert_eq!(
            scroll_position(offset, maximum, small, insets, None, px(HEIGHT)),
            offset
        );
    }

    #[test]
    fn pressing_beside_history_keeps_the_row_fixed_until_click_release() {
        let bounds = Bounds::new(Point::default(), size(px(430.), px(390.)));
        let insets = Insets {
            above: px(67.),
            below: px(74.),
            ..Default::default()
        };
        let maximum = point(px(0.), px(800.));
        let caret = point(px(64.), px(352.));
        let offset = point(px(0.), px(100.));
        let resolve =
            |offset, caret| scroll_position(offset, maximum, bounds, insets, caret, px(HEIGHT));
        assert_eq!(resolve(offset, None), offset);
        let wheel = offset + point(px(0.), px(3. * HEIGHT));
        assert_eq!(resolve(wheel, None), wheel);
        assert_eq!(resolve(offset, Some(caret)).y, px(160.));
    }

    #[test]
    fn idle_scroll_keeps_terminal_empty_row_until_caret_moves() {
        let bounds = Bounds::new(point(px(30.), px(50.)), size(px(430.), px(390.)));
        let insets = Insets {
            leading: px(0.),
            side: px(16.),
            start: px(89.),
            end: px(132.),
            above: px(67.),
            below: px(74.),
        };
        let rows = source_rows(&"x\r\n".repeat(30)).count();
        let maximum = scroll_limit(bounds, insets, px(800.), rows, px(HEIGHT));
        let bottom = scroll_position(
            point(px(0.), px(10000.)),
            maximum,
            bounds,
            insets,
            None,
            px(HEIGHT),
        );
        let first = bounds.origin + point(insets.side, insets.start) - bottom;
        assert_eq!(first.y + px(31. * HEIGHT), bounds.bottom() - insets.end);
        assert_eq!(
            scroll_position(bottom, maximum, bounds, insets, None, px(HEIGHT)),
            bottom
        );
        let revealed = scroll_position(bottom, maximum, bounds, insets, Some(first), px(HEIGHT));
        assert_eq!(first.y + bottom.y - revealed.y, bounds.top() + insets.above);
        assert_eq!(maximum.x, px(404.));
        assert_eq!(
            scroll_limit(bounds, insets, px(0.), 1, px(HEIGHT)),
            Point::default()
        );
    }

    #[test]
    fn both_halves_of_the_last_glyph_are_reachable() {
        // "a🌱" has two glyphs and five bytes.
        let rows = source_rows("a🌱\r\n").collect::<Vec<_>>();
        let glyphs = [(0, px(0.)), (1, px(8.))];
        let hit = |x| nearest(rows[0], px(x), px(24.), glyphs.into_iter());
        assert_eq!(hit(9.), 1);
        assert_eq!(hit(17.), 5);
        assert_eq!(hit(100.), 5);
        assert_eq!(nearest(rows[1], px(0.), px(0.), std::iter::empty()), 7);
    }
}
