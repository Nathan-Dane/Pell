use super::TextField;
use crate::{
    Palette,
    caret::{
        animation::{Frame, View},
        settle::{self, Change},
        visual::Lines,
    },
    content::line::MovingLine,
};
use gpui::{
    App, Bounds, ContentMask, Pixels, Point, ShapedLine, TextAlign, TextStyle, Window, fill, point,
    px, rgb, size,
};
use pell_design::caret::LINE_START;
use pell_views::presentation::field::Projection;
use std::ops::Range;

mod caret;

const LINE_HEIGHT: Pixels = px(20.);

pub(super) struct Layout {
    lines: Vec<(usize, ShapedLine)>,
    identities: Vec<usize>,
    next_id: usize,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    pub offset: Pixels,
}

impl Layout {
    pub fn new(
        input: &Projection,
        bounds: Bounds<Pixels>,
        offset: Pixels,
        inline: bool,
        style: &TextStyle,
        window: &Window,
    ) -> Self {
        let size = style.font_size.to_pixels(window.rem_size());
        let lines = segments(&input.text, inline)
            .into_iter()
            .map(|(start, segment)| {
                let run = style.to_run(segment.len());
                let line = window.text_system().shape_line(
                    segment.replace('\t', " ").into(),
                    size,
                    &[run],
                    None,
                );
                (start, line)
            })
            .collect();
        Self::place(lines, input.selection.head.byte, bounds, offset)
    }

    /// Reveal the head on both axes and center the visible rows.
    fn place(
        lines: Vec<(usize, ShapedLine)>,
        head: usize,
        bounds: Bounds<Pixels>,
        offset: Pixels,
    ) -> Self {
        let row = lines
            .partition_point(|(start, _)| *start <= head)
            .saturating_sub(1);
        let (start, line) = &lines[row];
        let head = line.x_for_index(head - *start);
        let height = LINE_HEIGHT;
        let visible = (bounds.size.height / height).floor().max(1.) as usize;
        let skip = (row + 1).saturating_sub(visible);
        let offset = caret_offset(offset, head, line.width, bounds.size.width);
        let origin = point(
            bounds.left() - offset,
            bounds.top() + (bounds.size.height - height * (lines.len().min(visible) as f32)) / 2.
                - height * skip as f32,
        );
        Self {
            identities: (0..lines.len()).collect(),
            next_id: lines.len(),
            lines,
            bounds,
            origin,
            offset,
        }
    }

    pub fn hit(&self, point: Point<Pixels>) -> usize {
        let row = (((point.y - self.origin.y) / LINE_HEIGHT) as usize).min(self.lines.len() - 1);
        let (start, line) = &self.lines[row];
        start + line.closest_index_for_x(point.x - self.origin.x)
    }

    pub fn rect(&self, range: Range<usize>) -> Bounds<Pixels> {
        let row = self.owner(range.start);
        let at = self.lines[row].0;
        self.line_rect(row, range.start - at..range.end - at)
    }

    fn owner(&self, byte: usize) -> usize {
        self.lines
            .partition_point(|(start, _)| *start <= byte)
            .saturating_sub(1)
    }

    fn line_rect(&self, row: usize, range: Range<usize>) -> Bounds<Pixels> {
        let line = &self.lines[row].1;
        let start = line.x_for_index(range.start.min(line.len()));
        let end = line.x_for_index(range.end.min(line.len()));
        Bounds::new(
            self.origin + point(start.min(end), LINE_HEIGHT * row as f32),
            size((end - start).abs().max(px(2.)), LINE_HEIGHT),
        )
    }

    pub fn paint(
        &mut self,
        input: &Projection,
        active: Option<&TextField>,
        p: Palette,
        window: &mut Window,
        cx: &mut App,
    ) {
        let masked = |bounds| Some(ContentMask { bounds });
        let room = self.room();
        let clip = room.intersect(&window.content_mask().bounds);
        let visible = !self
            .bounds
            .intersect(&window.content_mask().bounds)
            .is_empty();
        if let Some(field) = active {
            if !visible {
                field.animation.cancel();
                return;
            }
            if let Some(old) = &field.previous {
                self.map_rows(old, &field.update);
            }
        }
        let rows = caret::Rows::new(self, input.text.len(), clip);
        let shape = rows.shape(p);
        let motion = active.and_then(|field| {
            let view = View {
                viewport: window.viewport_size(),
                bounds: self.bounds,
                clip: self.bounds.intersect(&window.content_mask().bounds),
                scroll: self.bounds.origin - self.origin,
                height: LINE_HEIGHT,
                font: self.lines[0].1.font_size,
                scale: window.scale_factor(),
            };
            let change = rows.change(field, p);
            field
                .animation
                .sample(&shape, view, input.selection, change, window, cx)
        });
        let fit = self.fit(clip);
        let cue = Cue::new(input, active.is_some());
        if let Some(frame) = &motion
            && (matches!(cue, Some(Cue::Selection(_)))
                || frame.drawn.ghost.is_some()
                || !frame.drawn.selection.is_empty())
        {
            window.with_content_mask(masked(room), |window| {
                shape.painter(&mut None, window).highlights(
                    frame,
                    &shape,
                    rows.visible(),
                    fit.clone(),
                );
            });
        }
        let shifts = motion.as_ref().and_then(Frame::shifts);
        window.with_content_mask(masked(self.bounds), |window| {
            for i in rows.visible() {
                let (at, line) = &self.lines[i];
                let origin = self.origin + point(px(0.), LINE_HEIGHT * i as f32);
                if let Some(shifts) = shifts
                    .as_ref()
                    .filter(|s| s.affects(i) && shape.at(i).safe())
                {
                    MovingLine {
                        line,
                        row: i,
                        start: *at,
                        origin,
                        height: LINE_HEIGHT,
                        palette: p,
                        fade: Default::default(),
                    }
                    .paint(shifts, None, window)
                    .expect("paint shifted field");
                } else {
                    line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
                        .expect("paint shaped field");
                }
            }
            if let Some(marked) = &input.marked {
                for i in rows.visible() {
                    let row = self.lines[i].0..self.next(i, input.text.len());
                    if let Some(local) = line_range(marked, row) {
                        let mark = underline(self.line_rect(i, local), self.bounds);
                        window.paint_quad(fill(mark, rgb(p.accent)));
                    }
                }
            }
        });
        if let (Some(frame), Some(Cue::Caret(_))) = (&motion, cue) {
            window.with_content_mask(masked(room), |window| {
                shape.painter(&mut None, window).pose(frame, true, fit);
            });
        }
    }

    fn fit(&self, clip: Bounds<Pixels>) -> Option<Range<f32>> {
        (self.lines.len() == 1 && self.bounds.size.height < LINE_HEIGHT).then(|| {
            f32::from(self.bounds.top() - clip.top()) + 0.5
                ..f32::from(self.bounds.bottom() - clip.top()) - 0.5
        })
    }

    fn map_rows(&mut self, old: &Self, update: &Update) {
        self.next_id = old.next_id;
        if let Update::Edit {
            removed, inserted, ..
        } = update
        {
            let first = old.owner(removed.start);
            let last = old.owner(removed.end);
            let tail = self.owner(inserted.end);
            let keep_first = removed.start > old.lines[first].0;
            for (i, id) in self.identities.iter_mut().enumerate() {
                let prior = if i < first || (i == first && keep_first) {
                    Some(i)
                } else if i > tail || (i == tail && (!keep_first || first != last)) {
                    Some(last + i - tail)
                } else {
                    None
                };
                *id = prior
                    .and_then(|index| old.identities.get(index).copied())
                    .unwrap_or_else(|| {
                        self.next_id += 1;
                        self.next_id - 1
                    });
            }
        } else if self.lines.len() == old.lines.len() {
            self.identities.clone_from(&old.identities);
        } else {
            // A reset has no splice to map. Never overlap this generation
            // with either the previous rows or the next split.
            for id in &mut self.identities {
                *id = self.next_id;
                self.next_id += 1;
            }
        }
    }

    /// The first byte after a row and its break.
    fn next(&self, row: usize, len: usize) -> usize {
        self.lines.get(row + 1).map_or(len, |(start, _)| *start)
    }

    /// Text starts at the very edge of its box. Until it scrolls, leave room for
    /// the highlight and the half caret before it. The host can still clip them.
    fn room(&self) -> Bounds<Pixels> {
        let start = if self.offset > px(0.) {
            px(0.)
        } else {
            px(LINE_START)
        };
        Bounds::new(
            self.bounds.origin - point(start, px(0.)),
            self.bounds.size + size(start, px(0.)),
        )
    }
}

/// What shows the selection. An inactive field shows nothing.
#[derive(Debug, PartialEq)]
enum Cue {
    Caret(usize),
    Selection(Range<usize>),
}

impl Cue {
    fn new(input: &Projection, active: bool) -> Option<Self> {
        let selected = input.selected();
        active.then_some({
            if selected.is_empty() {
                Self::Caret(selected.start)
            } else {
                Self::Selection(selected)
            }
        })
    }
}

/// One accepted event between paints. A second edit has no measured
/// intermediate layout. Snap instead of applying it to an older projection.
#[derive(Default)]
pub(super) enum Update {
    #[default]
    Same,
    Snap,
    Pointer,
    Placement,
    Navigate,
    Compose,
    Edit {
        removed: Range<usize>,
        inserted: Range<usize>,
        len: usize,
    },
}

impl Update {
    pub fn observe(&mut self, before: &Projection, after: &Projection, composing: bool) {
        if composing {
            // The input service can own a rejected mark with no projection.
            *self = Self::Compose;
            return;
        }
        if before.text == after.text
            && before.marked == after.marked
            && before.selection == after.selection
        {
            return;
        }
        *self = if before.marked.is_some() || after.marked.is_some() {
            Self::Compose
        } else if matches!(
            self,
            Self::Snap | Self::Edit { .. } | Self::Compose | Self::Placement
        ) {
            Self::Snap
        } else if before.text == after.text {
            Self::Placement
        } else {
            Self::replacement(before, after).unwrap_or(Self::Snap)
        };
    }

    fn replacement(before: &Projection, after: &Projection) -> Option<Self> {
        // Anchor at the final caret, even for repeated characters where a
        // longest common prefix would identify the wrong occurrence.
        let end = after.selection.head.byte;
        let old_end = before
            .text
            .len()
            .checked_sub(after.text.len().checked_sub(end)?)?;
        let selection = before.selected();
        let start = selection.start.min(end);
        if old_end < selection.end
            || before.text.get(..start)? != after.text.get(..start)?
            || before.text.get(old_end..)? != after.text.get(end..)?
        {
            return None;
        }
        Some(Self::Edit {
            removed: start..old_end,
            inserted: start..end,
            len: before.text.len(),
        })
    }

    pub fn navigate(&mut self) {
        if matches!(self, Self::Placement) {
            *self = Self::Navigate;
        }
    }

    pub fn pointer(&mut self) {
        if matches!(
            self,
            Self::Placement | Self::Navigate | Self::Same | Self::Pointer
        ) {
            *self = Self::Pointer;
        }
    }
}

/// The rows of an inline field, each with its first byte. A pair of CR and LF is
/// one break. Any other field is a single row.
fn segments(text: &str, inline: bool) -> Vec<(usize, &str)> {
    let mut rows = Vec::new();
    let mut start = 0;
    for segment in text.split(|ch| inline && matches!(ch, '\r' | '\n')) {
        if start >= 2 && text.as_bytes().get(start - 2..start) == Some(b"\r\n") {
            rows.pop();
        }
        rows.push((start, segment));
        start += segment.len() + 1;
    }
    rows
}

/// Two pixels at the bottom of a composed range, as in notes. A field shorter
/// than its row shows only the middle of that row, so the line moves up to the
/// field's edge. A row that is cut on one side keeps its line where it was.
fn underline(rect: Bounds<Pixels>, field: Bounds<Pixels>) -> Bounds<Pixels> {
    let fills = rect.top() <= field.top() && rect.bottom() >= field.bottom();
    let bottom = if fills { field.bottom() } else { rect.bottom() };
    Bounds::new(
        point(rect.left(), bottom - px(2.)),
        size(rect.size.width, px(2.)),
    )
}

fn caret_offset(offset: Pixels, head: Pixels, width: Pixels, viewport: Pixels) -> Pixels {
    let usable = (viewport - px(2.)).max(px(0.));
    offset
        .clamp((head - usable).max(px(0.)), head.max(px(0.)))
        .min((width - usable).max(px(0.)))
}

// Include the separator in its preceding row. Clamping to shaped text then
// leaves two visible pixels under a composed empty line.
fn line_range(range: &Range<usize>, row: Range<usize>) -> Option<Range<usize>> {
    let start = range.start.max(row.start);
    let end = range.end.min(row.end);
    (start < end).then(|| start - row.start..end - row.start)
}

#[test]
fn selection_and_preedit_use_line_local_bytes() {
    // "a字\r\n\nbc" with the first and last characters excluded.
    let range = 1..8;
    assert_eq!(line_range(&range, 0..6), Some(1..6));
    assert_eq!(line_range(&range, 6..7), Some(0..1));
    assert_eq!(line_range(&range, 7..9), Some(0..1));
    assert_eq!(line_range(&(1..7), 7..9), None);
    assert_eq!(line_range(&(2..2), 0..6), None);
}

#[test]
fn only_an_active_field_shows_one_caret_or_selection() {
    use pell_views::presentation::field::{Command, Field};
    let mut field = Field::new("abc", 24).expect("text");
    let before = field.projection();
    assert_eq!(Cue::new(&before, false), None);
    assert_eq!(Cue::new(&before, true), Some(Cue::Caret(3)));
    field
        .command(&field.target(), Command::SelectAll)
        .expect("select");
    let after = field.projection();
    assert_eq!(Cue::new(&after, false), None);
    assert_eq!(Cue::new(&after, true), Some(Cue::Selection(0..3)));
    let mut update = Update::Same;
    update.observe(&before, &after, false);
    assert!(matches!(update, Update::Placement));
    update.navigate();
    assert!(matches!(update, Update::Navigate));
    assert_eq!(after.selected(), 0..3);
}

#[test]
fn composition_underline_fills_the_last_two_pixels_of_its_row() {
    let row = Bounds::new(point(px(5.), px(20.)), size(px(30.), LINE_HEIGHT));
    let line = underline(
        row,
        Bounds::new(point(px(0.), px(0.)), size(px(90.), px(60.))),
    );
    assert_eq!((line.left(), line.right()), (row.left(), row.right()));
    assert_eq!((line.top(), line.bottom()), (px(38.), px(40.)));
}

#[test]
fn composition_underline_stays_visible_in_a_field_shorter_than_its_row() {
    let place = |height| {
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(60.), px(height)));
        let lines = (0..3).map(|start| (start, ShapedLine::default())).collect();
        Layout::place(lines, 1, bounds, px(0.))
    };
    let mark = |layout: &Layout, row| {
        let line = underline(layout.line_rect(row, 0..1), layout.bounds);
        (f32::from(line.top()), f32::from(line.bottom()))
    };
    // A compact cell at 90% centers its row from -2.25 to 17.75.
    let compact = place(15.5);
    assert_eq!(mark(&compact, 1), (13.5, 15.5));
    // Input still gets the whole row, and hidden rows stay hidden.
    let input = compact.rect(1..1);
    assert_eq!((input.top(), input.bottom()), (px(-2.25), px(17.75)));
    assert_eq!(mark(&compact, 0), (-4.25, -2.25));
    assert_eq!(mark(&compact, 2), (35.75, 37.75));

    // Rows cut on one side of a taller field keep their own line.
    assert_eq!(mark(&place(20.), 1), (18., 20.));
    let tall = place(30.);
    assert_eq!(mark(&tall, 0), (3., 5.));
    assert_eq!(mark(&tall, 1), (23., 25.));
    assert_eq!(mark(&tall, 2), (43., 45.));
}

#[test]
fn caret_scrolls_with_the_visible_field_width() {
    let offset = caret_offset(px(0.), px(900.), px(900.), px(120.));
    assert_eq!(px(900.) - offset, px(118.));
    assert_eq!(caret_offset(offset, px(0.), px(900.), px(120.)), px(0.));
}

#[test]
fn repeated_text_uses_the_edit_caret_and_coalesced_edits_snap() {
    use pell_views::presentation::field::Field;
    let mut field = Field::cell("aaaa").expect("field");
    field.select(&field.target(), 1, 1).expect("caret");
    let before = field.projection();
    field.replace(&field.target(), None, "aa").expect("paste");
    let after = field.projection();
    let mut event = Update::Same;
    event.observe(&before, &after, false);
    assert!(matches!(&event, Update::Edit { removed, inserted, .. }
        if *removed == (1..1) && *inserted == (1..3)));
    field.replace(&field.target(), None, "b").expect("type");
    event.observe(&after, &field.projection(), false);
    assert!(matches!(event, Update::Snap));
}

#[test]
fn rejected_preedit_owns_the_commit_across_paints() {
    use pell_views::presentation::field::Field;
    for painted in [false, true] {
        let mut field = Field::new("a", 3).expect("initial value fits");
        let before = field.projection();
        assert!(field.mark(&field.target(), None, "abc", None).is_err());
        field.cancel();
        let rejected = field.projection();
        assert!(rejected.marked.is_none());
        let mut update = Update::Same;
        let mut composing = true;
        update.observe(&before, &rejected, composing);
        assert!(matches!(update, Update::Compose));
        if painted {
            update = Update::Same;
        }
        let owned = std::mem::take(&mut composing);
        field
            .replace(&field.target(), None, "bc")
            .expect("two-letter commit fits");
        update.observe(&rejected, &field.projection(), owned);
        assert!(matches!(update, Update::Compose));
        assert!(!composing);
    }
}

#[test]
fn marked_updates_and_commit_never_become_field_edits() {
    use pell_views::presentation::field::Field;
    let mut field = Field::cell("value").expect("field");
    let before = field.projection();
    field
        .mark(&field.target(), None, "候補", None)
        .expect("mark");
    let marked = field.projection();
    let mut update = Update::Same;
    update.observe(&before, &marked, true);
    assert!(matches!(update, Update::Compose));
    field.unmark(&field.target()).expect("commit");
    let mut commit = Update::Same;
    commit.observe(&marked, &field.projection(), false);
    assert!(matches!(commit, Update::Compose));
}
