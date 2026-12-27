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
        let usable = (bounds.size.width - px(2.)).max(px(0.));
        let offset = offset
            .clamp((head - usable).max(px(0.)), head.max(px(0.)))
            .min((line.width - usable).max(px(0.)));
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
        let (at, line) = &self.lines[row];
        let start = line.x_for_index(range.start - at);
        let end = line.x_for_index((range.end - at).min(line.len()));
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
                if active && !selected.is_empty() {
                    window.paint_quad(fill(self.rect(selected.clone()), rgb(p.selection)));
                }
                for (i, (_, line)) in self.lines.iter().enumerate() {
                    let origin = self.origin + point(px(0.), LINE_HEIGHT * i as f32);
                    if origin.y + LINE_HEIGHT >= self.bounds.top()
                        && origin.y < self.bounds.bottom()
                    {
                        line.paint(origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
                            .expect("paint shaped field");
                    }
                }
                if let Some(mark) = &input.marked {
                    let mark = self.rect(mark.clone());
                    window.paint_quad(fill(
                        Bounds::new(
                            point(mark.left(), mark.bottom() - px(2.)),
                            size(mark.size.width, px(1.)),
                        ),
                        rgb(p.ink),
                    ));
                }
                if active && selected.is_empty() {
                    window.paint_quad(fill(self.rect(selected), rgb(p.ink)));
                }
            },
        );
    }
}
