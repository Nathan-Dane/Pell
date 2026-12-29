//! Collect visible grid artwork below the existing selection contours and ink.
use super::super::{Metrics, RoleMap};
use super::{Layout, Palette, Selection, clips, contrast, range};
use gpui::{
    BorderStyle, Bounds, BoxShadow, ContentMask, Corners, Edges, Font, PaintQuad, Pixels, Point,
    Rgba, canvas, point, prelude::*, px, quad, rgb, transparent_black,
};
use pell_views::table_style::{
    self as ts, CellPaint, Decoration, Edge, HeaderLine, Paint, Pieces, Row, Rule, Surface,
};

pub(super) fn color(p: Paint) -> Rgba {
    rgb(p.rgb).opacity(p.alpha)
}

impl Palette {
    pub(crate) fn table_palette(self) -> ts::TablePalette {
        ts::TablePalette {
            theme: ts::Theme {
                dark: range::dark(self),
                contrast: contrast(self),
            },
            tint: self.accent,
            solid: self.accent_solid,
            on_solid: self.on_accent_solid,
        }
    }
}

pub(super) struct Skin<'a> {
    pub base: crate::surfaces::Layer,
    pub resolved: ts::Resolved,
    previous: Vec<(ts::Resolved, f32)>,
    pub metrics: &'a Metrics,
    pub fonts: RoleMap<Font>,
    pub view: super::Viewport,
    pub palette: Palette,
    colors: ts::TablePalette,
    pub unit: f32,
    scale: f32,
    radius: f32,
    shadow: f32,
    outline: (Edge, Option<Rule>),
    total_rule: Option<(usize, Rule)>,
    plain: bool,
    source_total: Option<usize>,
    pinned_fill: bool,
    total_fill: bool,
}

impl<'a> Skin<'a> {
    pub fn new(
        grid: &super::GridState<'_, impl std::ops::Deref<Target = super::super::TablePane>>,
        metrics: &'a Metrics,
        fonts: &RoleMap<Font>,
        p: Palette,
        layout: &Layout<'_>,
        frame: &super::super::Frame,
    ) -> Self {
        let colors = p.table_palette();
        let view = frame.view;
        let style = grid.style();
        let geometry = super::style_layout(grid, view, layout);
        let resolved = style.resolve_with_palette(geometry, colors);
        let unit = layout.zoom();
        let radius = resolved.corners().radius(frame.view.compact) * unit;
        Self {
            base: Default::default(),
            view: frame.view,
            palette: p,
            shadow: f32::from(resolved.surface() == Surface::Raised),
            outline: resolved.outline(),
            total_rule: resolved.total_rule(),
            resolved,
            previous: Vec::new(),
            metrics,
            fonts: fonts.clone(),
            colors,
            unit,
            scale: frame.scale,
            radius,
            pinned_fill: geometry.pins > 0
                && geometry.rows > 0
                && style.pinned_fill != ts::Accent::None,
            total_fill: geometry.total && style.total_fill != ts::Accent::None,
            source_total: grid
                .index()
                .records()
                .checked_sub(1)
                .filter(|_| grid.total())
                .and_then(|record| grid.display_row(record)),
            plain: *style == ts::Style::default(),
        }
    }

    pub fn transition(&mut self, layers: &[(ts::Style, f32)]) {
        if layers.is_empty() {
            return;
        }
        use super::transition::{mix, rule};
        for (style, t) in layers {
            let from = style.resolve_with_palette(self.resolved.layout(), self.colors);
            self.previous.push((from, *t));
        }
        self.shadow = mix(
            &self.previous,
            &self.resolved,
            |s| f32::from(s.surface() == Surface::Raised),
            |a, b, t| a + (b - a) * t,
        );
        self.outline = mix(
            &self.previous,
            &self.resolved,
            |s| {
                if s.pieces() == self.resolved.pieces() {
                    s.outline()
                } else {
                    (Edge::None, None)
                }
            },
            |(old, a), (new, b), t| (if b.is_some() { new } else { old }, rule(a, b, t)),
        );
        self.total_rule = mix(
            &self.previous,
            &self.resolved,
            |s| {
                if s.pieces() == self.resolved.pieces() {
                    s.total_rule()
                } else {
                    None
                }
            },
            |a, b, t| Some((b.or(a)?.0, rule(a.map(|r| r.1), b.map(|r| r.1), t)?)),
        );
        let radius = |s: &ts::Resolved| s.corners().radius(self.view.compact) * self.unit;
        self.radius = mix(&self.previous, &self.resolved, radius, |a, b, t| {
            a + (b - a) * t
        });
    }

    pub fn row(&self, index: Option<usize>) -> Row {
        index.map_or(Row::Header, |i| {
            Row::Body(i - usize::from(self.resolved.layout().header))
        })
    }

    pub fn arrow_ink(&self, cell: &CellPaint<'_>, col: usize, selection: Selection<'_>) -> u32 {
        let p = self.palette;
        let (washes, n) = range::overlays(selection, p, 0, col);
        let bg = [cell.face, cell.band, cell.accent]
            .into_iter()
            .flatten()
            .chain(washes.into_iter().take(n))
            .fold(p.paper, |bg, layer| layer.over(bg));
        let current =
            !selection.sort_stale && selection.sort.is_some_and(|(column, _)| column == col);
        Paint {
            rgb: if current { p.accent } else { p.quiet },
            alpha: 1.,
        }
        .readable(bg)
        .rgb
    }

    pub fn cell(
        &self,
        index: Option<usize>,
        col: usize,
        value: &str,
        selection: Selection<'_>,
    ) -> CellPaint<'_> {
        let p = self.palette;
        let scale = self.metrics.scale(col);
        let mark = scale
            .filter(|_| index.is_some() && index != self.source_total)
            .and_then(|s| s.mark(value));
        let mut cell = super::transition::mix(
            &self.previous,
            &self.resolved,
            |s| {
                let mut cell = s
                    .cell(self.row(index), col, scale.is_some(), mark, p.paper)
                    .expect("visible cell");
                // Never restroke an old grid on newly separated pieces.
                if s.pieces() != self.resolved.pieces() {
                    cell.below = None;
                    cell.right = None;
                }
                cell
            },
            super::transition::blend,
        );

        if self.plain
            && index.is_some_and(|i| selection.highlighted(i) || selection.highlighted(i + 1))
        {
            cell.below = None;
        }
        let (washes, count) = range::overlays(selection, p, index.unwrap_or(0), col);
        if count > 0 || !self.previous.is_empty() {
            let layers = &washes[..count];
            let mut base = p.paper;
            for paint in [cell.face, cell.band, cell.accent].into_iter().flatten() {
                base = paint.over(base);
            }
            let ink = if !self.previous.is_empty() {
                cell.ink
            } else {
                self.colors.ink(
                    cell.text.ink,
                    if cell.accent.is_some_and(|p| p.alpha == 1.) {
                        ts::Ground::Solid
                    } else {
                        self.resolved.ground(cell.role)
                    },
                )
            };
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
    bases: [Vec<PaintQuad>; 2],
    bands: [Vec<PaintQuad>; 2],
    body: bool,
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

// The inside of a turn is the area between the two straight edges and
// a quarter circle. Paint only that area, leaving the underlying surface intact.
fn turn(x: f32, y: f32, radius: f32, below: bool, scale: f32) -> gpui::PathBuilder {
    let mut path = gpui::PathBuilder::fill();
    let r = px(radius);
    // Extend the straight edge one device pixel behind the clip. This keeps
    // path antialiasing off the shared edge, even for translucent accents.
    let left = px(x - 1. / scale);
    path.move_to(point(left, px(y)));
    path.line_to(point(px(x) + r, px(y)));
    path.arc_to(
        point(r, r),
        px(0.),
        false,
        !below,
        point(px(x), px(y) + if below { r } else { -r }),
    );
    path.line_to(point(left, px(y) + if below { r } else { -r }));
    path.close();
    path
}

impl Skin<'_> {
    fn joins(&self, layout: &Layout<'_>) -> Vec<(gpui::PathBuilder, Paint, Bounds<Pixels>)> {
        let grid = self.resolved.layout();
        let pieces = self.resolved.pieces();
        if self.radius == 0.
            || grid.pins == 0
            || grid.rows <= usize::from(grid.total)
            || matches!(pieces, Pieces::Rows | Pieces::Cells)
        {
            return Vec::new();
        }
        let accent = |row, col| -> Option<Paint> {
            super::transition::mix(
                &self.previous,
                &self.resolved,
                |s| {
                    s.cell(row, col, false, None, self.palette.paper)
                        .and_then(|cell| cell.accent)
                },
                super::transition::fill,
            )
        };
        let Some(pin) = accent(Row::Body(0), 0) else {
            return Vec::new();
        };
        let head = pieces == Pieces::Whole && grid.header && accent(Row::Header, 0) == Some(pin);
        let total = grid.total && accent(Row::Body(grid.rows - 1), grid.pins) == Some(pin);
        let end = layout
            .row(self.view.records - 1)
            .map(|r| r.start - layout.body_top());
        let x = layout.boundary();
        let mut radius = self.radius.min(layout.row_height() / 2.);
        if let Some(y) = end.filter(|_| total) {
            radius = radius.min(y / if head { 2. } else { 1. });
        }
        let mut paths = Vec::new();
        if radius > 0. {
            if head {
                paths.push((
                    turn(x, 0., radius, true, self.scale),
                    pin,
                    bounds(x, 0., x + radius, radius),
                ));
            }
            if total && let Some(y) = end {
                paths.push((
                    turn(x, y, radius, false, self.scale),
                    pin,
                    bounds(x, y - radius, x + radius, y),
                ));
            }
        }
        paths
    }
}

fn align_join(mask: &mut Bounds<Pixels>, origin: &mut Point<Pixels>, edge: Pixels) {
    let shift = edge - mask.left();
    mask.origin.x += shift;
    mask.size.width -= shift;
    origin.x += shift;
}

impl Art {
    pub fn layer(
        self,
        skin: &Skin<'_>,
        layout: &Layout<'_>,
        width: f32,
    ) -> impl IntoElement + use<> {
        let scene = skin.base.clone();
        let clips = clips(layout, width);
        let joins = if self.body {
            skin.joins(layout)
        } else {
            Vec::new()
        };
        let shadows = skin.colors.theme.shadows().map(|(offset, blur, mut p)| {
            p.alpha *= skin.shadow;
            BoxShadow::new(px(0.), px(offset), color(p).into()).blur_radius(px(blur))
        });
        canvas(
            |_, _, _| (),
            move |area, (), window, _| {
                for (mut b, r) in self.shadows {
                    b.origin += area.origin;
                    for shadow in &shadows {
                        let shape = super::Layer::cover(
                            (b + shadow.offset).dilate(shadow.spread_radius),
                            window.scale_factor(),
                        );
                        if !shape.is_empty() {
                            let area = shape.dilate(shadow.blur_radius * 3.);
                            scene.mark_device(window, area, |source| source.missing(area));
                        }
                    }
                    window.paint_drop_shadows(b, r, &shadows);
                }
                for (((base, quads), clip), joins) in self
                    .bases
                    .into_iter()
                    .zip(self.bands)
                    .zip(clips)
                    .zip([Vec::new(), joins])
                {
                    let mut mask = area;
                    mask.origin.x += px(clip.start);
                    mask.size.width = px(clip.end - clip.start);
                    // GPUI snaps quads to device pixels but leaves paths and
                    // their masks fractional. Share the pinned quad's edge.
                    let mut path_origin = area.origin;
                    if !joins.is_empty() {
                        let edge = window.pixel_snap(mask.left());
                        align_join(&mut mask, &mut path_origin, edge);
                    }
                    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                        for mut q in base {
                            q.bounds.origin += area.origin;
                            super::glass::quad(&scene, window, &q);
                            window.paint_quad(q);
                        }
                        for (mut path, paint, local) in joins {
                            let area = local + path_origin;
                            scene.mark_path(window, area, |source| source.missing(area));
                            path.translate(path_origin);
                            window.paint_path(
                                path.build().expect("rounded accent join"),
                                color(paint),
                            );
                        }
                        for mut q in quads {
                            q.bounds.origin += area.origin;
                            super::glass::quad(&scene, window, &q);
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
        self.body = !header;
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
        if skin.shadow > 0.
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
            if !rows
                && !top
                && let Some((previous, radii)) = self.shadows.last_mut()
            {
                previous.size.height = span.bottom() - previous.top();
                radii.bottom_left = corner(bottom);
                radii.bottom_right = corner(bottom);
            } else {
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
        }
        let band = usize::from(col >= grid.pins);
        for fill in [cell.face, cell.band].into_iter().flatten() {
            self.bases[band].push(solid(rect, corners, fill));
        }
        let quads = &mut self.bands[band];
        if let Some(accent) = cell.accent {
            let mut ends = corners;
            if style.free_accents() && !cells {
                let whole_head = header && pieces == Pieces::Whole;
                let pin = skin.pinned_fill;
                if header {
                    ends.bottom_left = corner(left && !(whole_head && pin));
                    ends.bottom_right = corner(right);
                } else if last && skin.total_fill {
                    ends.top_left = corner(left && (!pin || rows));
                    ends.top_right = corner(right);
                } else if col + 1 == grid.pins {
                    ends.top_right = corner(top);
                    ends.bottom_right = corner(bottom);
                }
            }
            quads.push(solid(rect, ends, accent));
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
            let mut x = l + if split && col > 0 { 3. * unit } else { 0. };
            let mut end = r - if split && col + 1 < grid.columns {
                3. * unit
            } else {
                0.
            };
            if rule.pattern == ts::Pattern::Dotted && !split && !cells {
                // Both clips use the same dot lattice. Draw once per visible
                // band so column boundaries can neither trim nor restart dots.
                let visible = &layout.columns()[band];
                if col == visible.start {
                    let origin = layout.gutter().end;
                    let step = 4. * unit;
                    let clip = &clips(layout, skin.view.width)[band];
                    x = origin + ((clip.start - origin) / step).floor() * step;
                    end = layout
                        .column(visible.end - 1)
                        .map_or(clip.end, |c| c.end.min(clip.end));
                    if band == 0 {
                        end += step;
                    }
                } else {
                    end = x;
                }
            }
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
            && let Some((start, rule)) = skin.total_rule
            && col >= start
        {
            line(quads, rule, skin, l, t, r - l, false);
        }
        let (edge, Some(rule)) = skin.outline else {
            return;
        };
        let thickness = rule.thickness(unit, skin.scale);
        if edge == Edge::Frame && !bare && (left || right || top || bottom) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::table::Frame;
    use pell_design::{
        appearance::ColorScheme,
        table::{Bounds as Pane, Columns, Scroll, Viewport},
    };
    use pell_views::{
        presentation::gallery_table::{COMMA, synthetic},
        table_style::{Preset, Role},
    };

    #[test]
    fn inner_join_and_clip_follow_the_snapped_pin_edge() {
        for edge in [335., 335.5] {
            let mut mask = bounds(335.25, 216., 800., 500.);
            let mut origin = point(px(0.25), px(216.));
            align_join(&mut mask, &mut origin, px(edge));
            assert_eq!(mask.left(), px(edge));
            assert_eq!(origin.x + px(335.), mask.left());
            assert_eq!(mask.right(), px(800.));
        }
    }

    fn with_sample(
        test: impl FnOnce(&mut super::super::GridState<'_>, &Layout<'_>, &Frame, &Font, Selection<'_>),
    ) {
        let mut grid = synthetic(b"h,value\nx,0\ny,12\nz,999", COMMA).expect("sample");
        grid.set_header(true);
        grid.set_total(true);
        grid.set_requested_pins(1);
        grid.start_numeric_scan()
            .expect("scan")
            .run()
            .expect("numbers");
        grid.set_selected(Some((2, 1)));
        let font = gpui::font("system-ui");
        let ranges = grid.selection();
        let columns = Columns::new(&[101., 100.], 1.).expect("columns");
        let frame = Frame {
            view: Viewport {
                width: 380.,
                height: 240.,
                row_numbers: true,
                compact: false,
                header: true,
                pins: 1,
                records: 4,
            },
            scale: 2.,
            usable: Pane {
                left: 0.,
                top: 0.,
                right: 380.,
                bottom: 240.,
            },
        };
        let layout = columns.layout(frame.view, Scroll::default());
        let selection = Selection {
            ranges: &ranges,
            hover: Some(super::super::Hit::Cell { row: 2, column: 1 }),
            snug: false,
            header: true,
            sort_stale: false,
            cell: crate::content::table::selected(&grid),
            focused: true,
            top: 0.,
            scale: 2.,
            parting: false,
            sortable: true,
            sort: None,
        };
        test(&mut grid, &layout, &frame, &font, selection);
    }

    fn pixels(skin: &Skin<'_>, selection: Selection<'_>) -> Vec<u32> {
        let p = skin.palette;
        let mut pixels = Vec::new();
        for (row, col, value) in [
            (None, 1, "h"),
            (Some(1), 0, "x"),
            (Some(1), 1, "6"),
            (Some(2), 1, "12"),
            (Some(3), 1, "999"),
        ] {
            let cell = skin.cell(row, col, value, selection);
            let (washes, n) = range::overlays(selection, p, row.unwrap_or(0), col);
            let base = [cell.face, cell.band, cell.accent]
                .into_iter()
                .flatten()
                .fold(p.paper, |bg, layer| layer.over(bg));
            let (margin, center) = match cell.decoration {
                Some(Decoration::Heat(heat)) => (heat.over(base), heat.over(base)),
                Some(Decoration::Bar { paint, .. }) => (base, paint.over(base)),
                None => (base, base),
            };
            for bg in [margin, center] {
                let bg = washes[..n].iter().fold(bg, |bg, layer| layer.over(bg));
                let ink = cell.ink.over(bg);
                let ratio = crate::controls::panel::contrast_ratio(ink, bg);
                assert!(
                    ratio >= 4.5,
                    "{:?} {row:?} {col} contrast {ratio} ({ink:x} on {bg:x})",
                    p.theme
                );
                pixels.extend([bg, ink]);
            }
        }
        pixels
    }

    #[test]
    fn grid_and_style_previews_share_live_accents_through_transitions() {
        with_sample(|grid, layout, frame, font, selection| {
            let style = ts::Style::default();
            grid.set_style(style.clone());
            let metrics = Metrics::new(grid);
            let fonts = metrics
                .text
                .map(|t| crate::content::table::typography::native_font(font, t));
            for p in crate::controls::panel::test_palettes() {
                let mut skin = Skin::new(grid, &metrics, &fonts, p, layout, frame);
                let header = skin.cell(None, 1, "value", selection);
                assert!(header.accent.is_none());
                assert_eq!(header.below.expect("plain rule").paint.rgb, p.accent);

                let preview = style.preview_with_palette(p.table_palette());
                let (header, _) = preview.cell(0, 1, p.paper).expect("preview");
                assert_eq!(header.below.expect("miniature rule").paint.rgb, p.accent);

                let mut from = style.clone();
                from.header = ts::Header::Tint;
                skin.transition(&[(from, 0.5)]);
                let header = skin.cell(None, 1, "value", selection);
                assert_eq!(header.accent.expect("fading tint").rgb, p.accent);

                let bold = Preset::Bold.style().preview_with_palette(p.table_palette());
                let (header, glyph) = bold.cell(0, 1, p.paper).expect("solid header");
                assert_eq!(header.accent.expect("fill").rgb, p.accent_solid);
                assert_eq!(glyph.expect("glyph").paint.rgb, p.on_accent_solid);
            }
        });
    }

    #[test]
    fn surface_composites_follow_each_accent_in_grid_preview_and_transition() {
        use pell_design::appearance::BorderPolicy;
        with_sample(|grid, layout, frame, font, selection| {
            for surface in [Surface::Pale, Surface::Raised] {
                let style = ts::Style {
                    surface,
                    ..Default::default()
                };
                grid.set_style(style.clone());
                let metrics = Metrics::new(grid);
                let fonts = metrics
                    .text
                    .map(|t| crate::content::table::typography::native_font(font, t));
                for scheme in [ColorScheme::Light, ColorScheme::Dark] {
                    let mut composites = std::collections::BTreeSet::new();
                    for p in crate::controls::panel::test_palettes().filter(|p| {
                        p.theme.scheme == scheme && p.theme.borders == BorderPolicy::Subtle
                    }) {
                        let mut skin = Skin::new(grid, &metrics, &fonts, p, layout, frame);
                        let cell = skin.cell(Some(1), 1, "0", selection);
                        let face = cell.face.expect("surface");
                        assert!(face.alpha > 0. && face.alpha <= 1.);
                        assert_eq!(face.alpha == 1., surface == Surface::Raised);
                        assert_eq!(skin.shadow, f32::from(surface == Surface::Raised));
                        let bg = face.over(p.paper);
                        assert_ne!(bg, p.paper);
                        assert!(composites.insert(bg));
                        assert!(
                            crate::controls::panel::contrast_ratio(cell.ink.over(bg), bg) >= 4.5
                        );
                        let preview = style.preview_with_palette(p.table_palette());
                        let (mini, _) = preview.cell(1, 1, p.paper).expect("miniature");
                        assert_eq!(mini.face, Some(face));

                        skin.transition(&[(ts::Style::default(), 0.5)]);
                        let halfway = skin.cell(Some(1), 1, "0", selection).face.expect("fade");
                        assert_eq!(halfway.rgb, face.rgb);
                        assert_eq!(halfway.alpha, face.alpha * 0.5);
                        assert_eq!(skin.shadow, 0.5 * f32::from(surface == Surface::Raised));
                    }
                    assert_eq!(composites.len(), 5);
                }
            }
        });
    }

    #[test]
    fn animated_cells_keep_contrast_after_selection_and_marks() {
        with_sample(|grid, layout, frame, font, selection| {
            assert!(selection.ranges.contains(2, 1));
            for p in crate::controls::panel::test_palettes() {
                for target in Preset::ALL {
                    grid.set_style(target.style());
                    let metrics = Metrics::new(grid);
                    let fonts = metrics
                        .text
                        .map(|t| crate::content::table::typography::native_font(font, t));
                    for source in Preset::ALL {
                        for fraction in [0., 0.125, 0.25, 0.5, 0.75, 0.875, 1.] {
                            let mut skin = Skin::new(grid, &metrics, &fonts, p, layout, frame);
                            if fraction < 1. {
                                skin.transition(&[(source.style(), fraction)]);
                            }
                            pixels(&skin, selection);
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn interrupted_paint_tracks_unpruned_composite() {
        use std::time::{Duration, Instant};
        with_sample(|grid, layout, frame, font, selection| {
            for p in crate::controls::panel::test_palettes() {
                for step in [8, 16, 32] {
                    let mut motion = super::super::transition::Transition::default();
                    let mut at = Instant::now();
                    let mut prior = Preset::Plain.style();
                    let mut reference = Vec::new();
                    motion.sample(&prior, false, at);
                    let mut worst = [0; 2];
                    for preset in [
                        Preset::Bold,
                        Preset::Grid,
                        Preset::Heat,
                        Preset::Bars,
                        Preset::Plain,
                    ]
                    .into_iter()
                    .cycle()
                    .take(50)
                    {
                        let style = preset.style();
                        motion.sample(&style, false, at);
                        at += Duration::from_millis(step);
                        motion.sample(&style, false, at);
                        reference.push((prior, crate::controls::panel::ease(step as f32 / 160.)));
                        prior = style.clone();
                        grid.set_style(style);
                        let metrics = Metrics::new(grid);
                        let fonts = metrics
                            .text
                            .map(|t| crate::content::table::typography::native_font(font, t));
                        let render = |layers: &[(ts::Style, f32)]| {
                            let mut skin = Skin::new(grid, &metrics, &fonts, p, layout, frame);
                            skin.transition(layers);
                            let sample = pixels(&skin, selection);
                            // At zero-based pick 13 the Heat wash still covers
                            // the margin, even though Bars is the live target.
                            if step == 16 && reference.len() == 14 {
                                let cell = skin.cell(Some(2), 1, "12", selection);
                                assert!(
                                    matches!(cell.decoration, Some(Decoration::Heat(p)) if p.alpha > 0.)
                                );
                                // Fourth sample, background at margin and center.
                                assert_eq!(sample[12], sample[14]);
                            }
                            sample
                        };
                        for (i, (a, b)) in render(motion.layers())
                            .into_iter()
                            .zip(render(&reference))
                            .enumerate()
                        {
                            for shift in [0, 8, 16] {
                                let delta = ((a >> shift) & 255u32).abs_diff((b >> shift) & 255u32);
                                worst[i % 2] = worst[i % 2].max(delta);
                            }
                        }
                    }
                    // Absolute sRGB error on fills and readable ink for this
                    // stress sequence, in 8-bit channel units. Longer intervals
                    // leave less residual weight in the retired history.
                    let limit = match step {
                        8 => 28,
                        16 => 16,
                        _ => 1,
                    };
                    assert!(worst.iter().all(|&d| d <= limit), "{step} ms {worst:?}");
                }
            }
        });
    }

    #[test]
    fn effective_pins_and_total_control_artwork_and_selection_keeps_metrics() {
        with_sample(check_artwork);
    }

    fn check_artwork(
        grid: &mut super::super::GridState<'_>,
        layout: &Layout<'_>,
        frame: &Frame,
        font: &Font,
        selection: Selection<'_>,
    ) {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            for preset in Preset::ALL {
                grid.set_style(preset.style());
                let metrics = Metrics::new(grid);
                let mut skin = Skin::new(
                    grid,
                    &metrics,
                    &metrics
                        .text
                        .map(|t| crate::content::table::typography::native_font(font, t)),
                    p,
                    layout,
                    frame,
                );
                if matches!(preset, Preset::Bold | Preset::Grid) {
                    let joins = skin.joins(layout);
                    assert_eq!(joins.len(), 1);
                    for (path, ink, area) in joins {
                        assert_eq!(area.left(), px(layout.boundary()));
                        assert_eq!(Some(ink), skin.cell(None, 0, "h", selection).accent);
                        path.build().expect("inner header turn");
                    }
                }
                if preset == Preset::Index {
                    let mut dots = Art::default();
                    for col in 0..2 {
                        let span = layout.column(col).expect("visible Index column");
                        let cell = skin.cell(Some(1), col, "1", selection);
                        dots.add(
                            &skin,
                            Row::Body(0),
                            col,
                            bounds(span.start, 0., span.end, 32.),
                            &cell,
                            layout,
                        );
                    }
                    let right = &dots.bands[1];
                    assert!(!right.is_empty());
                    assert!(
                        right
                            .iter()
                            .all(|q| (q.bounds.left().as_f32() - layout.gutter().end) % 4. == 0.)
                    );
                }
                if preset == Preset::Strips {
                    assert!(skin.joins(layout).is_empty());
                }
                let mut art = Art::default();
                for (index, col, raw, role) in [
                    (None, 1, "value", Role::Header),
                    (Some(1), 0, "x", Role::Pinned),
                    (Some(2), 1, "12", Role::Number),
                    (Some(3), 1, "999", Role::Total),
                ] {
                    let cell = skin.cell(index, col, raw, selection);
                    assert_eq!(cell.role, role);
                    assert_eq!(cell.text, skin.resolved.text(role));
                    if role == Role::Total {
                        assert!(cell.decoration.is_none());
                    }
                    if role == Role::Number && preset == Preset::Bars {
                        assert!(matches!(cell.decoration, Some(Decoration::Bar { .. })));
                        assert!(skin.cell(Some(1), col, "0", selection).decoration.is_none());
                    }
                    if role == Role::Number && preset == Preset::Heat {
                        assert!(matches!(cell.decoration, Some(Decoration::Heat(_))));
                    }
                    let span = layout.column(col).expect("visible");
                    let y = layout.row(index.unwrap_or(0)).expect("visible");
                    art.add(
                        &skin,
                        skin.row(index),
                        col,
                        bounds(span.start, y.start, span.end, y.end),
                        &cell,
                        layout,
                    );
                }
                assert!(
                    art.bands
                        .iter()
                        .flatten()
                        .all(|q| q.bounds.size.width > px(0.) && q.bounds.size.height > px(0.))
                );
                if preset == Preset::Heat {
                    skin.transition(&[(Preset::Grid.style(), 0.25)]);
                    assert!(skin.outline.1.is_none());
                    let cell = skin.cell(Some(1), 0, "x", selection);
                    assert!(cell.below.is_none() && cell.right.is_none());
                }
            }
        }

        // A projected total loses its total styling but stays outside the scale.
        use pell_views::surface::table::{Direction, Order};
        for order in [
            Order {
                sort: Some((1, Direction::Descending)),
                filter: None,
            },
            Order {
                sort: None,
                filter: Some((0, "z".into())),
            },
        ] {
            let reply = grid
                .start_order(order)
                .expect("order")
                .run(|| false)
                .expect("project");
            grid.accept_order(reply).expect("apply");
            assert_eq!(grid.file_record(1), Some(3));
            for preset in [Preset::Bars, Preset::Heat] {
                grid.set_style(preset.style());
                let metrics = Metrics::new(grid);
                let p = Palette::for_scheme(ColorScheme::Light);
                let skin = Skin::new(
                    grid,
                    &metrics,
                    &metrics
                        .text
                        .map(|t| crate::content::table::typography::native_font(font, t)),
                    p,
                    layout,
                    frame,
                );
                let cell = skin.cell(Some(1), 1, "999", selection);
                assert_eq!(cell.role, Role::Number);
                assert!(cell.decoration.is_none());
                assert!(skin.resolved.total_rule().is_none());
                if grid.display_rows() > 2 {
                    assert!(skin.cell(Some(2), 1, "12", selection).decoration.is_some());
                }
            }
        }
    }
}
