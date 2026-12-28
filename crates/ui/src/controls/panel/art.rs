//! Table map and actions use paths with transparent interiors.
use gpui::{
    Bounds, LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions, canvas, fill, outline, point,
    prelude::*, px, rgb, rgba, size,
};
use pell_views::presentation::styles::Part;

pub(crate) fn brush(ink: u32) -> impl IntoElement {
    symbol(Symbol::Brush, ink, 20.)
}
pub(crate) enum Symbol {
    Brush,
    Undo,
    Reset,
}
pub(crate) fn symbol(which: Symbol, ink: u32, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = side
                / if matches!(which, Symbol::Undo) {
                    18.
                } else {
                    24.
                };
            let at = |x, y| bounds.origin + point(px(x * scale), px(y * scale));
            let mut path = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
                line_width: 1.55,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            }));
            let arc = |p: &mut PathBuilder, r: f32, large, x, y| {
                p.arc_to(
                    point(px(r * scale), px(r * scale)),
                    px(0.),
                    large,
                    true,
                    at(x, y),
                )
            };
            match which {
                Symbol::Brush => {
                    path.move_to(at(11.2, 12.9));
                    path.line_to(at(17.9, 4.6));
                    arc(&mut path, 1.95, false, 20.9, 7.1);
                    path.line_to(at(14., 15.2));
                    path.curve_to(at(3.2, 19.9), at(13.8, 23.));
                    path.curve_to(at(6.1, 16.4), at(6., 19.));
                    path.curve_to(at(11.2, 12.9), at(6.3, 12.));
                    arc(&mut path, 3.7, false, 14., 15.2);
                }
                Symbol::Undo => {
                    path.move_to(at(5.375, 2.675));
                    path.line_to(at(2., 6.05));
                    path.line_to(at(5.375, 9.425));
                    path.move_to(at(2., 6.05));
                    path.line_to(at(11.531, 6.05));
                    arc(&mut path, 4.469, false, 11.531, 14.988);
                    path.line_to(at(5.825, 14.988));
                }
                Symbol::Reset => {
                    path.move_to(at(4.1, 7.7));
                    arc(&mut path, 8.9, true, 3.1, 12.8);
                    path.move_to(at(3.7, 2.7));
                    path.line_to(at(3.7, 8.));
                    path.line_to(at(9., 8.));
                }
            }
            window.paint_path(path.build().expect("table action path"), rgb(ink));
        },
    )
    .size(px(side))
    .flex_none()
}
pub(crate) fn map(part: Part, ink: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let rect =
                |x, y, w, h| Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)));
            let mut mark = |x, y, w, h, r, alpha| {
                window.paint_quad(
                    fill(rect(x, y, w, h), rgba((ink << 8) | alpha)).corner_radii(px(r)),
                )
            };
            let hot = 210u32;
            let dim = 58u32;
            match part {
                Part::Styles => {
                    for i in 0..4 {
                        mark(
                            2. + 12. * (i % 2) as f32,
                            1. + 10. * (i / 2) as f32,
                            10.,
                            8.,
                            2.2,
                            if i == 3 { dim } else { hot },
                        );
                    }
                }
                Part::Table => {
                    mark(2., 1., 22., 18., 3.5, 50);
                    window.paint_quad(
                        outline(rect(2., 1., 22., 18.), rgb(ink), Default::default())
                            .corner_radii(px(3.5))
                            .border_widths(px(1.5)),
                    );
                }
                Part::Header => {
                    mark(2., 1., 22., 5., 1.5, hot);
                    for y in [8.5, 12.5, 16.5] {
                        mark(3., y, 20., 2.5, 1., dim);
                    }
                }
                Part::Rows => {
                    mark(2., 1., 22., 4., 1.2, dim);
                    for y in [7., 11.5, 16.] {
                        mark(2., y, 22., 3.2, 1., hot);
                    }
                }
                Part::Lines => {
                    for y in [1., 6.5, 12., 17.5] {
                        mark(2., y, 22., 1.5, 0.5, hot);
                    }
                    for x in [9., 16.] {
                        mark(x, 1., 1.5, 18., 0.5, hot);
                    }
                }
                Part::Pinned => {
                    mark(2., 1., 7., 18., 1.8, hot);
                    mark(11., 1., 13., 4., 1., dim);
                    for y in [7.5, 12., 16.5] {
                        mark(11., y, 13., 2.5, 1., dim);
                    }
                }
                Part::Total => {
                    mark(2., 1., 22., 4., 1.2, dim);
                    for y in [7., 11.] {
                        mark(3., y, 20., 2.5, 1., dim);
                    }
                    mark(2., 15., 22., 4.5, 1.5, hot);
                }
            }
        },
    )
    .w(px(26.))
    .h(px(20.))
    .flex_none()
}
