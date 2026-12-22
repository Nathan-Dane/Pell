use super::{
    Anchor, Editor, Insets, Presenter, SourceCapture, SourceChange, SourceInput, at, line_height,
};
use crate::Palette;
use crate::frame::{CLEAR, passive_clearance};
use crate::surfaces::{Layer, Source};
use crate::viewport::{self, ButtonFade};
use gpui::{
    App, Bounds, ContentMask, DecorationRun, FontId, GlyphId, LineLayout, Pixels, Point, TextAlign,
    TextRun, Window, fill, font, point, px, rgb, size,
};

use pell_views::presentation::{
    SourceBinding, SourceRow, files::labels::START_WRITING, source_rows,
};
use std::{ops::Range, rc::Rc, sync::Arc};

mod blocks;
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
    len: usize,
    bytes: usize,
    width: Pixels,
}

impl RowMetrics {
    pub fn measure(input: &SourceInput, window: &Window) -> Rc<Self> {
        let shape = row_shaper(input, window);
        let rows = source_rows(&input.text).map(|source| Row {
            source,
            line: shape(&input.text[source.start..source.end]),
        });
        Rc::new(Self::from_rows(rows))
    }

    /// Rows measure the displayed text, so a composition is never blank.
    pub fn is_blank(&self, input: &SourceCapture) -> bool {
        self.bytes == 0 && !input.is_marked()
    }
}

fn row_shaper(input: &SourceCapture, window: &Window) -> impl Fn(&str) -> Arc<LineLayout> {
    let ink = crate::window_palette(window).ink;
    move |text| {
        let (font_size, run) = row_style(input, ink, text.len());
        window
            .text_system()
            .layout_line(text, font_size, &[run], None)
    }
}

fn row_style(input: &SourceCapture, ink: u32, len: usize) -> (Pixels, TextRun) {
    let family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "monospace"
    };
    let run = TextRun {
        len,
        font: font(family),
        color: rgb(ink).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    (px(14. * input.viewport().zoom.factor()), run)
}

fn row_decoration(source: SourceRow, ink: u32) -> DecorationRun {
    DecorationRun {
        len: u32::try_from(source.end - source.start).expect("bounded source row fits in u32"),
        color: rgb(ink).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// A glyph as GPUI places it, with its own opacity.
#[derive(Debug, PartialEq)]
struct DimmedGlyph {
    font: FontId,
    id: GlyphId,
    at: Point<Pixels>,
    emoji: bool,
    opacity: f32,
}

/// The glyphs of a row that can show in `clip`, in paint order and exactly where
/// `ShapedLine::paint` puts them. Opacity follows the place on screen. Styles
/// follow bytes, which run right to left or jump in bidirectional text.
/// `reach` is the widest glyph of a font.
fn dimmed_glyphs(
    line: &LineLayout,
    origin: Point<Pixels>,
    height: Pixels,
    clip: Range<Pixels>,
    fade: ButtonFade,
    reach: impl Fn(FontId) -> Pixels,
) -> impl Iterator<Item = DimmedGlyph> {
    let baseline = origin.y + (height - line.ascent - line.descent) / 2. + line.ascent;
    let (middle, half) = (origin.y + height * 0.5, line.font_size * 0.3);
    line.runs.iter().flat_map(move |run| {
        let (font, clip) = (run.font_id, clip.start - reach(run.font_id)..clip.end);
        run.glyphs.iter().filter_map(move |glyph| {
            let x = origin.x + glyph.position.x;
            (clip.start < x && x < clip.end).then(|| DimmedGlyph {
                font,
                id: glyph.id,
                at: point(x, baseline + glyph.position.y),
                emoji: glyph.is_emoji,
                opacity: fade.opacity(point(x + half, middle)),
            })
        })
    })
}

/// Paint a row beside the window buttons. The filter still receives full ink,
/// which it cannot tell apart after blurring. Color emoji keep full strength.
fn paint_dimmed(
    line: &LineLayout,
    origin: Point<Pixels>,
    height: Pixels,
    ink: u32,
    fade: ButtonFade,
    window: &mut Window,
) -> gpui::Result<()> {
    window.paint_layer(|window| {
        let clip = window.content_mask().bounds;
        let text = window.text_system().clone();
        let reach = |font| text.bounding_box(font, line.font_size).size.width;
        let clip = clip.left()..clip.right();
        for glyph in dimmed_glyphs(line, origin, height, clip, fade, reach) {
            if glyph.emoji {
                window.paint_emoji(glyph.at, glyph.font, glyph.id, line.font_size)?;
            } else {
                let color = gpui::Hsla::from(rgb(ink)).opacity(glyph.opacity);
                window.paint_glyph(glyph.at, glyph.font, glyph.id, line.font_size, color)?;
            }
        }
        Ok(())
    })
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

fn visible_rows(
    bounds: Bounds<Pixels>,
    first_top: Pixels,
    height: Pixels,
    rows: usize,
) -> Range<usize> {
    let first = ((bounds.top() - first_top) / height).floor() as usize;
    let end = ((bounds.bottom() - first_top) / height).ceil() as usize;
    first.min(rows)..end.min(rows)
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
    height: Pixels,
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
        window: &Window,
    ) -> Option<Rc<RowMetrics>> {
        if !self.matches_window(window) {
            return None;
        }
        self.exact_rows(input).or_else(|| {
            self.layout
                .rows
                .splice(presenter, &self.input, input, row_shaper(input, window))
        })
    }

    pub fn new(
        input: SourceCapture,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        window: &Window,
        rows: Rc<RowMetrics>,
    ) -> Self {
        let layout = Rc::new(Layout::for_editor(&input, bounds, editor, window, rows));
        let (metrics, reading) = layout.reading_position(input.binding());
        Self {
            layout,
            metrics,
            reading,
            input,
            tracking: editor.track_caret,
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
            |full| RowMetrics::measure(full, window),
        );
        Self::for_editor(input, bounds, editor, window, rows)
    }

    fn matches_viewport(
        &self,
        bounds: Bounds<Pixels>,
        insets: Insets,
        offset: Point<Pixels>,
    ) -> bool {
        self.bounds == bounds && self.insets == insets && self.offset == offset
    }

    fn for_editor(
        input: &SourceCapture,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        window: &Window,
        rows: Rc<RowMetrics>,
    ) -> Self {
        let insets = editor.insets;
        let mut layout = Self::place(
            input,
            bounds,
            insets,
            editor.offset,
            editor.offset_metrics,
            crate::window_palette(window),
            rows,
        );
        let caret = tracked_caret(editor.track_caret, input).map(|byte| layout.position(byte));
        layout.offset = scroll_position(
            layout.offset,
            layout.maximum,
            layout.content_bounds(),
            insets,
            caret,
            layout.height,
        );
        layout
    }

    pub(super) fn with_viewport(
        input: &SourceInput,
        bounds: Bounds<Pixels>,
        insets: Insets,
        offset: Point<Pixels>,
        offset_metrics: Option<ReadingPosition>,
        window: &Window,
    ) -> Self {
        Self::place(
            input,
            bounds,
            insets,
            offset,
            offset_metrics,
            crate::window_palette(window),
            RowMetrics::measure(input, window),
        )
    }

    fn place(
        input: &SourceCapture,
        bounds: Bounds<Pixels>,
        insets: Insets,
        offset: Point<Pixels>,
        offset_metrics: Option<ReadingPosition>,
        palette: Palette,
        rows: Rc<RowMetrics>,
    ) -> Self {
        let height = line_height(input.viewport().zoom);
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
            let start = row.source.column(range.start);
            let x = self.rows.glyphs.x_for_index(i, row.line, start);
            let end = if i < last {
                row.line.width + px(6.)
            } else {
                self.rows
                    .glyphs
                    .x_for_index(i, row.line, row.source.column(range.end))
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
        active: bool,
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
                self.paint_live(input, active, &mut source, window, cx);
                source
            },
        )
    }

    fn paint_live(
        &self,
        input: &SourceCapture,
        active: bool,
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
        if !input.selected().is_empty() {
            for rect in self.rects(input.selected()) {
                solid(rect, self.palette.selection, source, window);
            }
        }
        self.paint_text(px(0.), source.as_mut(), window, cx);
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
        if active {
            solid(
                self.caret(input.selection().head.byte),
                self.palette.ink,
                source,
                window,
            );
        }
        self.paint_scroll_thumb(source.as_mut(), window);
    }

    fn scroll_thumb(&self) -> Option<Bounds<Pixels>> {
        let right = self.bounds.right() - viewport::SCROLL_THUMB_INSET;
        let track = Bounds::from_corners(
            point(
                right - viewport::SCROLL_THUMB_WIDTH,
                self.bounds.top() + self.insets.above,
            ),
            point(right, self.bounds.bottom() - self.insets.below),
        );
        viewport::scroll_thumb(
            track,
            self.bounds.size.height,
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
        mut source: Option<&mut Source>,
        window: &mut Window,
        cx: &mut App,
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
            if let Some(source) = source.as_deref_mut() {
                source.line(origin, self.height, row.line, self.palette.ink);
            }
            if fade.reaches(origin.y, origin.y + self.height) {
                paint_dimmed(
                    row.line,
                    origin,
                    self.height,
                    self.palette.ink,
                    fade,
                    window,
                )
            } else {
                row.line.paint(
                    origin,
                    self.height,
                    TextAlign::Left,
                    None,
                    &[row_decoration(row.source, self.palette.ink)],
                    window,
                    cx,
                )
            }
            .expect("paint measured source row");
        }
    }

    pub(super) fn paint_passive(&self, window: &mut Window, cx: &mut App) {
        let shifted = Bounds::new(
            self.bounds.origin + point(px(0.), self.paint_clearance),
            self.bounds.size,
        );
        let bounds = self.bounds.intersect(&shifted);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.paint_text(self.paint_clearance, None, window, cx);
            self.paint_scroll_thumb(None, window);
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
    fn paint_decoration_matches_row_style_for_utf8_and_empty_rows() {
        let input = Presenter::untitled().source_input().expect("source");
        let text = "a\r\n中🦀\n";
        for source in source_rows(text) {
            let bytes = text[source.start..source.end].len();
            for ink in [0x123456, 0xabcdef] {
                let (_, run) = row_style(&input, ink, bytes);
                let decoration = row_decoration(source, ink);
                assert_eq!(decoration.len as usize, run.len);
                assert_eq!(decoration.color, run.color);
                assert_eq!(decoration.background_color, run.background_color);
                assert_eq!(decoration.underline, run.underline);
                assert_eq!(decoration.strikethrough, run.strikethrough);
            }
        }
    }

    #[test]
    fn rows_beside_the_window_buttons_dim_by_place_in_every_direction() {
        use gpui::{ShapedGlyph, ShapedRun};
        const COUNT: usize = 90;
        let fade = ButtonFade::at(px(740.));
        let origin = point(px(4.), px(20.));
        let everything = px(-1000.)..px(5000.);
        // The byte index of each glyph from left to right, two bytes apiece.
        let row = |index: &dyn Fn(usize) -> usize| LineLayout {
            font_size: px(14.),
            ascent: px(13.),
            descent: px(3.),
            len: 2 * COUNT,
            runs: (0..COUNT)
                .collect::<Vec<_>>()
                .chunks(30)
                .enumerate()
                .map(|(run, places)| ShapedRun {
                    font_id: FontId(run),
                    glyphs: places
                        .iter()
                        .map(|&i| ShapedGlyph {
                            id: GlyphId(i as u32),
                            position: point(px(8. * i as f32), px((i % 3) as f32)),
                            index: 2 * index(i),
                            is_emoji: i == 40,
                        })
                        .collect(),
                })
                .collect(),
            ..Default::default()
        };
        let dim = |line: &LineLayout, clip: Range<Pixels>| {
            dimmed_glyphs(line, origin, px(HEIGHT), clip, fade, |_| px(20.)).collect::<Vec<_>>()
        };
        let left_to_right = dim(&row(&|i| i), everything.clone());
        assert_eq!(left_to_right.len(), COUNT);
        for (i, glyph) in left_to_right.iter().enumerate() {
            // The same place GPUI derives for an unwrapped, left-aligned line.
            let x = origin.x + px(8. * i as f32);
            let y = origin.y + px((HEIGHT - 16.) / 2. + 13. + (i % 3) as f32);
            assert_eq!(
                (glyph.at, glyph.id, glyph.font, glyph.emoji),
                (point(x, y), GlyphId(i as u32), FontId(i / 30), i == 40)
            );
        }
        let faintest = |glyphs: &[DimmedGlyph]| glyphs.iter().map(|g| g.opacity).fold(1., f32::min);
        assert!(faintest(&left_to_right) < 0.2);
        // Dimming is local: it starts, eases and ends within the row.
        assert!(left_to_right[20..].iter().all(|glyph| glyph.opacity == 1.));
        for pair in left_to_right.windows(2) {
            assert!((pair[1].opacity - pair[0].opacity).abs() < 0.5);
        }
        // Hebrew or Arabic, then a reversed middle run, then reversed runs.
        let orders: [&dyn Fn(usize) -> usize; 3] = [
            &|i| COUNT - 1 - i,
            &|i| if i / 30 == 1 { 89 - i } else { i },
            &|i| (2 - i / 30) * 30 + i % 30,
        ];
        for order in orders {
            assert_eq!(dim(&row(order), everything.clone()), left_to_right);
        }
        // A long row only considers what can show.
        let shown = dim(&row(&|i| COUNT - 1 - i), px(100.)..px(200.));
        assert_eq!(shown, left_to_right[10..25]);
        assert!(!fade.reaches(px(90.), px(90. + HEIGHT)));
        assert!(!ButtonFade::default().reaches(px(20.), px(20. + HEIGHT)));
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
                Palette::for_scheme(crate::ColorScheme::Light),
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
                palette,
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
            Palette::for_scheme(crate::ColorScheme::Light),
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
                Palette::for_scheme(crate::ColorScheme::Light),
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
            assert_eq!(line_height(zoom), px(HEIGHT * scale));
            let bounds = Bounds::new(Point::default(), size(px(430.), px(390.)));
            let max = scroll_limit(bounds, Insets::default(), px(0.), 50, line_height(zoom));
            assert_eq!(max.y, line_height(zoom) * 50. - bounds.size.height);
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
