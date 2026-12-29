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
    Naming,
    Minus,
    Plus,
    File,
    Tables,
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
                line_width: if matches!(which, Symbol::Brush) {
                    2.
                } else {
                    1.55
                },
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
                Symbol::Naming => {
                    for (x, y, a, b) in [
                        (8.5, 6., 15.5, 6.),
                        (12., 6., 12., 18.),
                        (8.5, 18., 15.5, 18.),
                        (4., 4.5, 4., 19.5),
                        (20., 4.5, 20., 19.5),
                    ] {
                        path.move_to(at(x, y));
                        path.line_to(at(a, b));
                    }
                }
                Symbol::Minus | Symbol::Plus => {
                    path.move_to(at(6.5, 12.));
                    path.line_to(at(17.5, 12.));
                    if matches!(which, Symbol::Plus) {
                        path.move_to(at(12., 6.5));
                        path.line_to(at(12., 17.5));
                    }
                }
                Symbol::File => {
                    path.move_to(at(3., 4.));
                    for (x, y) in [(21., 4.), (21., 20.), (3., 20.), (3., 4.)] {
                        path.line_to(at(x, y));
                    }
                    for y in [9., 14.] {
                        path.move_to(at(3., y));
                        path.line_to(at(21., y));
                    }
                    path.move_to(at(10., 9.));
                    path.line_to(at(10., 20.));
                }
                Symbol::Tables => {
                    path.move_to(at(9.7, 8.5));
                    path.line_to(at(18.8, 8.5));
                    arc(&mut path, 2.2, false, 21., 10.7);
                    path.line_to(at(21., 17.8));
                    arc(&mut path, 2.2, false, 18.8, 20.);
                    path.line_to(at(9.7, 20.));
                    arc(&mut path, 2.2, false, 7.5, 17.8);
                    path.line_to(at(7.5, 10.7));
                    arc(&mut path, 2.2, false, 9.7, 8.5);
                    path.move_to(at(7.5, 13.));
                    path.line_to(at(21., 13.));
                    path.move_to(at(13., 13.));
                    path.line_to(at(13., 20.));
                    path.move_to(at(3., 15.5));
                    path.line_to(at(3., 6.2));
                    arc(&mut path, 2.2, false, 5.2, 4.);
                    path.line_to(at(16., 4.));
                }
                Symbol::Brush => {
                    path.move_to(at(11.2, 12.9));
                    path.line_to(at(17.6, 4.3));
                    arc(&mut path, 2.3, false, 21.2, 7.4);
                    path.line_to(at(14.4, 15.5));
                    path.curve_to(at(3.2, 19.9), at(13.8, 23.));
                    path.curve_to(at(6.1, 16.4), at(6., 19.));
                    path.curve_to(at(11.2, 12.9), at(6.3, 12.));
                    arc(&mut path, 3.7, false, 14.4, 15.5);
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
fn emphasis(contrast: bool) -> u32 {
    if contrast { 255 } else { 210 }
}

pub(crate) fn map(part: Part, ink: u32, contrast: bool) -> impl IntoElement {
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
            let hot = emphasis(contrast);
            let dim = if contrast { 110u32 } else { 58 };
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

use gpui::{Pixels, Point, Window};
use pell_views::presentation::styles::GroupId;
// Minimum opacity for marks whose shape identifies a choice. Secondary
// context lines and tonal samples may be fainter.
const CHOICE_INK: f32 = 0.85;

struct Pen<'a> {
    window: &'a mut Window,
    origin: Point<Pixels>,
    ink: u32,
}
impl Pen<'_> {
    fn rect(&mut self, [x, y, w, h]: [f32; 4], radius: f32, a: f32) {
        let bounds = Bounds::new(self.origin + point(px(x), px(y)), size(px(w), px(h)));
        self.window.paint_quad(
            fill(bounds, rgba((self.ink << 8) | (255. * a) as u32)).corner_radii(px(radius)),
        );
    }
    fn ring(&mut self, [x, y, w, h]: [f32; 4], radius: f32, weight: f32) {
        let bounds = Bounds::new(self.origin + point(px(x), px(y)), size(px(w), px(h)));
        self.window.paint_quad(
            outline(bounds, rgb(self.ink), Default::default())
                .corner_radii(px(radius))
                .border_widths(px(weight)),
        );
    }
    fn stroke(&mut self, weight: f32, draw: impl FnOnce(&mut PathBuilder)) {
        let mut path = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
            line_width: weight,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        }));
        draw(&mut path);
        self.window
            .paint_path(path.build().expect("table choice"), rgb(self.ink));
    }
    fn lines(&mut self, lines: &[(f32, f32, f32)], a: f32) {
        for &(x, y, w) in lines {
            self.rect([x, y, w, 2.], 1., a);
        }
    }
    fn picture(&mut self, id: GroupId, i: usize) {
        let origin = self.origin;
        let at = |x, y| origin + point(px(x), px(y));
        if id == GroupId::Link {
            self.stroke(1.5, |p| {
                p.move_to(at(11.7, 7.));
                p.line_to(at(10., 7.));
                p.arc_to(point(px(3.), px(3.)), px(0.), false, false, at(10., 13.));
                p.line_to(at(11.7, 13.));
                p.move_to(at(14.3, 7.));
                p.line_to(at(16., 7.));
                p.arc_to(point(px(3.), px(3.)), px(0.), false, true, at(16., 13.));
                p.line_to(at(14.3, 13.));
                p.move_to(at(10.7, 10.));
                p.line_to(at(15.3, 10.));
            });
        } else if id == GroupId::Preview {
            self.stroke(1.4, |p| {
                p.move_to(at(6., 10.));
                p.curve_to(at(20., 10.), at(13., 0.));
                p.curve_to(at(6., 10.), at(13., 20.));
            });
            self.ring([11., 8., 4., 4.], 2., 1.3);
        } else if id == GroupId::Font {
            self.stroke(1.4, |p| {
                p.move_to(at(10., 8.5));
                p.line_to(at(13., 11.5));
                p.line_to(at(16., 8.5));
            });
        } else if id == GroupId::Space {
            let widths = [20., 14., 17., 11., 15.];
            for (j, w) in widths
                .into_iter()
                .take(if i == 0 { 3 } else { 5 })
                .enumerate()
            {
                self.rect(
                    [
                        3.,
                        if i == 0 {
                            2.5 + j as f32 * 6.5
                        } else {
                            1.3 + j as f32 * 4.
                        },
                        w,
                        2.,
                    ],
                    1.,
                    CHOICE_INK,
                );
            }
        } else if id == GroupId::Align {
            if i == 3 {
                self.rect([3., 2., 13., 3.6], 1., 1.);
                self.lines(&[(3., 8.5, 18.), (3., 13., 10.), (3., 17.5, 15.)], 0.45);
            } else {
                let t = i as f32 / 2.;
                self.lines(
                    &[
                        (3., 3., 20.),
                        (3. + 7. * t, 8., 13.),
                        (3. + 3. * t, 13., 17.),
                    ],
                    1.,
                );
            }
        } else if id == GroupId::Pieces {
            match i {
                0 => self.rect([2., 2., 22., 16.], 3., CHOICE_INK),
                1 => {
                    self.rect([2., 1.5, 22., 4.5], 2., 1.);
                    self.rect([2., 8.5, 22., 10.], 2.5, CHOICE_INK);
                }
                _ => {
                    for y in [1.5, 7.7, 13.9] {
                        if i == 2 {
                            self.rect([2., y, 22., 4.4], 2., CHOICE_INK);
                        } else {
                            for x in [2., 9.7, 17.4] {
                                self.rect([x, y, 6.2, 4.6], 1.6, CHOICE_INK);
                            }
                        }
                    }
                }
            }
        } else if id == GroupId::Corners {
            let r = [0., 4., 8., 13.][i];
            let bounds = Bounds::new(at(4., 3.), size(px(19.), px(16.)));
            self.window
                .paint_quad(
                    fill(bounds, rgba((self.ink << 8) | 41)).corner_radii(gpui::Corners {
                        top_left: px(r),
                        ..Default::default()
                    }),
                );
            self.stroke(1.8, |p| {
                p.move_to(at(4., 19.));
                p.line_to(at(4., 3. + r));
                if r > 0. {
                    p.arc_to(point(px(r), px(r)), px(0.), false, true, at(4. + r, 3.));
                }
                p.line_to(at(23., 3.));
            });
        } else if id == GroupId::Marks {
            if i == 1 {
                for (y, w) in [(2., 21.), (8., 10.), (14., 16.)] {
                    self.rect([2., y, w, 4.], 1.5, CHOICE_INK);
                }
            } else {
                for (j, a) in [0.18, 0.7, 0.45, 0.25, 0.85, 0.5].into_iter().enumerate() {
                    self.rect(
                        [
                            2. + (j % 2) as f32 * 11.4,
                            1.5 + (j / 2) as f32 * 6.2,
                            10.4,
                            5.,
                        ],
                        1.5,
                        a,
                    );
                }
            }
        } else if id == GroupId::Pattern {
            match i {
                0 => self.rect([2., 9.2, 22., 1.6], 0., 1.),
                1 => {
                    for x in [2., 9.5, 17.] {
                        self.rect([x, 9.2, 4.5, 1.6], 0., 1.);
                    }
                }
                _ => {
                    for j in 0..6 {
                        self.rect([2. + 4. * j as f32, 9., 2.2, 2.2], 1.1, 1.);
                    }
                }
            }
        } else if id == GroupId::Stroke
            || (i > 0 && (id == GroupId::HeadLine || id == GroupId::TotalLine))
        {
            let which = if id == GroupId::Stroke {
                i + 1
            } else if id == GroupId::TotalLine && i == 2 {
                3
            } else {
                i
            };
            match which {
                1 => self.rect([2., 10., 22., 1.], 0., 1.),
                2 => self.rect([2., 9., 22., 3.], 0., 1.),
                3 => {
                    for y in [8., 12.] {
                        self.rect([2., y, 22., 1.], 0., 1.);
                    }
                }
                _ => {
                    for x in [2., 10., 18.] {
                        self.rect([x, 9., 6., 2.], 0., 1.);
                    }
                }
            }
        } else if i == 0 {
            self.ring([5.6, 2.6, 14.8, 14.8], 7.4, 1.4);
            self.stroke(1.4, |p| {
                p.move_to(at(8.3, 14.7));
                p.line_to(at(17.7, 5.3));
            });
        } else if id == GroupId::Surface {
            // The centre always exposes the actual moving segment underneath.
            self.ring([1., 0., 24., 20.], 5., 1.5);
            if i == 2 {
                self.ring([5., 4., 16., 12.], 3., 1.5);
            }
        } else if id == GroupId::Fill {
            match i {
                1 => {
                    for y in [2., 8., 14.] {
                        self.rect([2., y, 22., 4.], 1., CHOICE_INK);
                    }
                }
                2 => self.rect([2., 2., 22., 16.], 3., CHOICE_INK),
                _ => {
                    for x in [2., 10., 18.] {
                        self.rect([x, 2., 6., 16.], 1., CHOICE_INK);
                    }
                }
            }
        } else if id == GroupId::ColsLine {
            if i == 1 {
                self.lines(
                    &[
                        (3., 3., 3.),
                        (3., 9., 3.),
                        (3., 15., 3.),
                        (12., 3., 11.),
                        (12., 9., 8.),
                        (12., 15., 10.),
                    ],
                    0.28,
                );
                self.rect([8.5, 1., 1.3, 18.], 0., 1.);
            } else {
                for x in [3., 9.5, 16., 22.5] {
                    self.rect([x, 1., 1., 18.], 0., 1.);
                }
            }
        } else if id == GroupId::Edge {
            if i == 3 {
                self.lines(&[(5.5, 5.5, 15.), (5.5, 9.2, 10.), (5.5, 12.8, 13.)], 0.28);
                self.ring([2., 1.7, 22., 16.6], 3., 1.5);
            } else {
                self.rect([2., 2., 22., 1.8], 0., 1.);
                self.lines(&[(3., 6., 20.), (3., 10., 14.)], 0.28);
                if i == 2 {
                    self.rect([2., 15.7, 22., 1.8], 0., 1.);
                } else {
                    self.lines(&[(3., 15., 17.)], 0.28);
                }
            }
        }
    }
}
// Four miniature body rows cannot show the fifth boundary literally.
pub(crate) fn row_art(rows: pell_views::table_style::RowLines, ink: u32) -> impl IntoElement {
    use pell_views::table_style::RowLines;
    drawing(ink, move |pen| match rows {
        RowLines::None => pen.picture(GroupId::RowsLine, 0),
        RowLines::All => {
            for y in [2., 7., 12., 17.] {
                pen.rect([2., y, 22., 1.], 0., 1.);
            }
        }
        RowLines::Fifth => {
            pen.lines(
                &[
                    (3., 1.5, 16.),
                    (3., 5.5, 20.),
                    (3., 13.5, 18.),
                    (3., 17.5, 13.),
                ],
                0.28,
            );
            pen.rect([2., 10., 22., 1.3], 0., 1.);
        }
    })
}
pub(crate) fn picture(id: GroupId, i: usize, ink: u32) -> impl IntoElement {
    drawing(ink, move |pen| pen.picture(id, i))
}
fn drawing(ink: u32, draw: impl FnOnce(&mut Pen<'_>) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            draw(&mut Pen {
                window,
                origin: bounds.center() - point(px(13.), px(10.)),
                ink,
            });
        },
    )
    .w(px(26.))
    .h(px(20.))
    .flex_none()
}

#[test]
fn tab_map_emphasis_is_distinguishable_after_compositing() {
    use super::{contrast, contrast_ratio, ground, tab, test_palettes};
    for p in test_palettes() {
        for (ink, bg) in [(p.accent, tab(p)), (p.quiet, ground(p))] {
            let mark = pell_views::table_style::Paint {
                rgb: ink,
                alpha: emphasis(contrast(p)) as f32 / 255.,
            };
            let ratio = contrast_ratio(mark.over(bg), bg);
            assert!(ratio >= 3., "map {ink:x} on {bg:x} gives {ratio}");
        }
    }
}

#[test]
fn choice_shapes_keep_contrast_on_both_sides_of_a_slide() {
    use super::{chosen, contrast_ratio, picture_ink, raised, test_palettes, well};
    use pell_views::table_style::Paint;

    for p in test_palettes() {
        for rgb in [chosen(p), picture_ink(p)] {
            for bg in [raised(p), well(p)] {
                // Match the byte conversion in Pen::rect.
                let alpha = (255. * CHOICE_INK) as u8 as f32 / 255.;
                let ratio = contrast_ratio(Paint { rgb, alpha }.over(bg), bg);
                assert!(ratio >= 3., "choice {rgb:x} on {bg:x} gives {ratio}");
            }
        }
    }
}
