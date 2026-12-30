//! Answers for the shared painter from the measured, unwrapped rows of any
//! surface. An adapter only says where its rows are and which bytes they hold.
//!
//! GPUI's line layout has no bidi levels, paragraph direction or text. A run's
//! direction follows from the order of its bytes, so one cluster alone reads
//! from left to right. A row counts as right to left only if all of it runs
//! backwards. A mixed row can have either base and keeps the left one.
//!
//! Glyphs count from left to right, whatever order they were painted in. Only
//! the text tells a letter that steps back from an offset mark, so such places
//! are resolved once, while the line is measured.
//!
//! The painted caret stays where input puts it: at the first glyph painted for
//! this byte or a later one. In reversed text that can differ from `stop`.
use super::Painter;
use crate::{Palette, surfaces::Source};
use gpui::{LineLayout, Pixels, Point, Window};
use pell_design::caret::{
    Direction, LINE_BREAK, LINE_START, Position, Row, RowId, Shaped, Side, Spans, Stop,
};
use pell_views::presentation::{SourceRow, shell::graphemes};
use std::{
    cell::{OnceCell, RefCell},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

#[cfg(test)]
pub(crate) mod tests;

/// Lines of this many bytes are always indexed when they are measured.
pub(crate) const LONG: usize = 1024;
const MAX_SLICE: usize = 4096;

fn needs_paint_index(line: &LineLayout) -> bool {
    line.len >= LONG || line.runs.iter().map(|run| run.glyphs.len()).sum::<usize>() > MAX_SLICE
}

/// A selected character without width still shows as much as a caret.
const MARK: f64 = 2.;

/// One measured row and the bytes it holds.
pub(crate) struct Line<'a> {
    pub layout: &'a LineLayout,
    pub source: SourceRow,
    pub id: RowId,
    /// A row without an index is short and painted from left to right.
    pub visual: Option<&'a Rc<Visual>>,
}

impl Line<'_> {
    pub(super) fn advance(&self) -> f32 {
        let n = self.visual.map_or_else(
            || self.layout.runs.iter().map(|run| run.glyphs.len()).sum(),
            |v| v.count,
        );
        (f32::from(self.layout.width) / n.max(1) as f32).max(1.)
    }

    pub(crate) fn safe(&self) -> bool {
        self.visual.map_or_else(|| ordered(self.layout), |v| v.safe)
    }

    pub(super) fn boundary(&self, column: usize) -> bool {
        if column == 0 || column == self.layout.len {
            return true;
        }
        if self
            .visual
            .and_then(|v| v.characters.as_ref())
            .is_some_and(|starts| starts.binary_search(&column).is_err())
        {
            return false;
        }
        if let Some(index) = self.visual.and_then(|v| v.paint.as_ref()) {
            return index
                .stops
                .binary_search_by_key(&column, |&(byte, _)| byte)
                .is_ok();
        }
        glyphs(self.layout).any(|(byte, _)| byte == column)
    }

    pub(super) fn count(&self, bytes: Range<usize>) -> usize {
        let Some(starts) = self.visual.and_then(|v| v.characters.as_ref()) else {
            return bytes.len().min(3);
        };
        let first = starts.partition_point(|&byte| byte < bytes.start);
        starts[first..]
            .iter()
            .take(3)
            .take_while(|&&byte| byte < bytes.end)
            .count()
    }

    fn indexed(&self) -> Rc<Visual> {
        self.visual
            .cloned()
            .unwrap_or_else(|| Rc::new(Visual::new(self.layout, None)))
    }

    fn reversed(&self) -> bool {
        self.visual.map_or_else(
            || falling(glyphs(self.layout).map(|(byte, _)| byte)),
            |visual| visual.reversed,
        )
    }
}

/// The rows of one surface, in window coordinates. Edges are f64, so a distant
/// row or column keeps its fraction until a nearby origin is subtracted.
pub(crate) trait Lines {
    fn count(&self) -> usize;
    /// The rows that the mask can show.
    fn visible(&self) -> Range<usize>;
    /// The row that owns a byte.
    fn owner(&self, byte: usize) -> usize;
    fn line(&self, index: usize) -> Option<Line<'_>>;
    fn left(&self) -> f64;
    /// Also answers for the row after the last one.
    fn top(&self, index: usize) -> f64;
    /// The x within its row that input uses for a column.
    fn input(&self, index: usize, column: usize) -> Pixels;
}

/// Lines relative to an origin near the viewport.
pub(crate) struct Shape<'a, T> {
    pub lines: &'a T,
    pub origin: Point<Pixels>,
    pub palette: Palette,
}

impl<'a, T: Lines> Shape<'a, T> {
    pub(crate) fn visible_in(&self, clip: gpui::Bounds<Pixels>) -> Range<usize> {
        let visible = self.lines.visible();
        let mask = clip - self.origin;
        let start = partition(visible.clone(), |i| {
            self.top(i + 1) <= f32::from(mask.top())
        });
        let end = partition(start..visible.end, |i| {
            self.top(i) < f32::from(mask.bottom())
        });
        start..end
    }

    pub fn paint_selection(
        &self,
        bytes: Range<usize>,
        active: bool,
        source: &mut Option<Source>,
        window: &mut Window,
    ) {
        if bytes.is_empty() {
            return;
        }
        let (rows, visible) = (
            self.lines.count(),
            self.visible_in(window.content_mask().bounds),
        );
        self.painter(source, window)
            .selection(self, rows, visible, bytes, active);
    }

    pub(crate) fn painter<'b>(
        &self,
        source: &'b mut Option<Source>,
        window: &'b mut Window,
    ) -> Painter<'b> {
        Painter {
            origin: self.origin,
            palette: self.palette,
            source,
            window,
        }
    }

    pub(crate) fn at(&self, index: usize) -> Line<'a> {
        self.lines.line(index).expect("measured row")
    }

    fn left(&self) -> f64 {
        self.lines.left() - wide(self.origin.x)
    }

    pub fn top(&self, index: usize) -> f32 {
        (self.lines.top(index) - wide(self.origin.y)) as f32
    }

    /// The place input, scrolling and accessibility already use. Only its x is
    /// drawn, so it does not claim a direction.
    pub fn input(&self, index: usize, byte: usize) -> Stop {
        let line = self.at(index);
        let column = line.source.column(byte);
        let x = line
            .visual
            .and_then(|v| v.indexed_input(line.layout, column))
            .unwrap_or_else(|| self.lines.input(index, column));
        Stop {
            position: Position {
                byte,
                side: if column < line.layout.len {
                    Side::Next
                } else {
                    Side::Previous
                },
            },
            x: (self.left() + wide(x)) as f32,
            direction: Direction::Ltr,
        }
    }

    fn selected(&self, index: usize, bytes: &Range<usize>) -> Option<Selected<'a>> {
        let row = self.lines.line(index)?;
        let source = row.source;
        if bytes.start.max(source.start) >= bytes.end.min(source.next) {
            return None;
        }
        let (line, width) = (row.layout, wide(row.layout.width));
        let columns = source.column(bytes.start)..source.column(bytes.end);
        let reversed = row.reversed();
        let text = if columns.is_empty() {
            Text::Nothing
        } else if columns == (0..line.len) {
            Text::Whole
        } else {
            let visual = row.indexed();
            let bytes = visual.whole_clusters(line, columns);
            Text::Part(Part {
                line,
                visual,
                bytes,
            })
        };
        let begins = match &text {
            Text::Nothing => line.len == 0,
            Text::Whole => true,
            Text::Part(part) => part.reaches_start(reversed),
        };
        // Either half of CRLF shows the whole break.
        let breaks = bytes.end > source.end && source.next > source.end;
        let (start, end) = if reversed { (width, 0.) } else { (0., width) };
        Some(Selected {
            text,
            width,
            line_start: begins.then_some(start),
            line_break: breaks.then_some(end),
            reversed,
        })
    }
}

impl<T: Lines> Shaped for Shape<'_, T> {
    fn row(&self, index: usize) -> Row {
        let row = self.at(index);
        let line = row.layout;
        let (top, bottom) = (self.top(index), self.top(index + 1));
        let (ascent, descent) = (f32::from(line.ascent), f32::from(line.descent));
        Row {
            id: row.id,
            top,
            bottom,
            baseline: top + (bottom - top - ascent - descent) * 0.5 + ascent,
            ascent,
            descent,
            font_size: line.font_size.into(),
            direction: if row.reversed() {
                Direction::Rtl
            } else {
                Direction::Ltr
            },
        }
    }

    fn stop(&self, index: usize, position: Position) -> Option<Stop> {
        if self.lines.owner(position.byte) != index {
            return None;
        }
        let row = self.at(index);
        let column = row.source.column(position.byte);
        let (x, direction) = if row.layout.len == 0 {
            (0., Direction::Ltr)
        } else {
            row.indexed().stop(row.layout, column, position.side)?
        };
        Some(Stop {
            position,
            x: (self.left() + x) as f32,
            direction,
        })
    }

    fn nearest(&self, index: usize, x: f32) -> Option<Stop> {
        let row = self.lines.line(index)?;
        let (column, side) = if row.layout.len == 0 {
            (0, Side::Next)
        } else {
            row.indexed()
                .nearest(row.layout, f64::from(x) - self.left())?
        };
        let byte = row.source.start + column;
        self.stop(index, Position { byte, side })
    }

    fn spans(&self, index: usize, bytes: Range<usize>, clip: Range<f32>) -> Spans {
        let Some(selected) = self.selected(index, &bytes) else {
            return Spans::default();
        };
        let left = self.left();
        let at = |x: f64| (left + x) as f32;
        let clip = f64::from(clip.start) - left..f64::from(clip.end) - left;
        Spans {
            intervals: selected
                .visible(clip)
                .into_iter()
                .map(|span| at(span.start)..at(span.end))
                .collect(),
            line_start: selected.line_start.map(at),
            line_break: selected.line_break.map(at),
        }
    }

    fn joins_outside(&self, index: usize, adjacent: usize, bytes: Range<usize>, x: f32) -> bool {
        // No overlap was found inside, so any overlap lies past a cut.
        self.selected(index, &bytes)
            .and_then(|row| row.extent(f64::from(x) - self.left()))
            .zip(self.selected(adjacent, &bytes))
            .is_some_and(|(extent, other)| other.touches(&extent))
    }
}

pub(crate) fn wide(value: Pixels) -> f64 {
    f32::from(value).into()
}

/// The byte and position of each glyph in paint order.
fn glyphs(line: &LineLayout) -> impl Iterator<Item = (usize, f64)> + '_ {
    line.runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (glyph.index, wide(glyph.position.x)))
}

/// Whether bytes only run backwards from left to right. Ordinary text answers at
/// its second letter.
fn falling(mut bytes: impl Iterator<Item = usize>) -> bool {
    let Some(mut last) = bytes.next() else {
        return false;
    };
    let mut fell = false;
    bytes.all(|byte| {
        fell |= byte < last;
        byte <= std::mem::replace(&mut last, byte)
    }) && fell
}

enum Text<'a> {
    Nothing,
    Whole,
    Part(Part<'a>),
}

/// The selected part of one row, in the line's own coordinates.
struct Selected<'a> {
    text: Text<'a>,
    width: f64,
    line_start: Option<f64>,
    line_break: Option<f64>,
    reversed: bool,
}

impl Selected<'_> {
    /// What Design adds outside the left and right edge of the line.
    fn margins(&self) -> [Option<Range<f64>>; 2] {
        let start = self.line_start.map(|_| f64::from(LINE_START));
        let end = self.line_break.map(|_| f64::from(LINE_BREAK));
        let (left, right) = if self.reversed {
            (end, start)
        } else {
            (start, end)
        };
        [
            left.map(|size| -size..0.),
            right.map(|size| self.width..self.width + size),
        ]
    }

    fn visible(&self, clip: Range<f64>) -> Vec<Range<f64>> {
        let mut spans = match &self.text {
            Text::Nothing => Vec::new(),
            Text::Whole => std::iter::once(0. ..self.width).collect(),
            Text::Part(part) => part.visible(clip),
        };
        let margins = self.margins();
        spans.retain_mut(|span| {
            if span.start < span.end {
                return true;
            }
            // Text without width shows by itself unless a margin touches it.
            span.end = span.start + MARK;
            !margins
                .iter()
                .flatten()
                .any(|margin| margin.start <= span.start && span.start <= margin.end)
        });
        spans
    }

    /// The whole selected interval around x, however far it continues.
    fn extent(&self, x: f64) -> Option<Range<f64>> {
        let [left, right] = self.margins();
        let outside = [&left, &right]
            .into_iter()
            .flatten()
            .find(|margin| margin.start <= x && x <= margin.end);
        let inside = x.clamp(0., self.width);
        let text = match &self.text {
            Text::Nothing => None,
            Text::Whole => Some(0. ..self.width),
            Text::Part(part) => part.extent(inside),
        }
        .filter(|_| outside.is_some() || inside == x);
        let mut extent = match (text, outside) {
            (Some(text), _) => text,
            (None, margin) => margin?.clone(),
        };
        if let Some(left) = left.filter(|_| extent.start <= 0.) {
            extent.start = left.start;
        }
        if let Some(right) = right.filter(|_| extent.end >= self.width) {
            extent.end = right.end;
        }
        Some(extent)
    }

    fn touches(&self, range: &Range<f64>) -> bool {
        self.margins()
            .iter()
            .flatten()
            .any(|margin| overlap(margin, range))
            || match &self.text {
                Text::Nothing => false,
                Text::Whole => overlap(&(0. ..self.width), range),
                Text::Part(part) => part.touches(range),
            }
    }
}

fn overlap(a: &Range<f64>, b: &Range<f64>) -> bool {
    a.start < b.end && b.start < a.end
}

/// Whole clusters of a line, from one byte up to another.
struct Part<'a> {
    line: &'a LineLayout,
    visual: Rc<Visual>,
    bytes: Range<usize>,
}

impl Part<'_> {
    fn span(&self, places: &Range<usize>) -> Range<f64> {
        let start = self.visual.edge(self.line, places.start);
        start..self.visual.edge(self.line, places.end).max(start)
    }

    /// The selected places of one stretch. They are always contiguous.
    fn covered(&self, stretch: usize) -> Option<Range<usize>> {
        let Range { start, end } = self.bytes;
        let find = |test: &dyn Fn(usize) -> bool| self.visual.search(self.line, stretch, test);
        let places = match self.visual.stretches[stretch].direction {
            Direction::Ltr => find(&|byte| byte < start)..find(&|byte| byte < end),
            Direction::Rtl => find(&|byte| byte >= end)..find(&|byte| byte >= start),
        };
        (!places.is_empty()).then_some(places)
    }

    fn reaches_start(&self, reversed: bool) -> bool {
        let last = self.visual.stretches.len().checked_sub(1);
        last.is_some_and(|last| {
            self.covered(if reversed { last } else { 0 })
                .is_some_and(|places| {
                    if reversed {
                        places.end == self.visual.count
                    } else {
                        places.start == 0
                    }
                })
        })
    }

    fn visible(&self, clip: Range<f64>) -> Vec<Range<f64>> {
        let stretches = &self.visual.stretches;
        let first = stretches
            .partition_point(|stretch| stretch.x <= clip.start)
            .saturating_sub(1);
        let mut spans: Vec<Range<f64>> = Vec::new();
        for (index, stretch) in stretches.iter().enumerate().skip(first) {
            if stretch.x >= clip.end {
                break;
            }
            let Some(places) = self.covered(index) else {
                continue;
            };
            let next = self.span(&places);
            match spans.last_mut() {
                Some(last) if next.start <= last.end => last.end = last.end.max(next.end),
                _ => spans.push(next),
            }
        }
        spans
    }

    /// Whether every one of these stretches is selected.
    fn inside(&self, stretches: Range<usize>) -> bool {
        stretches.is_empty() || {
            let [low, high] = self.visual.bounds(stretches);
            self.bytes.start <= low && high <= self.bytes.end
        }
    }

    fn extent(&self, x: f64) -> Option<Range<f64>> {
        let visual = &self.visual;
        let at = visual
            .stretches
            .partition_point(|stretch| stretch.x <= x)
            .checked_sub(1)?;
        let places = self.covered(at)?;
        let mut extent = self.span(&places);
        if x < extent.start || extent.end < x {
            return None;
        }
        let count = visual.stretches.len();
        if places.end == visual.end(at) {
            // Selected neighbours continue it, then perhaps part of one more.
            let next = partition(at + 1..count, |next| self.inside(at + 1..next + 1));
            extent.end = visual.left(self.line, next);
            if next < count
                && let Some(places) = self.covered(next)
                && places.start == visual.stretches[next].first
            {
                extent.end = self.span(&places).end;
            }
        }
        if places.start == visual.stretches[at].first {
            let first = partition(0..at, |first| !self.inside(first..at));
            extent.start = visual.left(self.line, first);
            if let Some(previous) = first.checked_sub(1)
                && let Some(places) = self.covered(previous)
                && places.end == visual.end(previous)
            {
                extent.start = self.span(&places).start;
            }
        }
        Some(extent)
    }

    /// Only asked of a row that shares the selection with a neighbour. Its part
    /// then reaches the start or end of the line, so the outer bytes of a group
    /// of stretches tell whether any of them is selected.
    fn touches(&self, range: &Range<f64>) -> bool {
        let stretches = &self.visual.stretches;
        let first = stretches
            .partition_point(|stretch| stretch.x <= range.start)
            .saturating_sub(1);
        let end = stretches.partition_point(|stretch| stretch.x < range.end);
        let Some(last) = end.checked_sub(1).filter(|last| first <= *last) else {
            return false;
        };
        let partly = |stretch| {
            self.covered(stretch)
                .is_some_and(|places| overlap(&self.span(&places), range))
        };
        partly(first)
            || partly(last)
            || (first + 1 < last && {
                let [low, high] = self.visual.bounds(first + 1..last);
                low < self.bytes.end && self.bytes.start < high
            })
    }
}

/// The first index for which the test fails. It must not hold again later.
fn partition(range: Range<usize>, test: impl Fn(usize) -> bool) -> usize {
    let Range { mut start, mut end } = range;
    while start < end {
        let middle = start + (end - start) / 2;
        if test(middle) {
            start = middle + 1;
        } else {
            end = middle;
        }
    }
    start
}

/// The graphemes of several characters that hold these bytes, in text order. Each
/// part of the text is read once, however many bytes share a grapheme, and the
/// rest is not read.
fn graphemes_at(text: &str, mut bytes: Vec<usize>) -> Vec<Range<usize>> {
    bytes.sort_unstable();
    bytes.dedup();
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut read = 0;
    for byte in bytes {
        if byte < read {
            continue;
        }
        let through = text
            .get(byte..)
            .and_then(|rest| rest.chars().next())
            .map(|first| byte + first.len_utf8());
        if let Some(through) = through
            && let Some((at, _)) = graphemes(&text[read..through]).next_back()
            && let Some((_, whole)) = graphemes(&text[read + at..]).next()
        {
            let start = read + at;
            read = start + whole.len();
            if whole.chars().nth(1).is_some() {
                found.push(start..read);
            }
        }
    }
    found
}

/// The first byte and left edge of each letter from left to right.
struct Letters {
    places: Vec<(usize, f64)>,
    // How many glyphs were grouped and compared, rather than only copied.
    #[cfg(test)]
    arranged: usize,
}

impl Letters {
    /// Only a line whose glyphs step back, share a position or share a letter needs
    /// this. Each group of such glyphs is arranged by itself, and the rest keep
    /// their place.
    fn new(line: &LineLayout, text: &str) -> Option<Self> {
        let sorted = glyphs(line).is_sorted_by(|a, b| a.1 < b.1 || a == b);
        // Without other characters, no two bytes of a sorted line share a letter.
        if sorted && text.is_ascii() {
            return None;
        }
        let all: Vec<_> = glyphs(line).collect();
        let mut lowest = f64::INFINITY;
        let mut lows: Vec<_> = all
            .iter()
            .rev()
            .map(|(_, x)| {
                lowest = lowest.min(*x);
                lowest
            })
            .collect();
        lows.reverse();
        // Whether a glyph belongs to a group with the glyph painted before it.
        let mut highest = f64::NEG_INFINITY;
        let mut joined: Vec<_> = all
            .iter()
            .zip(lows)
            .map(|((_, x), low)| {
                let joined = highest >= low;
                highest = highest.max(*x);
                joined
            })
            .collect();
        let unclear = (0..all.len())
            .filter(|&i| {
                joined[i]
                    || joined.get(i + 1) == Some(&true)
                    || text
                        .as_bytes()
                        .get(all[i].0)
                        .is_some_and(|byte| !byte.is_ascii())
            })
            .map(|i| all[i].0)
            .collect();
        let known = graphemes_at(text, unclear);
        let owner = |byte: usize| {
            known
                .partition_point(|grapheme| grapheme.start <= byte)
                .checked_sub(1)
                .map(|at| &known[at])
                .filter(|grapheme| byte < grapheme.end)
                .map_or(byte, |grapheme| grapheme.start)
        };
        let shared = |pair: &[(usize, f64)]| owner(pair[0].0) == owner(pair[1].0);
        if sorted
            && !all
                .windows(2)
                .any(|pair| pair[0].0 != pair[1].0 && shared(pair))
        {
            return None;
        }
        // A group also takes in the rest of its letters.
        for (i, pair) in all.windows(2).enumerate() {
            joined[i + 1] |= shared(pair);
        }

        let mut letters = Self {
            places: Vec::with_capacity(all.len()),
            #[cfg(test)]
            arranged: 0,
        };
        let mut scratch = Scratch::default();
        let mut start = 0;
        while start < all.len() {
            let end = (start + 1..all.len())
                .find(|&i| !joined[i])
                .unwrap_or(all.len());
            if end == start + 1 {
                letters.places.push(all[start]);
            } else {
                scratch.arrange(&all[start..end], owner, text, &mut letters.places);
                #[cfg(test)]
                {
                    letters.arranged += end - start;
                }
            }
            start = end;
        }
        Some(letters)
    }
}

/// One glyph of a group, with the first byte of its grapheme.
struct Piece {
    owner: usize,
    byte: usize,
    place: usize,
    x: f64,
}

/// One letter of a group, with the glyphs of its first byte as its base.
struct Letter {
    place: usize,
    byte: usize,
    base: Range<f64>,
    pieces: Range<usize>,
}

/// Shared by all groups of a line, so a letter needs no memory of its own.
#[derive(Default)]
struct Scratch {
    pieces: Vec<Piece>,
    letters: Vec<Letter>,
    probe: String,
}

impl Scratch {
    /// Append the letters of one group from left to right. A mark that steps back
    /// stays with its letter. Two letters are put in order only if the later one
    /// lies wholly to the left.
    fn arrange(
        &mut self,
        group: &[(usize, f64)],
        owner: impl Fn(usize) -> usize,
        text: &str,
        places: &mut Vec<(usize, f64)>,
    ) {
        let Self {
            pieces,
            letters,
            probe,
        } = self;
        pieces.clear();
        letters.clear();
        pieces.extend(group.iter().enumerate().map(|(place, &(byte, x))| Piece {
            owner: owner(byte),
            byte,
            place,
            x,
        }));
        pieces.sort_unstable_by_key(|piece| (piece.owner, piece.byte, piece.place));
        let mut read = 0;
        for own in pieces.chunk_by(|a, b| a.owner == b.owner) {
            let first = &own[0];
            let mut letter = Letter {
                place: first.place,
                byte: first.byte,
                base: first.x..first.x,
                pieces: read..read + own.len(),
            };
            for piece in own.iter().take_while(|piece| piece.byte == first.byte) {
                letter.place = piece.place;
                letter.base = letter.base.start.min(piece.x)..letter.base.end.max(piece.x);
            }
            read += own.len();
            letters.push(letter);
        }
        letters.sort_unstable_by_key(|letter| letter.place);
        let mut right = f64::NEG_INFINITY;
        let ordered = letters.iter().all(|letter| {
            let after = letter.base.end >= right;
            right = right.max(letter.base.start);
            after
        });
        if !ordered {
            letters.sort_by(|a, b| a.base.end.total_cmp(&b.base.end));
        }
        let mut before = places.last().map(|(byte, _)| *byte);
        for tied in letters.chunk_by_mut(|a, b| a.base.end == b.base.end) {
            if tied.len() > 1 {
                settle(tied, before, text);
            }
            before = tied.last().map(|letter| letter.byte);
        }

        let mut last = places.last().map_or(f64::NEG_INFINITY, |(_, x)| *x);
        for letter in letters.iter() {
            // A vowel sign or consonant painted before the base can begin the
            // letter. A mark above or below never moves this edge.
            let mut left = letter.base.end;
            for piece in &pieces[letter.pieces.clone()] {
                if piece.place <= letter.place
                    && last < piece.x
                    && piece.x < left
                    && !extends(text, piece.byte, probe)
                {
                    left = piece.x;
                }
            }
            last = last.max(left);
            places.push((letter.byte, last));
        }
    }
}

/// Order letters at one position. All but the last have no width there. Those
/// lie left of the visible letter, so earlier bytes mean text that runs from
/// left to right and later bytes mean reversed text.
fn settle(tied: &mut [Letter], before: Option<usize>, text: &str) {
    let mut visible = tied
        .iter()
        .map(|letter| letter.byte)
        .filter(|&byte| !invisible(text, byte));
    let shown = visible.next();
    if visible.next().is_some() {
        // The text does not tell which one has a width.
        return;
    }
    tied.sort_unstable_by_key(|letter| {
        let rising = match shown {
            Some(shown) => letter.byte < shown,
            None => before.is_none_or(|before| before < letter.byte),
        };
        let order = if rising {
            letter.byte
        } else {
            usize::MAX - letter.byte
        };
        (Some(letter.byte) == shown, order)
    });
}

/// Whether a character only extends the one before it. A spacing vowel sign also
/// belongs to its letter, but unlike a mark it cannot stand inside an emoji
/// sequence, which is how the grapheme rules tell them apart.
fn extends(text: &str, byte: usize, probe: &mut String) -> bool {
    let Some(first) = text.get(byte..).and_then(|rest| rest.chars().next()) else {
        return false;
    };
    probe.clear();
    probe.extend(['\u{a9}', first, '\u{200d}', '\u{a9}']);
    graphemes(probe).nth(1).is_none()
}

/// Characters that Unicode leaves without a visible form of their own.
fn invisible(text: &str, byte: usize) -> bool {
    text.get(byte..)
        .and_then(|rest| rest.chars().next())
        .is_some_and(|first| {
            matches!(
                first,
                '\u{ad}'
                    | '\u{61c}'
                    | '\u{180e}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}'
                    | '\u{feff}'
            )
        })
}

/// Glyphs from left to right whose clusters continue one another's bytes.
struct Stretch {
    first: usize,
    x: f64,
    bytes: Range<usize>,
    direction: Direction,
}

/// Finds places in one immutable line without walking it. An ordinary line is a
/// single stretch, whatever its fonts. A place is a glyph, or a whole letter if
/// the line needs that. Building sorts only stretches and groups of such glyphs.
#[derive(Default)]
pub(crate) struct Visual {
    // Where each run starts among all glyphs, which are the places if there are
    // no letters.
    runs: Vec<usize>,
    letters: Option<Letters>,
    reversed: bool,
    safe: bool,
    characters: Option<Box<[usize]>>,
    paint: Option<Box<PaintIndex>>,
    count: usize,
    stretches: Vec<Stretch>,
    // Stretches by their first byte.
    logical: Vec<usize>,
    // A segment tree of the lowest and highest byte.
    tree: Vec<[usize; 2]>,
    #[cfg(test)]
    probes: std::cell::Cell<usize>,
}

fn ordered(line: &LineLayout) -> bool {
    glyphs(line).is_sorted_by(|a, b| a.0 <= b.0 && (line.len < LONG || a.1 <= b.1))
}

#[test]
fn cold_alternating_runs_measure_each_font_once_and_keep_overhang() {
    use gpui::{Bounds, FontId, point, px, size};
    let points: Vec<_> = (0..8192).map(|i| (i, i as f32 * 8.)).collect();
    let runs: Vec<_> = points.chunks(1).collect();
    let mut line = tests::shape(points.len(), 65536., &runs);
    for (i, run) in line.runs.iter_mut().enumerate() {
        run.font_id = FontId(i % 2);
        let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
        glyphs[0].is_emoji = i % 2 == 1;
        run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
    }
    let index = PaintIndex::new(&line);
    for expected in [2, 0] {
        let mut visits = 0;
        let margin = index.margin(line.font_size, 2., |font| {
            visits += 1;
            let width = if font == FontId(1) { 32. } else { 12. };
            Bounds::new(point(px(-8.), px(0.)), size(px(width), px(16.)))
        });
        assert_eq!((visits, margin), (expected, px(55.)));
        let part = index
            .slice(&line, px(32768.) - margin..px(32776.) + margin)
            .expect("narrow slice");
        assert_eq!(
            glyphs(&part).map(|(i, _)| i).collect::<Vec<_>>(),
            (4090..4104).collect::<Vec<_>>()
        );
        assert!(index.visits.take() <= 30);
    }
}

#[test]
fn dense_slice_counts_only_visible_glyphs_and_reuses_the_fallback() {
    for count in [4095, 4096, 4097] {
        let mut points = vec![(0, 0.); count];
        points.extend(std::iter::repeat_n((1, 900.), 5000));
        let line = tests::shape(2, 1000., &[&points]);
        let visual = Visual::measured(&line, "ab").expect("short but dense");
        let index = visual.paint.as_ref().expect("dense row has a paint index");
        let visible = || index.slice(&line, gpui::px(-10.)..gpui::px(10.));
        let first = visible();
        assert_eq!(first.is_some(), count <= 4096);
        if let Some(first) = first {
            assert_eq!(glyphs(&first).count(), count);
        }
        assert!((1..=32).contains(&visual.take_visits()));
        for _ in 0..3 {
            assert_eq!(visible().is_some(), count <= 4096);
            assert_eq!(visual.take_visits(), 0);
        }
        let empty = index
            .slice(&line, gpui::px(100.)..gpui::px(200.))
            .expect("empty slice remains within budget");
        assert_eq!(glyphs(&empty).count(), 0);
        assert_eq!(visible().is_some(), count <= 4096);
        assert!(visual.take_visits() <= 64);
    }
}

#[test]
fn measured_clusters_skip_hidden_places_across_the_slice_budget() {
    use gpui::px;
    for count in [4096, 4097, 4098] {
        let len = 128 * 1024;
        let mut first = vec![(0, 0.); count - 1];
        // Paint a distant glyph before the second visible cluster.
        first.push((2, 900.));
        let mut rest = vec![(1, 8.)];
        rest.extend((3..len).map(|byte| (byte, 900. + (byte - 2) as f32 * 8.)));
        let line = tests::shape(len, len as f32 * 8. + 900., &[&first, &rest]);
        let visual = Visual::measured(&line, &"a".repeat(len)).expect("indexed line");
        let index = visual.paint.as_ref().expect("paint index");
        let slice = index.slice(&line, px(-10.)..px(12.));
        assert_eq!(slice.is_some(), count == 4096);
        visual.probes.set(0);
        let visible = visual
            .visible_clusters(&line, -10.0..12.0)
            .collect::<Vec<_>>();
        assert_eq!(visible, [(0..1, 0.0..8.0), (1..2, 8.0..900.0)]);
        assert!(visual.probes.get() < 128);
    }
}

#[test]
fn sparse_paint_keeps_run_order_and_reuses_the_visible_slice() {
    let line = tests::shape(
        100_000,
        900_000.,
        &[
            &[(80_000, 640_000.), (2, 16.), (2, 15.)],
            &[(4, 32.), (0, 0.)],
        ],
    );
    let index = PaintIndex::new(&line);
    for column in [0, 2, 4, 80_000, 80_001] {
        assert_eq!(index.input(&line, column), line.x_for_index(column));
    }
    let narrow = || {
        index
            .slice(&line, gpui::px(10.)..gpui::px(35.))
            .expect("slice")
    };
    let row = narrow();
    assert!(Arc::ptr_eq(&row, &narrow()));
    assert_eq!(row.runs.len(), 2);
    assert_eq!(
        glyphs(&row).collect::<Vec<_>>(),
        [(2, 16.), (2, 15.), (4, 32.)]
    );
    assert_eq!((row.width, row.len), (line.width, line.len));
    let far = index
        .slice(&line, gpui::px(639_990.)..gpui::px(640_010.))
        .expect("far");
    assert_eq!(glyphs(&far).collect::<Vec<_>>(), [(80_000, 640_000.)]);
}

struct Slice {
    clip: Range<Pixels>,
    // None remembers a dense slice without retaining its glyphs.
    line: Option<Arc<LineLayout>>,
}

/// Keep source order separate from horizontal search order.
struct PaintIndex {
    positions: Vec<(usize, usize)>,
    // The first glyph in paint order whose source index reaches a byte.
    stops: Vec<(usize, Pixels)>,
    #[cfg(test)]
    visits: std::cell::Cell<usize>,
    // Every run of one font has the same bounds at this line's size.
    fonts: Box<[gpui::FontId]>,
    reach: OnceCell<Pixels>,
    last: RefCell<Option<Slice>>,
}

impl PaintIndex {
    fn new(line: &LineLayout) -> Self {
        let mut positions = Vec::new();
        let mut stops = Vec::new();
        let mut fonts = std::collections::HashSet::new();
        for (r, run) in line.runs.iter().enumerate() {
            fonts.insert(run.font_id);
            for (g, glyph) in run.glyphs.iter().enumerate() {
                positions.push((r, g));
                if stops.last().is_none_or(|&(byte, _)| byte < glyph.index) {
                    stops.push((glyph.index, glyph.position.x));
                }
            }
        }
        let x = |&(r, g): &(usize, usize)| f32::from(line.runs[r].glyphs[g].position.x);
        if !positions.is_sorted_by(|a, b| x(a) <= x(b)) {
            positions.sort_unstable_by(|a, b| x(a).total_cmp(&x(b)));
        }
        Self {
            positions,
            stops,
            #[cfg(test)]
            visits: Default::default(),
            fonts: fonts.into_iter().collect(),
            reach: OnceCell::new(),
            last: RefCell::new(None),
        }
    }

    fn margin(
        &self,
        size: Pixels,
        scale: f32,
        mut bounds: impl FnMut(gpui::FontId) -> gpui::Bounds<Pixels>,
    ) -> Pixels {
        let reach = *self.reach.get_or_init(|| {
            self.fonts.iter().fold(size, |reach, &font| {
                let b = bounds(font);
                reach.max(b.size.width + b.origin.x.abs())
            })
        });
        reach + gpui::px(14. + 2. / scale)
    }

    fn input(&self, line: &LineLayout, column: usize) -> Pixels {
        let at = self.stops.partition_point(|&(byte, _)| {
            #[cfg(test)]
            self.visits.set(self.visits.get() + 1);
            byte < column
        });
        self.stops.get(at).map_or(line.width, |&(_, x)| x)
    }

    fn slice(&self, line: &LineLayout, clip: Range<Pixels>) -> Option<Arc<LineLayout>> {
        if let Some(old) = &*self.last.borrow()
            && old.clip == clip
        {
            return old.line.clone();
        }
        let x = |&(r, g): &(usize, usize)| {
            #[cfg(test)]
            self.visits.set(self.visits.get() + 1);
            line.runs[r].glyphs[g].position.x
        };
        let lo = self.positions.partition_point(|p| x(p) < clip.start);
        let hi = self.positions.partition_point(|p| x(p) <= clip.end);
        // Coincident marks can defeat a spatial bound. Leave those to the
        // native line, without retaining a second unbounded glyph buffer.
        if hi.saturating_sub(lo) > MAX_SLICE || lo > hi {
            *self.last.borrow_mut() = Some(Slice { clip, line: None });
            return None;
        }
        let mut visible = self.positions[lo..hi].to_vec();
        visible.sort_unstable();
        let mut runs = Vec::new();
        let mut previous = None;
        for (r, g) in visible {
            let run = &line.runs[r];
            if previous != Some(r) {
                runs.push(gpui::ShapedRun {
                    font_id: run.font_id,
                    glyphs: Default::default(),
                });
                previous = Some(r);
            }
            runs.last_mut()
                .expect("visible run")
                .glyphs
                .push(run.glyphs[g].clone());
        }
        let part = Arc::new(LineLayout {
            font_size: line.font_size,
            width: line.width,
            ascent: line.ascent,
            descent: line.descent,
            len: line.len,
            runs,
        });
        *self.last.borrow_mut() = Some(Slice {
            clip,
            line: Some(part.clone()),
        });
        Some(part)
    }
}

impl Visual {
    #[cfg(test)]
    pub(crate) fn take_visits(&self) -> usize {
        self.paint
            .as_ref()
            .expect("visit counters require an indexed row")
            .visits
            .take()
    }

    pub(crate) fn indexed_input(&self, line: &LineLayout, column: usize) -> Option<Pixels> {
        Some(self.paint.as_ref()?.input(line, column))
    }

    /// Prime exactly the slice that paint consumes. A miss means the
    /// original line must paint in full, never that glyphs may be dropped.
    pub(crate) fn over_slice_budget(
        &self,
        line: &LineLayout,
        origin: Pixels,
        clip: gpui::Bounds<Pixels>,
        window: &Window,
    ) -> bool {
        self.paint.is_some() && self.paint_slice(line, origin, clip, window).is_none()
    }

    pub(crate) fn paint_slice(
        &self,
        line: &LineLayout,
        origin: Pixels,
        clip: gpui::Bounds<Pixels>,
        window: &Window,
    ) -> Option<Arc<LineLayout>> {
        let index = self.paint.as_ref()?;
        let margin = index.margin(line.font_size, window.scale_factor(), |font| {
            window.text_system().bounding_box(font, line.font_size)
        });
        index.slice(
            line,
            clip.left() - origin - margin..clip.right() - origin + margin,
        )
    }

    fn with_text(mut self, text: &str) -> Self {
        if !text.is_ascii() {
            self.characters = Some(graphemes(text).map(|(byte, _)| byte).collect());
            // A single RTL letter may have no descending pair in the layout.
            self.safe &= !text.chars().any(|c| {
                matches!(c as u32,
                0x590..=0x8ff | 0x200f | 0x202a..=0x202e | 0x2066..=0x2069 |
                0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff | 0x1e800..=0x1efff)
            });
        }
        self
    }

    /// An index for a line that is long or does not simply run left to right.
    pub(crate) fn measured(line: &LineLayout, text: &str) -> Option<Self> {
        let letters = Letters::new(line, text);
        (letters.is_some() || needs_paint_index(line) || (!text.is_ascii() && ordered(line)))
            .then(|| Self::new(line, letters).with_text(text))
    }

    /// An index for any line. Only for a surface that bounds its lines.
    pub(crate) fn of(line: &LineLayout, text: &str) -> Self {
        Self::new(line, Letters::new(line, text)).with_text(text)
    }

    fn new(line: &LineLayout, letters: Option<Letters>) -> Self {
        let mut visual = Self {
            paint: needs_paint_index(line).then(|| Box::new(PaintIndex::new(line))),
            safe: ordered(line) && line.runs.iter().all(|run| !run.glyphs.is_empty()),
            ..Self::default()
        };
        let mut starts = Starts::new(line.len);
        if let Some(letters) = letters {
            visual.count = letters.places.len();
            for (byte, _) in &letters.places {
                starts.insert(*byte);
            }
            visual.reversed = falling(letters.places.iter().map(|(byte, _)| *byte));
            visual.read(letters.places.iter().copied(), &starts);
            visual.letters = Some(letters);
        } else {
            for run in &line.runs {
                visual.runs.push(visual.count);
                visual.count += run.glyphs.len();
            }
            for (byte, _) in glyphs(line) {
                starts.insert(byte);
            }
            visual.reversed = falling(glyphs(line).map(|(byte, _)| byte));
            visual.read(glyphs(line), &starts);
        }
        #[cfg(test)]
        visual.probes.set(
            starts.reads.get()
                + visual
                    .letters
                    .as_ref()
                    .map_or(0, |letters| letters.arranged),
        );

        let count = visual.stretches.len();
        visual.logical = (0..count).collect();
        visual
            .logical
            .sort_by_key(|&stretch| visual.stretches[stretch].bytes.start);
        visual.tree = vec![[usize::MAX, 0]; count];
        visual.tree.extend(
            visual
                .stretches
                .iter()
                .map(|stretch| [stretch.bytes.start, stretch.bytes.end]),
        );
        for node in (1..count).rev() {
            visual.tree[node] = outer(visual.tree[2 * node], visual.tree[2 * node + 1]);
        }
        visual
    }

    fn read(&mut self, glyphs: impl Iterator<Item = (usize, f64)>, starts: &Starts) {
        let mut previous: Option<Range<usize>> = None;
        for (place, (byte, x)) in glyphs.enumerate() {
            if previous.as_ref().is_some_and(|last| last.start == byte) {
                continue;
            }
            let cluster = byte..starts.after(byte);
            let step = previous.as_ref().and_then(|previous| {
                if previous.end == cluster.start {
                    Some(Direction::Ltr)
                } else {
                    (cluster.end == previous.start).then_some(Direction::Rtl)
                }
            });
            match (self.stretches.last_mut(), step) {
                (Some(stretch), Some(step))
                    if stretch.direction == step || previous.as_ref() == Some(&stretch.bytes) =>
                {
                    stretch.direction = step;
                    stretch.bytes =
                        stretch.bytes.start.min(cluster.start)..stretch.bytes.end.max(cluster.end);
                }
                _ => self.stretches.push(Stretch {
                    first: place,
                    x,
                    bytes: cluster.clone(),
                    direction: Direction::Ltr,
                }),
            }
            previous = Some(cluster);
        }
    }

    /// The byte and left edge of a place. Edges never step back.
    fn glyph(&self, line: &LineLayout, place: usize) -> (usize, f64) {
        #[cfg(test)]
        self.probes.set(self.probes.get() + 1);
        if let Some(letters) = &self.letters {
            return letters.places[place];
        }
        let run = self.runs.partition_point(|first| *first <= place) - 1;
        let glyph = &line.runs[run].glyphs[place - self.runs[run]];
        (glyph.index, wide(glyph.position.x))
    }

    /// The left edge of a place, or the end of the line.
    fn edge(&self, line: &LineLayout, place: usize) -> f64 {
        if place < self.count {
            self.glyph(line, place).1
        } else {
            wide(line.width)
        }
    }

    fn end(&self, stretch: usize) -> usize {
        self.stretches
            .get(stretch + 1)
            .map_or(self.count, |next| next.first)
    }

    fn left(&self, line: &LineLayout, stretch: usize) -> f64 {
        self.stretches
            .get(stretch)
            .map_or_else(|| wide(line.width), |stretch| stretch.x)
    }

    fn search(&self, line: &LineLayout, stretch: usize, test: impl Fn(usize) -> bool) -> usize {
        partition(self.stretches[stretch].first..self.end(stretch), |place| {
            test(self.glyph(line, place).0)
        })
    }

    fn bounds(&self, stretches: Range<usize>) -> [usize; 2] {
        let count = self.stretches.len();
        let (mut start, mut end) = (stretches.start + count, stretches.end + count);
        let mut bounds = [usize::MAX, 0];
        while start < end {
            if start % 2 == 1 {
                bounds = outer(bounds, self.tree[start]);
                start += 1;
            }
            if end % 2 == 1 {
                end -= 1;
                bounds = outer(bounds, self.tree[end]);
            }
            start /= 2;
            end /= 2;
        }
        bounds
    }

    /// The cluster that holds a byte, as places, bytes and its stretch.
    fn cluster(
        &self,
        line: &LineLayout,
        byte: usize,
    ) -> Option<(Range<usize>, Range<usize>, Direction)> {
        let at = self
            .logical
            .partition_point(|&stretch| self.stretches[stretch].bytes.start <= byte);
        let at = self.logical[at.checked_sub(1)?];
        let stretch = &self.stretches[at];
        if byte >= stretch.bytes.end {
            return None;
        }
        let index = |place| self.glyph(line, place).0;
        let (places, bytes) = match stretch.direction {
            Direction::Ltr => {
                let end = self.search(line, at, |start| start <= byte);
                let start = index(end - 1);
                let next = if end < self.end(at) {
                    index(end)
                } else {
                    stretch.bytes.end
                };
                let first = self.search(line, at, |other| other < start);
                (first..end, start..next)
            }
            Direction::Rtl => {
                let first = self.search(line, at, |start| start > byte);
                let start = index(first);
                let next = if first > stretch.first {
                    index(first - 1)
                } else {
                    stretch.bytes.end
                };
                let end = self.search(line, at, |other| other >= start);
                (first..end, start..next)
            }
        };
        Some((places, bytes, stretch.direction))
    }

    /// Measured line-local byte ranges and horizontal extents. Seek in
    /// arranged places, never raw paint order. Include the cluster crossing
    /// the left edge and every cluster tied at that edge, even when the
    /// glyph slice is too dense to materialize.
    pub(crate) fn visible_clusters<'a>(
        &'a self,
        line: &'a LineLayout,
        clip: Range<f64>,
    ) -> impl Iterator<Item = (Range<usize>, Range<f64>)> + 'a {
        let first = partition(0..self.count, |i| self.edge(line, i) < clip.start);
        let mut place = first.saturating_sub(1);
        std::iter::from_fn(move || {
            while place < self.count {
                let (byte, x) = self.glyph(line, place);
                if x >= clip.end {
                    return None;
                }
                let (places, bytes, _) = self.cluster(line, byte)?;
                // A discontiguous repeat must never seek backwards or skip
                // intervening clusters to reach the canonical occurrence.
                if !places.contains(&place) {
                    place += 1;
                    continue;
                }
                place = places.end;
                let left = self.edge(line, places.start);
                let right = self.edge(line, place).max(left);
                if right > clip.start || left >= clip.start {
                    return Some((bytes, left..right));
                }
            }
            None
        })
    }

    /// A partly selected cluster is covered whole.
    fn whole_clusters(&self, line: &LineLayout, bytes: Range<usize>) -> Range<usize> {
        let holding = |byte| self.cluster(line, byte).map(|(_, bytes, _)| bytes);
        let start = holding(bytes.start).map_or(bytes.start, |cluster| cluster.start);
        let end = holding(bytes.end)
            .filter(|cluster| cluster.start < bytes.end)
            .map_or(bytes.end, |cluster| cluster.end);
        start..end
    }

    fn stop(&self, line: &LineLayout, column: usize, side: Side) -> Option<(f64, Direction)> {
        let (places, bytes, direction) = match side {
            Side::Previous => self.cluster(line, column.checked_sub(1)?)?,
            Side::Next => self.cluster(line, column)?,
        };
        let boundary = match side {
            Side::Previous => bytes.end,
            Side::Next => bytes.start,
        };
        let place = if (side == Side::Next) == (direction == Direction::Ltr) {
            places.start
        } else {
            places.end
        };
        (boundary == column).then(|| (self.edge(line, place), direction))
    }

    fn nearest(&self, line: &LineLayout, x: f64) -> Option<(usize, Side)> {
        let at = self
            .stretches
            .partition_point(|stretch| stretch.x <= x)
            .saturating_sub(1);
        let first = self.stretches.get(at)?.first;
        let place = partition(first..self.end(at), |place| self.glyph(line, place).1 <= x);
        let byte = self.glyph(line, place.saturating_sub(1).max(first)).0;
        let (places, bytes, direction) = self.cluster(line, byte)?;
        let left = x - self.edge(line, places.start) <= self.edge(line, places.end) - x;
        Some(if left == (direction == Direction::Ltr) {
            (bytes.start, Side::Next)
        } else {
            (bytes.end, Side::Previous)
        })
    }
}

fn outer(a: [usize; 2], b: [usize; 2]) -> [usize; 2] {
    [a[0].min(b[0]), a[1].max(b[1])]
}

/// The first byte of every cluster. Each level marks the words in use of the one
/// below, so the next start takes a few reads however far away it is.
struct Starts {
    levels: Vec<Vec<u64>>,
    len: usize,
    #[cfg(test)]
    reads: std::cell::Cell<usize>,
}

impl Starts {
    fn new(len: usize) -> Self {
        let mut levels = vec![vec![0; len / 64 + 1]];
        let mut words = levels[0].len();
        while words > 1 {
            words = words.div_ceil(64);
            levels.push(vec![0; words]);
        }
        Self {
            levels,
            len,
            #[cfg(test)]
            reads: Default::default(),
        }
    }

    fn insert(&mut self, byte: usize) {
        if byte > self.len {
            return;
        }
        let mut at = byte;
        for level in &mut self.levels {
            level[at / 64] |= 1 << (at % 64);
            at /= 64;
        }
    }

    fn word(&self, level: usize, at: usize) -> u64 {
        #[cfg(test)]
        self.reads.set(self.reads.get() + 1);
        self.levels[level].get(at).copied().unwrap_or(0)
    }

    fn after(&self, byte: usize) -> usize {
        let mut at = byte + 1;
        for level in 0..self.levels.len() {
            let word = self.word(level, at / 64) & (u64::MAX << (at % 64));
            if word != 0 {
                let mut found = at / 64 * 64 + word.trailing_zeros() as usize;
                for below in (0..level).rev() {
                    found = found * 64 + self.word(below, found).trailing_zeros() as usize;
                }
                return found;
            }
            at = at / 64 + 1;
        }
        self.len.max(byte + 1)
    }
}
