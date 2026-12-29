//! All washes are below the text and rules. Only the cell ink fades at pins.
use super::{Layout, Palette, Selection, rect, row_tint};
use gpui::{Div, PathBuilder, Rgba, canvas, div, point, prelude::*, px, rgb, rgba};
use pell_design::{appearance::ColorScheme, table::RangeArc};

type Contours = Vec<Vec<RangeArc>>;

pub(super) fn dark(p: Palette) -> bool {
    p.theme.scheme == ColorScheme::Dark
}

// Mirror the underlying contour order at the text baseline. A multi-cell
// contour cuts its selected cells out of the row wash.
pub(super) fn overlays(
    s: Selection<'_>,
    p: Palette,
    row: usize,
    col: usize,
) -> ([pell_views::table_style::Paint; 3], usize) {
    use pell_views::table_style::Paint;
    let mut layers = [Paint { rgb: 0, alpha: 0. }; 3];
    let mut n = 0;
    if !s.parting {
        let mut push = |c: Rgba| {
            layers[n] = Paint {
                rgb: u32::from(c) >> 8,
                alpha: c.a,
            };
            n += 1;
        };
        let selected = s.ranges.contains(row, col);
        let same = !s.many() && s.cell.is_some_and(|c| c.row == row);
        if !(row == 0 && s.header) && s.highlighted(row) && !(s.many() && selected) {
            push(row_tint(p, same));
        }
        if selected {
            push(fill(p, s.many(), s.focused));
            if s.many() && s.cell.is_some_and(|c| (c.row, c.column) == (row, col)) {
                push(wash(p, 0x33, 0x2e));
            }
        }
        if matches!(s.hover, Some(super::Hit::Cell {row:r,column:c}) if (r,c)==(row,col)) {
            push(hover(p, selected, same));
        }
    }
    (layers, n)
}

fn wash(p: Palette, light: u32, night: u32) -> Rgba {
    rgba((p.accent << 8) | if dark(p) { night } else { light })
}

fn fill(p: Palette, many: bool, focused: bool) -> Rgba {
    match (many, focused) {
        (true, true) => wash(p, 0x26, 0x2b),
        (true, false) => wash(p, 0x17, 0x1c),
        (false, true) => wash(p, 0x38, 0x38),
        (false, false) => wash(p, 0x1f, 0x24),
    }
}

pub(super) fn hover(p: Palette, selected: bool, same_row: bool) -> Rgba {
    if selected {
        wash(p, 0x1a, 0x1a)
    } else if same_row {
        wash(p, 0x1f, 0x26)
    } else {
        wash(p, 0x17, 0x1f)
    }
}

fn append(path: &mut PathBuilder, contours: &[Vec<RangeArc>]) {
    let at = |[x, y]: [f32; 2]| point(px(x), px(y));
    for contour in contours {
        for (i, arc) in contour.iter().enumerate() {
            if i == 0 {
                path.move_to(at(arc.start));
            } else {
                path.line_to(at(arc.start));
            }
            if arc.radius > 0. {
                let r = px(arc.radius);
                path.arc_to(point(r, r), px(0.), false, arc.clockwise, at(arc.end));
            } else {
                path.line_to(at(arc.end));
            }
        }
        path.close();
    }
}

struct Wash {
    ink: Rgba,
    bounds: gpui::Bounds<gpui::Pixels>,
    radius: Option<f32>,
}

// A contiguous rectangular range has four equal, outward turns. Never
// substitute its bounding box for a hole or an irregular selection.
fn footprint(contours: &[Vec<RangeArc>]) -> (gpui::Bounds<gpui::Pixels>, Option<f32>) {
    let mut left = f32::INFINITY;
    let mut top = f32::INFINITY;
    let mut right = f32::NEG_INFINITY;
    let mut bottom = f32::NEG_INFINITY;
    for arc in contours.iter().flatten() {
        for [x, y] in [arc.start, arc.end] {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
    }
    let radius = match contours {
        [one]
            if one.len() == 4
                && one
                    .iter()
                    .all(|arc| arc.clockwise && arc.radius == one[0].radius) =>
        {
            Some(one[0].radius)
        }
        _ => None,
    };
    (super::style::bounds(left, top, right, bottom), radius)
}

fn layer(
    paths: Vec<(PathBuilder, Wash)>,
    top: f32,
    base: &super::Layer,
) -> impl IntoElement + use<> {
    let base = base.clone();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let origin = bounds.origin - point(px(0.), px(top));
            for (mut builder, wash) in paths {
                builder.translate(origin);
                if let Ok(path) = builder.build() {
                    let area = wash.bounds + origin;
                    base.mark_path(window, area, |source| {
                        if let Some(radius) = wash.radius {
                            source.rounded(area, radius, super::glass::ink(wash.ink));
                        } else {
                            source.missing(area);
                        }
                    });
                    window.paint_path(path, wash.ink);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

fn tint(
    paths: &mut Vec<(PathBuilder, Wash)>,
    contours: &[Vec<RangeArc>],
    color: Rgba,
    outline: Option<(f32, u32)>,
) {
    if contours.is_empty() {
        return;
    }
    let mut path = PathBuilder::fill();
    append(&mut path, contours);
    let (bounds, radius) = footprint(contours);
    paths.push((
        path,
        Wash {
            ink: color,
            bounds,
            radius,
        },
    ));
    if let Some((width, ink)) = outline {
        let mut path = PathBuilder::stroke(px(width));
        append(&mut path, contours);
        paths.push((
            path,
            Wash {
                ink: rgb(ink),
                bounds: bounds.dilate(px(width / 2.)),
                radius: None,
            },
        ));
    }
}

pub(super) struct Background {
    contours: Contours,
    paths: Vec<(PathBuilder, Wash)>,
}

impl Background {
    pub(super) fn new(l: &Layout<'_>, header: bool, s: Selection<'_>, p: Palette) -> Self {
        let mut paths = Vec::new();
        let mut contours = Vec::new();
        if !s.parting {
            let many = s.many();
            let contrast = super::contrast(p);
            if s.ranges.count() > 0 && s.cell.is_some_and(|c| (c.row == 0 && s.header) == header) {
                contours = l.range_contours(header, many, |r, c| s.ranges.contains(r, c));
                tint(
                    &mut paths,
                    &contours,
                    fill(p, many, s.focused),
                    contrast.then_some((2., p.focus)),
                );
                if many && let Some(cell) = s.cell {
                    let lead =
                        l.range_contours(header, true, |r, c| (r, c) == (cell.row, cell.column));
                    tint(
                        &mut paths,
                        &lead,
                        wash(p, 0x33, 0x2e),
                        contrast.then_some((1., p.focus)),
                    );
                }
            }
            if let Some(super::Hit::Cell { row, column }) = s.hover
                && (s.header && row == 0) == header
            {
                let selected = s.ranges.contains(row, column);
                let same = !many && s.cell.is_some_and(|c| c.row == row);
                let over =
                    l.range_contours(header, many && selected, |r, c| (r, c) == (row, column));
                tint(
                    &mut paths,
                    &over,
                    hover(p, selected, same),
                    contrast.then_some((1., if selected { p.focus } else { p.line })),
                );
            }
        }
        Self { contours, paths }
    }

    pub(super) fn paint(self, top: f32, base: &super::Layer) -> Div {
        div()
            .absolute()
            .inset_0()
            .when(!self.paths.is_empty(), |el| {
                el.child(layer(self.paths, top, base))
            })
    }

    /// The even-odd fill cuts the selection out of the hover wash. Clip the
    /// result to just this row so other parts of the compound path stay clear.
    pub(super) fn band(
        &self,
        l: &Layout<'_>,
        span: std::ops::Range<f32>,
        row: usize,
        s: Selection<'_>,
        p: Palette,
        base: &super::Layer,
    ) -> Div {
        let (left, right) = (span.start, span.end);
        let y = l.row(row).expect("visible row");
        let top = y.start + 1.;
        let bottom = y.end - 2.;
        let radius: f32 = if s.snug { 5. } else { 7. };
        let r = radius.min((bottom - top) / 2.).min((right - left) / 2.);
        let at = |x, y| point(px(x), px(y));
        let mut path = PathBuilder::fill();
        path.move_to(at(left + r, top));
        for (x, y, ex, ey) in [
            (right - r, top, right, top + r),
            (right, bottom - r, right - r, bottom),
            (left + r, bottom, left, bottom - r),
            (left, top + r, left + r, top),
        ] {
            path.line_to(at(x, y));
            path.arc_to(at(r, r), px(0.), false, true, at(ex, ey));
        }
        path.close();
        if s.many() {
            append(&mut path, &self.contours);
        }
        let active = !s.many() && s.cell.is_some_and(|c| c.row == row);
        rect(0.0..right, top - l.body_top()..bottom - l.body_top())
            .overflow_hidden()
            .child(layer(
                vec![(
                    path,
                    Wash {
                        ink: row_tint(p, active),
                        bounds: super::style::bounds(left, top, right, bottom),
                        radius: (!s.many() || self.contours.is_empty()).then_some(r),
                    },
                )],
                top,
                base,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compound_hole_active_and_hover_paths_build_in_high_contrast() {
        use super::super::{Hit, Selection};
        use pell_design::{
            appearance::BorderPolicy,
            table::{Columns, Scroll, Viewport},
        };
        use pell_views::{presentation::gallery_table::example, surface::table::RangeMode};
        let mut grid = example();
        grid.begin_range((0, 0), RangeMode::Replace);
        grid.drag_range((2, 2));
        grid.end_range(true);
        grid.begin_range((1, 1), RangeMode::Toggle);
        grid.end_range(true);
        let ranges = grid.selection();
        let columns = Columns::new(&[84.; 3], 1.).expect("valid table fixture");
        let mut p = Palette::for_scheme(ColorScheme::Light);
        p.theme.borders = BorderPolicy::HighContrast;
        for compact in [true, false] {
            let layout = columns.layout(
                Viewport {
                    row_numbers: true,
                    width: 360.,
                    height: 240.,
                    header: false,
                    records: 4,
                    pins: 1,
                    compact,
                },
                Scroll::default(),
            );
            let s = Selection {
                ranges: &ranges,
                hover: Some(Hit::Cell { row: 0, column: 0 }),
                snug: compact,
                header: false,
                sort_stale: false,
                cell: super::super::super::selected(&grid),
                focused: true,
                top: 0.,
                scale: 1.,
                parting: false,
                sortable: true,
                sort: None,
            };
            // Only the hovered row suppresses its adjoining rules, even inside a range.
            let rules_hidden = |hover: Option<usize>| {
                let state = Selection {
                    hover: hover.map(|row| Hit::Cell { row, column: 0 }),
                    ..s
                };
                [0, 1, 2, 3].map(|row| state.highlighted(row) || state.highlighted(row + 1))
            };
            assert_eq!(rules_hidden(Some(1)), [true, true, false, false]);
            assert_eq!(rules_hidden(Some(3)), [false, false, true, true]);
            assert_eq!(rules_hidden(None), [false; 4]);
            let background = Background::new(&layout, false, s, p);
            assert_eq!(background.contours.len(), 2);
            assert!(footprint(&background.contours).1.is_none());
            let single = layout.range_contours(false, false, |r, c| (r, c) == (0, 0));
            let (area, radius) = footprint(&single);
            assert_eq!(radius, Some(if compact { 4. } else { 7. }));
            assert!(area.left() >= px(layout.gutter().end));
            assert!(area.right() <= px(layout.boundary()));
            assert_eq!(background.paths.len(), 6);
            for (builder, _) in background.paths {
                builder.build().expect("rounded compound path");
            }
            assert!(Background::new(&layout, true, s, p).paths.is_empty());
            assert!(
                Background::new(&layout, false, Selection { parting: true, ..s }, p)
                    .paths
                    .is_empty()
            );
        }
    }

    #[test]
    fn selection_and_hover_keep_the_live_accent_over_cell_paint() {
        for p in crate::controls::panel::test_palettes() {
            for wash in [
                fill(p, true, true),
                fill(p, false, false),
                hover(p, true, false),
                row_tint(p, true),
            ] {
                assert_eq!(u32::from(wash) >> 8, p.accent);
                assert!(wash.a > 0. && wash.a < 1.);
            }
        }
    }

    #[test]
    fn focused_and_resting_tints_keep_separate_hover_steps() {
        for (scheme, base, rest, over, on) in [
            (ColorScheme::Light, 0x26, 0x17, 0x17, 0x1f),
            (ColorScheme::Dark, 0x2b, 0x1c, 0x1f, 0x26),
        ] {
            let p = Palette::for_scheme(scheme);
            let alpha = |c: Rgba| (c.a * 255.).round() as u8;
            assert_eq!(alpha(fill(p, true, true)), base);
            assert_eq!(alpha(fill(p, true, false)), rest);
            assert_eq!(alpha(hover(p, false, false)), over);
            assert_eq!(alpha(hover(p, false, true)), on);
            assert_eq!(alpha(hover(p, true, true)), 0x1a);
        }
    }
}
