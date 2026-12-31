//! Places a field's rows for the shared painter, only while it paints. Hits and
//! input queries never build an index.
use super::{Change, LINE_HEIGHT, Layout, TextField, Update, settle};
use crate::{
    Palette,
    caret::visual::{Line, Lines, Shape, Visual, wide},
};
use gpui::{Bounds, Pixels};
use pell_design::caret::RowId;
use pell_views::presentation::SourceRow;
use std::{cell::OnceCell, ops::Range, rc::Rc};

pub(super) struct Rows<'a> {
    layout: &'a Layout,
    /// The length of the text, with its breaks.
    len: usize,
    clip: Bounds<Pixels>,
    visible: Range<usize>,
    /// Indexes for the visible rows and one on either side, built on demand.
    first: usize,
    visuals: Box<[OnceCell<Rc<Visual>>]>,
}

impl<'a> Rows<'a> {
    /// The clip is the final mask of the caret and selection.
    pub fn new(layout: &'a Layout, len: usize, clip: Bounds<Pixels>) -> Self {
        let count = layout.lines.len();
        let row = |y: Pixels| ((y - layout.origin.y) / LINE_HEIGHT).max(0.);
        let end = (row(clip.bottom()).ceil() as usize).min(count);
        let visible = (row(clip.top()).floor() as usize).min(end)..end;
        let first = visible.start.saturating_sub(1);
        let known = first..(end + 1).min(count);
        Self {
            layout,
            len,
            clip,
            visible,
            first,
            visuals: known.map(|_| OnceCell::new()).collect(),
        }
    }

    pub fn change(&self, field: &TextField, palette: Palette) -> Change {
        let Some(old) = &field.previous else {
            return Change::Snap;
        };
        match &field.update {
            Update::Snap | Update::Placement => Change::Snap,
            Update::Same => Change::Same,
            Update::Navigate => Change::Navigate,
            Update::Pointer => Change::Pointer,
            Update::Compose if old.lines.len() != self.layout.lines.len() => Change::Snap,
            Update::Compose => Change::Compose,
            Update::Edit {
                removed,
                inserted,
                len,
            } => {
                let prior = Rows::new(old, *len, self.clip);
                let first = prior.owner(removed.start);
                let old_tail = prior.owner(removed.end);
                let new_tail = self.owner(inserted.end);
                if first != self.owner(inserted.start)
                    || prior.count() - old_tail != self.count() - new_tail
                {
                    return Change::Snap;
                }
                settle::edit(
                    &prior.shape(palette),
                    &self.shape(palette),
                    removed.clone(),
                    inserted.clone(),
                )
            }
        }
    }

    pub fn shape(&self, palette: Palette) -> Shape<'_, Self> {
        Shape {
            lines: self,
            origin: self.clip.origin,
            palette,
        }
    }
}

impl Lines for Rows<'_> {
    fn count(&self) -> usize {
        self.layout.lines.len()
    }

    fn visible(&self) -> Range<usize> {
        self.visible.clone()
    }

    fn owner(&self, byte: usize) -> usize {
        self.layout.owner(byte)
    }

    fn line(&self, index: usize) -> Option<Line<'_>> {
        let (start, line) = self.layout.lines.get(index)?;
        let visual = index
            .checked_sub(self.first)
            .and_then(|at| self.visuals.get(at))
            .map(|visual| visual.get_or_init(|| Rc::new(Visual::of(line, &line.text))));
        Some(Line {
            layout: line,
            source: SourceRow {
                start: *start,
                end: start + line.len(),
                next: self.layout.next(index, self.len),
            },
            // A new cell has its own mount. Within it, use the surviving row.
            id: RowId {
                block: 0,
                row: self.layout.identities[index],
            },
            visual,
        })
    }

    fn left(&self) -> f64 {
        wide(self.layout.origin.x)
    }

    fn top(&self, index: usize) -> f64 {
        wide(self.layout.origin.y) + wide(LINE_HEIGHT) * index as f64
    }

    fn input(&self, index: usize, column: usize) -> Pixels {
        self.layout.lines[index].1.x_for_index(column)
    }
}

#[cfg(test)]
mod tests {
    use super::super::segments;
    use super::*;
    use crate::caret::visual::tests::shape;
    use gpui::{LineLayout, ShapedLine, point, px, size};
    use pell_design::caret::{LINE_START, Shaped, selection};
    use pell_views::presentation::source_rows;
    use std::sync::Arc;

    /// Characters of half the font size, revealed at the head.
    fn layout(text: &str, inline: bool, font: f32, head: usize, bounds: Bounds<Pixels>) -> Layout {
        let lines = segments(text, inline)
            .into_iter()
            .map(|(start, segment)| {
                let glyphs: Vec<_> = segment
                    .char_indices()
                    .enumerate()
                    .map(|(place, (byte, _))| (byte, font * 0.5 * place as f32))
                    .collect();
                let width = font * 0.5 * glyphs.len() as f32;
                let mut line = ShapedLine::default();
                *line = Arc::new(LineLayout {
                    font_size: px(font),
                    ..shape(segment.len(), width, &[&glyphs])
                });
                line.text = segment.replace('\t', " ").into();
                (start, line)
            })
            .collect();
        Layout::place(lines, head, bounds, px(0.))
    }

    fn area(width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(13.25), px(10.)), size(px(width), px(height)))
    }

    fn shaped<'a>(rows: &'a Rows<'_>) -> Shape<'a, Rows<'a>> {
        rows.shape(Palette::for_scheme(crate::ColorScheme::Light))
    }

    fn built(rows: &Rows<'_>) -> usize {
        rows.visuals
            .iter()
            .filter(|visual| visual.get().is_some())
            .count()
    }

    #[test]
    fn composed_newline_then_split_keeps_select_all_and_shift_left_distinct() {
        use pell_design::caret::motion::{Cause, Motion, Selected, Target};
        use pell_views::presentation::{
            Direction,
            field::{Command, Field},
        };
        use std::time::Duration;
        let bounds = area(120., 80.);
        let mut field = Field::cell("abcd").expect("valid cell text");
        field.select(&field.target(), 1, 1).expect("place before b");
        let mut previous = layout("abcd", true, 14., 1, bounds);
        for cancel in [true, false] {
            field
                .mark(&field.target(), None, "\n", None)
                .expect("mark newline");
            let mut marked = layout(&field.projection().text, true, 14., 2, bounds);
            marked.map_rows(&previous, &Update::Compose);
            if cancel {
                field.cancel();
            } else {
                field
                    .unmark(&field.target())
                    .expect("commit marked newline");
            }
            let input = field.projection();
            previous = layout(&input.text, true, 14., input.selection.head.byte, bounds);
            previous.map_rows(&marked, &Update::Compose);
        }
        field.select(&field.target(), 3, 3).expect("place after b");
        let before = field.projection();
        field
            .replace(&field.target(), None, "\n")
            .expect("split cell after b");
        let after = field.projection();
        assert_eq!(after.text, "a\nb\ncd");
        let mut update = Update::Same;
        update.observe(&before, &after, false);
        let mut split = layout(&after.text, true, 14., 4, bounds);
        split.map_rows(&previous, &update);
        let mut ids = split.identities.clone();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3);
        assert!(ids.iter().all(|id| *id < split.next_id));
        let rows = Rows::new(&split, after.text.len(), split.room());
        let mut motion = Motion::default();
        for (command, ms) in [
            (Command::SelectAll, 0),
            (Command::Move(Direction::Previous, true), 40),
        ] {
            field
                .command(&field.target(), command)
                .expect("select or shorten cell range");
            let range = field.projection().selected();
            let selection = Selected::collect(&shaped(&rows), 3, rows.visible(), 0. ..120., range);
            let now = Duration::from_millis(ms);
            motion.update(
                Target {
                    selection,
                    active: true,
                    head: None,
                },
                Cause::Navigate,
                now,
            );
            assert!(!motion.sample(now).selection.is_empty());
        }
    }

    #[test]
    fn inserted_cell_rows_preserve_the_tail_and_compact_fit_is_single_row_only() {
        let bounds = area(100., 15.5);
        let before = layout("a\nb", true, 13., 0, bounds);
        let mut after = layout("x\na\nb", true, 13., 2, bounds);
        after.map_rows(
            &before,
            &Update::Edit {
                removed: 0..0,
                inserted: 0..2,
                len: 3,
            },
        );
        assert_eq!(after.identities, [2, 0, 1]);
        assert_eq!(after.fit(bounds), None);
        let one = layout("a", true, 13., 1, bounds);
        assert_eq!(one.fit(bounds), Some(0.5..15.));
        assert_eq!(one.rect(1..1).size.height, LINE_HEIGHT);
    }

    #[test]
    fn inline_rows_hold_the_same_bytes_as_a_note() {
        for text in ["", "ab", "\r\n", "a\tb\r\n\ncd\r", "\r\r\n\n", "\u{5b57}\n"] {
            let layout = layout(text, true, 14., 0, area(200., 200.));
            let rows = Rows::new(&layout, text.len(), layout.room());
            let found: Vec<_> = (0..rows.count())
                .map(|i| rows.line(i).expect("row").source)
                .collect();
            let expected: Vec<_> = source_rows(text).collect();
            assert_eq!(found.len(), expected.len(), "{text:?}");
            for (found, expected) in found.iter().zip(&expected) {
                assert_eq!(
                    (found.start, found.end, found.next),
                    (expected.start, expected.end, expected.next),
                    "{text:?}"
                );
            }
        }
        // Without inline editing, everything is a single row.
        assert_eq!(segments("a\r\nb", false), [(0, "a\r\nb")]);
    }

    #[test]
    fn selected_breaks_empty_and_terminal_rows_keep_twenty_pixel_rows() {
        type Spans = (Option<f32>, Vec<Range<f32>>, Option<f32>);
        let text = "a\tb\r\n\ncd\r";
        let layout = layout(text, true, 14., 0, area(200., 80.));
        let rows = Rows::new(&layout, text.len(), layout.bounds);
        let shape = shaped(&rows);
        let read = |bytes: Range<usize>| {
            [0, 1, 2, 3].map(|i| {
                let spans = shape.spans(i, bytes.clone(), 0. ..200.);
                (spans.line_start, spans.intervals, spans.line_break)
            })
        };
        let none = || -> Spans { (None, Vec::new(), None) };
        let full = |width: f32| -> Spans {
            let text = std::iter::once(0. ..width).collect();
            (Some(0.), text, Some(width))
        };
        let empty = || -> Spans { (Some(0.), Vec::new(), Some(0.)) };
        assert_eq!(read(0..9), [full(21.), empty(), full(14.), none()]);
        // The tab is one character wide, and either half of CRLF is the break.
        let tab: Vec<_> = std::iter::once(7. ..14.).collect();
        assert_eq!(read(1..2), [(None, tab, None), none(), none(), none()]);
        assert_eq!(read(3..4), read(3..5));
        assert_eq!(read(5..6), [none(), empty(), none(), none()]);
        for i in 0..4 {
            let row = shape.row(i);
            assert_eq!(
                (row.top, row.bottom),
                (20. * i as f32, 20. * (i + 1) as f32)
            );
        }
        // One outline joins the three selected rows.
        assert_eq!(selection(&shape, 4, 0..4, 0. ..200., 0..9).len(), 1);
    }

    #[test]
    fn caret_uses_the_input_stop_at_every_scale() {
        for (text, inline, height) in [
            ("a\tb\r\n\nsome longer row\r", true, 40.),
            ("one row that is much wider than its field", false, 24.),
        ] {
            for font in [13., 19.5, 26.] {
                for head in 0..=text.len() {
                    let layout = layout(text, inline, font, head, area(60., height));
                    let rows = Rows::new(&layout, text.len(), layout.room());
                    let shape = shaped(&rows);
                    let index = rows.owner(head);
                    assert!(rows.visible().contains(&index));
                    let caret = shape.row(index).caret(shape.input(index, head));
                    assert_eq!((caret.width, caret.height), (2., 1.25 * font));

                    let near = |a: Pixels, b: Pixels| f32::from(a - b).abs() < 0.001;
                    let input = layout.rect(head..head);
                    let x = shape.origin.x + px(caret.left + 1.);
                    let y = shape.origin.y + px(caret.top + caret.height / 2.);
                    assert!(near(x, input.left()) && near(y, input.center().y));
                    // Only a stop at the scrolled edge needs to move inside.
                    let room = layout.room();
                    assert!(x + px(1.) <= room.right());
                    if layout.offset == px(0.) {
                        assert!(x - px(1.) >= room.left());
                    } else {
                        assert!(x >= room.left() - px(0.001));
                    }
                }
            }
        }
    }

    #[test]
    fn selection_work_follows_the_clip_and_rows_keep_their_identity() {
        let text = [&*"x".repeat(100); 20].join("\n");
        let head = 10 * 101 + 50;
        let layout = layout(&text, true, 14., head, area(60., 60.));
        let rows = Rows::new(&layout, text.len(), layout.room());
        assert_eq!((rows.visible(), rows.visuals.len()), (8..11, 5));
        // Neither hits nor input rectangles need an index.
        layout.hit(layout.bounds.center());
        layout.rect(head..head);
        assert_eq!(built(&rows), 0);

        let shape = shaped(&rows);
        let paths = selection(
            &shape,
            rows.count(),
            rows.visible(),
            0. ..60.,
            0..text.len(),
        );
        assert_eq!((paths.len(), built(&rows)), (1, 5));
        for arc in &paths[0] {
            for [x, y] in [arc.start, arc.end] {
                assert!((-8.001..=68.001).contains(&x));
                assert!((-20.001..=80.001).contains(&y));
            }
        }

        let top = self::layout(&text, true, 14., 0, area(60., 60.));
        let above = Rows::new(&top, text.len(), top.room());
        assert_eq!(above.visible(), 0..3);
        assert_eq!(shaped(&above).row(8).id, shape.row(8).id);
        assert_ne!(shape.row(8).id, shape.row(9).id);

        // A host can hide the whole field.
        let nothing = Rows::new(&layout, text.len(), area(60., 0.));
        assert!(nothing.visible().len() <= 1);
        let hidden = Bounds::new(point(px(0.), px(-500.)), size(px(60.), px(60.)));
        assert!(Rows::new(&top, text.len(), hidden).visible().is_empty());
    }

    #[test]
    fn a_field_leaves_room_before_its_first_stop_until_it_scrolls() {
        let text = "x".repeat(100);
        let start = layout(&text, false, 14., 0, area(60., 24.));
        assert_eq!(start.offset, px(0.));
        assert_eq!(start.room().left(), start.bounds.left() - px(LINE_START));
        assert_eq!(start.room().right(), start.bounds.right());
        let end = layout(&text, false, 14., 100, area(60., 24.));
        assert!(end.offset > px(0.));
        assert_eq!(end.room(), end.bounds);

        // The single selected row is cut near the clip on both sides.
        let rows = Rows::new(&end, text.len(), end.room());
        let shape = shaped(&rows);
        assert_eq!((rows.count(), rows.visible()), (1, 0..1));
        let paths = selection(&shape, 1, 0..1, 0. ..60., 10..90);
        assert!(paths.is_empty());
        let paths = selection(&shape, 1, 0..1, 0. ..60., 10..99);
        assert_eq!(paths.len(), 1);
        let xs = || paths[0].iter().flat_map(|arc| [arc.start[0], arc.end[0]]);
        assert!(xs().all(|x| (-8.001..=51.001).contains(&x)));
    }
}
