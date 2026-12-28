//! Collect visible grid artwork below the existing selection contours and ink.
use super::super::{Metrics, native_font};
use super::{Layout, Palette, Selection, clips, contrast, range};
use gpui::{
    BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Edges, Font, PaintQuad, Pixels, Rgba,
    canvas, point, prelude::*, px, quad, rgb, transparent_black,
};
use pell_views::table_style::{
    self as ts, CellPaint, Decoration, Edge, HeaderLine, Paint, Pieces, Row, Rule, Surface,
};

pub(super) fn color(p: Paint) -> Rgba {
    rgb(p.rgb).opacity(p.alpha)
}

pub(super) struct Skin<'a> {
    pub resolved: ts::Resolved,
    pub metrics: &'a Metrics,
    pub fonts: [Font; 5],
    pub view: super::Viewport,
    pub palette: Palette,
    theme: ts::Theme,
    unit: f32,
    scale: f32,
    radius: f32,
}

impl<'a> Skin<'a> {
    pub fn new(
        style: &ts::Style,
        geometry: ts::Layout,
        metrics: &'a Metrics,
        font: &Font,
        p: Palette,
        layout: &Layout<'_>,
        frame: &super::super::Frame,
    ) -> Self {
        let theme = ts::Theme {
            dark: range::dark(p),
            contrast: contrast(p),
        };
        let resolved = style.resolve(geometry, theme);
        let unit = layout.zoom();
        let radius = resolved.corners().radius(frame.view.compact) * unit;
        Self {
            view: frame.view,
            palette: p,
            resolved,
            metrics,
            fonts: metrics.text.each_ref().map(|t| native_font(font, t)),
            theme,
            unit,
            scale: frame.scale,
            radius,
        }
    }

    pub fn row(&self, index: Option<usize>) -> Row {
        index.map_or(Row::Header, |i| {
            Row::Body(i - usize::from(self.resolved.layout().header))
        })
    }

    pub fn cell(
        &self,
        index: Option<usize>,
        col: usize,
        value: &str,
        p: Palette,
        selection: Selection<'_>,
    ) -> CellPaint<'_> {
        let scale = self.metrics.scale(col);
        let mark = scale.and_then(|s| s.mark(value));
        let mut cell = self
            .resolved
            .cell(self.row(index), col, scale.is_some(), mark, p.paper)
            .expect("visible cell");
        let (washes, count) = range::overlays(selection, p, index.unwrap_or(0), col);
        if count > 0 {
            let layers = &washes[..count];
            let mut base = p.paper;
            for paint in [cell.face, cell.band, cell.accent].into_iter().flatten() {
                base = paint.over(base);
            }
            let ink = self.theme.ink(
                cell.text.ink,
                if cell.accent.is_some_and(|p| p.alpha == 1.) {
                    ts::Ground::Solid
                } else {
                    self.resolved.ground(cell.role)
                },
            );
            cell.ink = match &mut cell.decoration {
                Some(Decoration::Bar { paint, .. }) => ink.readable_bar(base, paint, layers),
                other => {
                    if let Some(Decoration::Heat(paint)) = other {
                        base = paint.over(base);
                    }
                    ink.readable(layers.iter().fold(base, |bg, p| p.over(bg)))
                }
            };
        }
        cell
    }
}

#[derive(Default)]
pub(super) struct Art {
    bands: [Vec<PaintQuad>; 2],
    shadows: Vec<(Bounds<Pixels>, Corners<Pixels>)>,
}

pub(super) fn bounds(x: f32, y: f32, right: f32, bottom: f32) -> Bounds<Pixels> {
    Bounds::from_corners(point(px(x), px(y)), point(px(right), px(bottom)))
}

fn solid(b: Bounds<Pixels>, r: Corners<Pixels>, p: Paint) -> PaintQuad {
    quad(
        b,
        r,
        color(p),
        px(0.),
        transparent_black(),
        BorderStyle::default(),
    )
}

impl Art {
    pub fn layer(
        self,
        skin: &Skin<'_>,
        layout: &Layout<'_>,
        width: f32,
    ) -> impl IntoElement + use<> {
        let clips = clips(layout, width);
        let shadows = skin.theme.shadows().map(|(offset, blur, p)| {
            BoxShadow::new(px(0.), px(offset), color(p).into()).blur_radius(px(blur))
        });
        canvas(
            |_, _, _| (),
            move |area, (), window, _| {
                for (mut b, r) in self.shadows {
                    b.origin += area.origin;
                    window.paint_drop_shadows(b, r, &shadows);
                }
                for (quads, clip) in self.bands.into_iter().zip(clips) {
                    let mut mask = area;
                    mask.origin.x += px(clip.start);
                    mask.size.width = px(clip.end - clip.start);
                    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                        for mut q in quads {
                            q.bounds.origin += area.origin;
                            window.paint_quad(q);
                        }
                    });
                }
            },
        )
        .absolute()
        .inset_0()
    }

    pub fn add(
        &mut self,
        skin: &Skin<'_>,
        row: Row,
        col: usize,
        area: Bounds<Pixels>,
        cell: &CellPaint<'_>,
        layout: &Layout<'_>,
    ) {
        let style = &skin.resolved;
        let grid = style.layout();
        let header = row == Row::Header;
        let first = header || !grid.header && row == Row::Body(0);
        let last = if header {
            grid.rows == 0
        } else {
            row == Row::Body(grid.rows - 1)
        };
        let pieces = style.pieces();
        let cells = pieces == Pieces::Cells;
        let rows = matches!(pieces, Pieces::Rows | Pieces::Cells);
        let left = cells || col == 0;
        let right = cells || col + 1 == grid.columns;
        let top = first || rows || pieces == Pieces::Header && row == Row::Body(0);
        let bottom = last || rows || pieces == Pieces::Header && header;
        let unit = skin.unit;
        let gap = 2. * unit;
        let l = area.left().as_f32() + if cells && col > 0 { gap } else { 0. };
        let r = area.right().as_f32()
            - if cells && col + 1 < grid.columns {
                gap
            } else {
                0.
            };
        let t = area.top().as_f32() + if rows || top && !first { gap } else { 0. };
        let b = area.bottom().as_f32() - if rows || bottom && !last { gap } else { 0. };
        if r <= l || b <= t {
            return;
        }
        let radius = skin.radius.min((r - l) / 2.).min((b - t) / 2.);
        let corner = |yes| px(if yes { radius } else { 0. });
        let corners = Corners {
            top_left: corner(left && top),
            top_right: corner(right && top),
            bottom_left: corner(left && bottom),
            bottom_right: corner(right && bottom),
        };
        let rect = bounds(l, t, r, b);
        let bare = header && style.bare_header();
        if style.surface() == Surface::Raised
            && !bare
            && (cells || col == 0 || grid.pins == 0 && col == layout.columns()[1].start)
        {
            let span = if cells {
                rect
            } else {
                let x = layout.gutter().end;
                let end = layout
                    .column(grid.columns - 1)
                    .map_or(skin.view.width + skin.radius, |s| s.end);
                bounds(x, t, end, b)
            };
            self.shadows.push((
                span,
                Corners {
                    top_left: corner(top),
                    top_right: corner(top),
                    bottom_left: corner(bottom),
                    bottom_right: corner(bottom),
                },
            ));
        }
        let quads = &mut self.bands[usize::from(col >= grid.pins)];
        for fill in [cell.face, cell.band, cell.accent].into_iter().flatten() {
            quads.push(solid(rect, corners, fill));
        }
        match cell.decoration {
            Some(Decoration::Heat(paint)) => quads.push(solid(rect, corners, paint)),
            Some(Decoration::Bar { from, to, paint }) => {
                let inset = 4. * unit;
                let h = inset.min((b - t) * 0.13);
                let width = (r - l - 2. * inset).max(0.);
                let len = ((to - from) * width).max(2. * unit).min(width);
                let x = l + inset + (from * width).min(width - len);
                quads.push(solid(
                    bounds(x, t + h, x + len, b - h - unit),
                    px(3. * unit).into(),
                    paint,
                ));
            }
            None => {}
        }
        if let Some(rule) = cell.below {
            let split = rule.kind == HeaderLine::Split;
            let x = l + if split && col > 0 { 3. * unit } else { 0. };
            let end = r - if split && col + 1 < grid.columns {
                3. * unit
            } else {
                0.
            };
            line(
                quads,
                rule,
                skin,
                x,
                b - rule.thickness(unit, skin.scale),
                end - x,
                false,
            );
        }
        if let Some(rule) = cell.right {
            line(
                quads,
                rule,
                skin,
                r - rule.thickness(unit, skin.scale),
                t,
                b - t,
                true,
            );
        }
        if last
            && grid.total
            && let Some((start, rule)) = style.total_rule()
            && col >= start
        {
            line(quads, rule, skin, l, t, r - l, false);
        }
        let (edge, Some(rule)) = style.outline() else {
            return;
        };
        let thickness = rule.thickness(unit, skin.scale);
        if edge == Edge::Frame && !bare {
            let double = rule.kind == HeaderLine::Double;
            let hair = (unit * skin.scale).round().max(1.) / skin.scale;
            let weight = if double { hair } else { thickness };
            let side = |on| px(if on { weight } else { 0. });
            let edges = Edges {
                left: side(left),
                right: side(right),
                top: side(top),
                bottom: side(bottom),
            };
            for inset in [0., thickness - hair]
                .into_iter()
                .take(if double { 2 } else { 1 })
            {
                let shifted = |on| if on { inset } else { 0. };
                let rim = bounds(
                    l + shifted(left),
                    t + shifted(top),
                    r - shifted(right),
                    b - shifted(bottom),
                );
                quads.push(quad(
                    rim,
                    corners.map(|v| (*v - px(inset)).max(px(0.))),
                    transparent_black(),
                    edges,
                    color(rule.paint),
                    BorderStyle::Solid,
                ));
            }
        } else if matches!(edge, Edge::Both | Edge::Top) {
            if first {
                line(quads, rule, skin, l, t, r - l, false);
            }
            if last && edge == Edge::Both {
                line(quads, rule, skin, l, b - thickness, r - l, false);
            }
        }
    }
}

fn line(
    out: &mut Vec<PaintQuad>,
    rule: Rule,
    skin: &Skin<'_>,
    x: f32,
    y: f32,
    len: f32,
    vertical: bool,
) {
    let w = rule.thickness(skin.unit, skin.scale);
    let mut segment = |start: f32, end: f32, offset: f32, weight: f32, round: bool| {
        let rect = if vertical {
            bounds(x + offset, y + start, x + offset + weight, y + end)
        } else {
            bounds(x + start, y + offset, x + end, y + offset + weight)
        };
        out.push(solid(
            rect,
            px(if round { weight / 2. } else { 0. }).into(),
            rule.paint,
        ));
    };
    if let Some([dash, gap]) = rule.dash() {
        let mut start = 0.;
        while start < len {
            segment(
                start,
                (start + (dash * skin.unit).max(w)).min(len),
                0.,
                w,
                dash == 0.,
            );
            start += (dash + gap) * skin.unit;
        }
    } else if rule.kind == HeaderLine::Double {
        let hair = (skin.unit * skin.scale).round().max(1.) / skin.scale;
        segment(0., len, 0., hair, false);
        segment(0., len, w - hair, hair, false);
    } else {
        segment(0., len, 0., w, false);
    }
}
