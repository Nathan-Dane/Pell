use super::{Editor, LIGHT, SourceInput};
use gpui::{
    App, Bounds, Pixels, Point, ShapedLine, TextAlign, TextRun, Window, fill, font, point, px, rgb,
    size,
};
use std::ops::Range;

const HEIGHT: f32 = 24.;

// Include the trailing boundary in the same nearest-position comparison as
// glyph origins. A click just inside the last glyph still belongs before it.
fn nearest(x: Pixels, stops: impl Iterator<Item = (usize, Pixels)>) -> usize {
    stops
        .min_by_key(|(_, position)| (*position - x).abs())
        .map_or(0, |(byte, _)| byte)
}

struct Row {
    start: usize,
    line: ShapedLine,
}

pub(super) struct Layout {
    rows: Vec<Row>,
    bounds: Bounds<Pixels>,
    pub offset: Point<Pixels>,
}

impl Layout {
    // The sample is byte bounded. Shape the current projection even for queries
    // between paints, using the same metrics for input, hit testing and drawing.
    pub fn new(
        input: &SourceInput,
        bounds: Bounds<Pixels>,
        editor: &Editor,
        window: &Window,
    ) -> Self {
        let family = if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(windows) {
            "Consolas"
        } else {
            "monospace"
        };
        let mut start = 0;
        let rows = input
            .text
            .split('\n')
            .map(|text| {
                let run = TextRun {
                    len: text.len(),
                    font: font(family),
                    color: rgb(LIGHT.ink).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line =
                    window
                        .text_system()
                        .shape_line(text.to_owned().into(), px(15.), &[run], None);
                let row = Row { start, line };
                start += text.len() + 1;
                row
            })
            .collect();
        let mut layout = Self {
            rows,
            bounds,
            offset: editor.offset,
        };
        let caret = layout.position(input.selection.head.byte);
        let reveal = |at: Pixels, low: Pixels, high: Pixels| {
            (at - high).max(px(0.)) + (at - low).min(px(0.))
        };
        layout.offset.x += reveal(caret.x, bounds.left(), bounds.right() - px(2.));
        layout.offset.y += reveal(caret.y, bounds.top(), bounds.bottom() - px(HEIGHT));
        layout
    }

    fn row(&self, byte: usize) -> usize {
        self.rows.partition_point(|row| row.start <= byte) - 1
    }

    fn origin(&self, row: usize) -> Point<Pixels> {
        self.bounds.origin - self.offset + point(px(0.), px(row as f32 * HEIGHT))
    }

    fn position(&self, byte: usize) -> Point<Pixels> {
        let index = self.row(byte);
        let row = &self.rows[index];
        self.origin(index) + point(row.line.x_for_index(byte - row.start), px(0.))
    }

    fn closest(&self, index: usize, x: Pixels) -> usize {
        let row = &self.rows[index];
        let stops = row
            .line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter())
            .map(|glyph| (glyph.index, glyph.position.x))
            .chain([(row.line.text.len(), row.line.width)]);
        row.start + nearest(x - self.origin(index).x, stops)
    }

    pub fn caret(&self, byte: usize) -> Bounds<Pixels> {
        Bounds::new(self.position(byte), size(px(2.), px(HEIGHT)))
    }

    pub fn hit(&self, pos: Point<Pixels>) -> Option<usize> {
        let local = self.bounds.localize(&pos)?;
        let index = ((local.y + self.offset.y) / px(HEIGHT)) as usize;
        Some(self.closest(index.min(self.rows.len() - 1), pos.x))
    }

    pub fn vertical(&self, byte: usize, up: bool) -> usize {
        let i = self.row(byte);
        let next = if up {
            i.saturating_sub(1)
        } else {
            (i + 1).min(self.rows.len() - 1)
        };
        if i == next {
            byte
        } else {
            self.closest(next, self.position(byte).x)
        }
    }

    pub fn rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let first = self.row(range.start);
        let last = self.row(range.end);
        (first..=last)
            .filter_map(|i| {
                let row = &self.rows[i];
                if !range.is_empty() && range.end == row.start {
                    return None;
                }
                let start = range.start.saturating_sub(row.start);
                let x = row.line.x_for_index(start);
                let end = if i < last {
                    row.line.width + px(6.)
                } else {
                    row.line.x_for_index(range.end - row.start)
                };
                Some(Bounds::new(
                    self.origin(i) + point(x.min(end), px(0.)),
                    size((end - x).abs().max(px(2.)), px(HEIGHT)),
                ))
            })
            .collect()
    }

    pub fn paint(&self, input: &SourceInput, active: bool, window: &mut Window, cx: &mut App) {
        let accent = rgb(LIGHT.accent);
        if !input.selected().is_empty() {
            for rect in self.rects(input.selected()) {
                window.paint_quad(fill(rect, accent.alpha(0.25)));
            }
        }
        for (i, row) in self.rows.iter().enumerate() {
            let pos = self.origin(i);
            if pos.y + px(HEIGHT) > self.bounds.top() && pos.y < self.bounds.bottom() {
                row.line
                    .paint(pos, px(HEIGHT), TextAlign::Left, None, window, cx)
                    .expect("paint shaped sample line");
            }
        }
        if let Some(mark) = &input.marked {
            for rect in self.rects(mark.clone()) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(rect.left(), rect.bottom() - px(2.)),
                        size(rect.size.width, px(2.)),
                    ),
                    accent,
                ));
            }
        }
        if active {
            window.paint_quad(fill(self.caret(input.selection.head.byte), rgb(LIGHT.ink)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_halves_of_the_last_glyph_are_reachable() {
        // "a🌱" has two glyphs and five bytes.
        let stops = [(0, px(0.)), (1, px(8.)), (5, px(24.))];
        assert_eq!(nearest(px(9.), stops.into_iter()), 1);
        assert_eq!(nearest(px(17.), stops.into_iter()), 5);
    }
}
