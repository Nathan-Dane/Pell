use crate::Palette;
use gpui::{
    App, Bounds, ContentMask, Pixels, Point, ShapedLine, TextAlign, TextStyle, Window, fill, point,
    px, rgb, size,
};
use pell_views::presentation::field::Projection;
use std::ops::Range;

const LINE_HEIGHT: Pixels = px(20.);

pub(super) struct Layout {
    lines: Vec<(usize, ShapedLine)>,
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
        let mut lines = Vec::new();
        let mut start = 0;
        for segment in input.text.split(|ch| inline && matches!(ch, '\r' | '\n')) {
            if start >= 2 && input.text.as_bytes().get(start - 2..start) == Some(b"\r\n") {
                lines.pop();
            }
            let run = style.to_run(segment.len());
            let line = window.text_system().shape_line(
                segment.replace('\t', " ").into(),
                size,
                &[run],
                None,
            );
            lines.push((start, line));
            start += segment.len() + 1;
        }
        let row = lines
            .partition_point(|(start, _)| *start <= input.selection.head.byte)
            .saturating_sub(1);
        let (start, line) = &lines[row];
        let head = line.x_for_index(input.selection.head.byte - *start);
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
        let row = self
            .lines
            .partition_point(|(start, _)| *start <= range.start)
            .saturating_sub(1);
        let at = self.lines[row].0;
        self.line_rect(row, range.start - at..range.end - at)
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
        &self,
        input: &Projection,
        active: bool,
        p: Palette,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.bounds,
            }),
            |window| {
                let selected = input.selected();
                for (i, (at, line)) in self.lines.iter().enumerate() {
                    let origin = self.origin + point(px(0.), LINE_HEIGHT * i as f32);
                    if origin.y + LINE_HEIGHT < self.bounds.top()
                        || origin.y >= self.bounds.bottom()
                    {
                        continue;
                    }
                    let next = self
                        .lines
                        .get(i + 1)
                        .map_or(input.text.len(), |(start, _)| *start);
                    let rect = |range: &Range<usize>| {
                        line_range(range, *at..next).map(|local| self.line_rect(i, local))
                    };
                    if active && let Some(selection) = rect(&selected) {
                        window.paint_quad(fill(selection, rgb(p.selection)));
                    }
                    line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
                        .expect("paint shaped field");
                    if let Some(mark) = input.marked.as_ref().and_then(rect) {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(mark.left(), mark.bottom() - px(2.)),
                                size(mark.size.width, px(1.)),
                            ),
                            rgb(p.ink),
                        ));
                    }
                }
                if active && selected.is_empty() {
                    window.paint_quad(fill(self.rect(selected), rgb(p.ink)));
                }
            },
        );
    }
}

fn caret_offset(offset: Pixels, head: Pixels, width: Pixels, viewport: Pixels) -> Pixels {
    let usable = (viewport - px(2.)).max(px(0.));
    offset
        .clamp((head - usable).max(px(0.)), head.max(px(0.)))
        .min((width - usable).max(px(0.)))
}

// Include the separator in its preceding row. Clamping to shaped text then
// leaves a visible two-pixel highlight for a selected empty line.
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
fn caret_scrolls_with_the_visible_field_width() {
    let offset = caret_offset(px(0.), px(900.), px(900.), px(120.));
    assert_eq!(px(900.) - offset, px(118.));
    assert_eq!(caret_offset(offset, px(0.), px(900.), px(120.)), px(0.));
}
