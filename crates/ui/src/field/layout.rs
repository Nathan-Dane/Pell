use crate::Palette;
use gpui::{
    App, Bounds, ContentMask, Pixels, Point, ShapedLine, TextAlign, TextStyle, Window, fill, point,
    px, rgb, size,
};
use pell_views::presentation::field::Projection;
use std::ops::Range;

const LINE_HEIGHT: Pixels = px(20.);

pub(super) struct Layout {
    line: ShapedLine,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    pub offset: Pixels,
}

impl Layout {
    pub fn new(
        input: &Projection,
        bounds: Bounds<Pixels>,
        offset: Pixels,
        style: &TextStyle,
        window: &Window,
    ) -> Self {
        let run = style.to_run(input.text.len());
        let size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(input.text.clone().into(), size, &[run], None);
        let head = line.x_for_index(input.selection.head.byte);
        let usable = (bounds.size.width - px(2.)).max(px(0.));
        let offset = offset
            .clamp((head - usable).max(px(0.)), head.max(px(0.)))
            .min((line.width - usable).max(px(0.)));
        let origin = point(
            bounds.left() - offset,
            bounds.top() + (bounds.size.height - LINE_HEIGHT) / 2.,
        );
        Self {
            line,
            bounds,
            origin,
            offset,
        }
    }

    pub fn hit(&self, point: Point<Pixels>) -> usize {
        self.line.closest_index_for_x(point.x - self.origin.x)
    }

    pub fn rect(&self, range: Range<usize>) -> Bounds<Pixels> {
        let start = self.line.x_for_index(range.start);
        let end = self.line.x_for_index(range.end);
        Bounds::new(
            self.origin + point(start.min(end), px(0.)),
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
                self.line
                    .paint(self.origin, LINE_HEIGHT, TextAlign::Left, None, window, cx)
                    .expect("paint shaped field");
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
