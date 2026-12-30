//! One painter for the caret and selection of every text surface.
//! Adapters answer Design's geometry questions relative to `origin`, a point
//! in the window near the mask. This only paints and never moves input.
use crate::{Palette, surfaces::Source};
use gpui::{Bounds, PathBuilder, Pixels, Point, Window, fill, point, px, rgb, size};
#[cfg(test)]
use pell_design::caret::Stop;
use pell_design::caret::motion::Pose;
use pell_design::{
    appearance::{BorderPolicy, Color, ColorScheme},
    caret::{Arc, Caret, Row, Shaped, selection},
};
use std::ops::Range;

pub(crate) mod animation;
pub(crate) mod settle;

#[cfg(test)]
mod tests;
pub(crate) mod visual;

pub(crate) struct Painter<'a> {
    pub origin: Point<Pixels>,
    pub palette: Palette,
    pub source: &'a mut Option<Source>,
    pub window: &'a mut Window,
}

impl Painter<'_> {
    /// Paint below the text. The mask trims the overscan on both axes.
    pub fn selection(
        &mut self,
        shaped: &impl Shaped,
        row_count: usize,
        visible: Range<usize>,
        bytes: Range<usize>,
        active: bool,
    ) {
        let mask = self.window.content_mask().bounds - self.origin;
        let clip = f32::from(mask.left())..f32::from(mask.right());
        let loops = selection(shaped, row_count, visible.clone(), clip, bytes);
        self.loops(
            &loops,
            shaped,
            visible,
            highlight(self.palette, active),
            1.,
            true,
        );
    }

    pub fn highlights(
        &mut self,
        frame: &animation::Frame,
        shaped: &impl Shaped,
        visible: Range<usize>,
        fit: Option<Range<f32>>,
    ) {
        let mut paint = |loops: &[Vec<Arc>], alpha, live| {
            let fitted;
            let loops = if let Some(y) = &fit {
                fitted = fit_rows(loops, y.clone());
                &fitted
            } else {
                loops
            };
            self.loops(
                loops,
                shaped,
                visible.clone(),
                self.palette.selection,
                alpha,
                live,
            );
        };
        if let Some(ghost) = &frame.drawn.ghost {
            paint(&ghost.loops, ghost.opacity, false);
        }
        paint(&frame.drawn.selection, 1., true);
    }

    fn loops(
        &mut self,
        loops: &[Vec<Arc>],
        shaped: &impl Shaped,
        visible: Range<usize>,
        ink: u32,
        alpha: f32,
        live: bool,
    ) {
        if loops.is_empty() || alpha <= 0. {
            return;
        }
        let Ok(path) = trace(PathBuilder::fill(), loops, self.origin).build() else {
            return;
        };
        if let Some(edge) = outline(self.palette).filter(|_| live) {
            // Paint inward. Even a span too narrow for an interior keeps
            // exactly the outside silhouette of its original highlight.
            self.window.paint_path(path, rgb(edge));
            let inner = inset(loops);
            if let Ok(path) = trace(PathBuilder::fill(), &inner, self.origin).build() {
                self.window.paint_path(path, rgb(ink));
            }
        } else {
            self.window
                .paint_path(path, crate::surfaces::color(Color { rgb: ink, alpha }));
        }
        if let Some(source) = self.source {
            let mask = self.window.content_mask().bounds - self.origin;
            let areas = if live {
                coverage(loops, visible.map(|i| shaped.row(i)), mask)
            } else {
                outline_coverage(loops, mask)
            };
            for area in areas {
                source.rect(area + self.origin, ink, alpha);
            }
        }
    }

    pub fn pose(&mut self, frame: &animation::Frame, field: bool, fit: Option<Range<f32>>) {
        let (Some(pose), Some(goal)) = (frame.drawn.caret, frame.goal) else {
            return;
        };
        if pose.opacity <= 0. {
            return;
        }
        let scale = self.window.scale_factor();
        let mask = self.window.content_mask().bounds;
        let mut stop = snapped(goal, self.origin, scale);
        if field {
            stop = within(
                stop,
                self.origin.x + px(goal.left + goal.width * 0.5),
                mask,
                scale,
            );
        }
        let bounds = placed(
            pose,
            goal,
            stop,
            scale,
            fit.map(|y| self.origin.y + px(y.start)..self.origin.y + px(y.end)),
        );
        let radius = bounds.size.width / 2.;
        if bounds.size.height < radius * 2. {
            return;
        }
        let ink = Color {
            rgb: self.palette.accent,
            alpha: pose.opacity,
        };
        let color = crate::surfaces::color(ink);
        if pose.angle == 0. {
            self.window
                .paint_quad(fill(bounds, color).corner_radii(radius));
            if let Some(source) = self.source {
                source.rounded(bounds, radius.into(), ink);
            }
        } else {
            let [a, b] = axis(bounds, pose.angle);
            let normal = point(px(pose.angle.cos()), px(pose.angle.sin())) * f32::from(radius);
            let radii = point(radius, radius);
            let mut path = PathBuilder::fill();
            path.move_to(a - normal);
            path.arc_to(radii, px(0.), false, true, a + normal);
            path.line_to(b + normal);
            path.arc_to(radii, px(0.), false, true, b - normal);
            path.close();
            if let Ok(path) = path.build() {
                self.window.paint_path(path, color);
                if let Some(source) = self.source {
                    capsule_coverage(a, b, radius, mask, scale, |area| {
                        source.rect(area, ink.rgb, ink.alpha);
                    });
                }
            }
        }
    }
}

fn axis(bounds: Bounds<Pixels>, angle: f32) -> [Point<Pixels>; 2] {
    let half = f32::from(bounds.size.height - bounds.size.width) * 0.5;
    let v = point(px(-angle.sin() * half), px(angle.cos() * half));
    [bounds.center() - v, bounds.center() + v]
}

fn placed(
    pose: Pose,
    goal: Caret,
    stop: Bounds<Pixels>,
    scale: f32,
    fit: Option<Range<Pixels>>,
) -> Bounds<Pixels> {
    let c = pose.caret;
    let delta = point(
        px(c.left - goal.left + (c.width - goal.width) * 0.5),
        px(c.top - goal.top + (c.height - goal.height) * 0.5),
    );
    let size = size(
        stop.size.width * (c.width / goal.width),
        stop.size.height * (c.height / goal.height),
    );
    let mut bounds = Bounds::new(
        stop.center() + delta - point(size.width / 2., size.height / 2.),
        size,
    );
    if pose.angle == 0. {
        let device = |x: Pixels| px((f32::from(x) * scale).round() / scale);
        bounds.origin = bounds.origin.map(device);
        bounds.size = bounds.size.map(device);
    }
    if let Some(y) = fit {
        let top = px((f32::from(y.start) * scale).ceil() / scale);
        let bottom = px((f32::from(y.end) * scale).floor() / scale);
        bounds.size.height = bounds.size.height.min((bottom - top).max(px(0.)));
        bounds.origin.y = bounds.top().min(bottom - bounds.size.height).max(top);
    }
    bounds
}

// Glass has rectangles and round panels. Slice a tilted capsule across
// its actual axis at device-pixel intervals, including both circular caps.
fn capsule_coverage(
    a: Point<Pixels>,
    b: Point<Pixels>,
    radius: Pixels,
    mask: Bounds<Pixels>,
    scale: f32,
    mut record: impl FnMut(Bounds<Pixels>),
) {
    let top = (a.y - radius).max(mask.top());
    let bottom = (b.y + radius).min(mask.bottom());
    let count = (f32::from(bottom - top) * scale).ceil().clamp(0., 64.) as usize;
    let slope = (b.x - a.x) / (b.y - a.y);
    for i in 0..count {
        let edge = |i| top + (bottom - top) * (i as f32 / count as f32);
        let y = (edge(i) + edge(i + 1)) * 0.5;
        let side = |sign: f32| {
            let dy = radius * (sign * slope / slope.hypot(1.));
            let at = (y + dy).clamp(a.y, b.y);
            let x = a.x + (at - a.y) * slope;
            x + px(sign
                * (f32::from(radius).powi(2) - f32::from(y - at).powi(2))
                    .max(0.)
                    .sqrt())
        };
        let part = Bounds::from_corners(point(side(-1.), edge(i)), point(side(1.), edge(i + 1)))
            .intersect(&mask);
        if !part.is_empty() {
            record(part);
        }
    }
}

fn corner(arc: &Arc) -> [f32; 2] {
    [0, 1].map(|i| arc.start[i] + arc.end[i] - arc.center[i])
}

fn fit_rows(loops: &[Vec<Arc>], y: Range<f32>) -> Vec<Vec<Arc>> {
    loops
        .iter()
        .filter_map(|turns| {
            let left = turns
                .iter()
                .map(|arc| corner(arc)[0])
                .fold(f32::INFINITY, f32::min);
            let right = turns
                .iter()
                .map(|arc| corner(arc)[0])
                .fold(f32::NEG_INFINITY, f32::max);
            if right <= left || y.end <= y.start {
                return None;
            }
            let dx = 4_f32.min((right - left) * 0.5);
            let dy = 4_f32.min((y.end - y.start) * 0.5);
            let (t, b) = (y.start, y.end);
            Some(vec![
                Arc {
                    start: [left, t + dy],
                    end: [left + dx, t],
                    center: [left + dx, t + dy],
                    clockwise: true,
                },
                Arc {
                    start: [right - dx, t],
                    end: [right, t + dy],
                    center: [right - dx, t + dy],
                    clockwise: true,
                },
                Arc {
                    start: [right, b - dy],
                    end: [right - dx, b],
                    center: [right - dx, b - dy],
                    clockwise: true,
                },
                Arc {
                    start: [left + dx, b],
                    end: [left, b - dy],
                    center: [left + dx, b - dy],
                    clockwise: true,
                },
            ])
        })
        .collect()
}

fn inset(loops: &[Vec<Arc>]) -> Vec<Vec<Arc>> {
    loops
        .iter()
        .filter_map(|turns| {
            let mut inner = turns.clone();
            for arc in &mut inner {
                let sign = if arc.clockwise { 1. } else { -1. };
                for p in [&mut arc.start, &mut arc.end] {
                    for (value, center) in p.iter_mut().zip(arc.center) {
                        let distance = *value - center;
                        if distance != 0. {
                            *value = center + distance.signum() * (distance.abs() - sign).max(0.);
                        }
                    }
                }
            }
            (!inner.iter().all(|a| a.start == a.end)).then_some(inner)
        })
        .collect()
}

/// Opaque, so that glyphs keep the contrast they were chosen for.
fn highlight(p: Palette, active: bool) -> u32 {
    match (active, p.scheme) {
        (true, _) => p.selection,
        (false, ColorScheme::Light) => 0xe2e2e2,
        (false, ColorScheme::Dark) => 0x3a3a3a,
    }
}

fn outline(p: Palette) -> Option<u32> {
    (p.theme.borders == BorderPolicy::HighContrast).then_some(p.ink)
}

/// Place whole device pixels before GPUI rounds each edge by itself, which
/// would vary the width with the position at a fractional scale.
fn snapped(caret: Caret, origin: Point<Pixels>, scale: f32) -> Bounds<Pixels> {
    let device = |v: f32| (v * scale).round() / scale;
    Bounds::new(
        point(
            px(device(f32::from(origin.x) + caret.left)),
            px(device(f32::from(origin.y) + caret.top)),
        ),
        size(px(device(caret.width)), px(device(caret.height))),
    )
}

/// Move a caret inside the mask if its place is visible, by whole device pixels.
/// Half a device pixel allows for the rounding of that place.
fn within(caret: Bounds<Pixels>, x: Pixels, mask: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let near = px(0.5 / scale);
    let left = px((f32::from(mask.left()) * scale).ceil() / scale);
    let last = px((f32::from(mask.right()) * scale).floor() / scale) - caret.size.width;
    if x < mask.left() - near || x > mask.right() + near || last < left {
        return caret;
    }
    Bounds::new(
        point(caret.left().clamp(left, last), caret.top()),
        caret.size,
    )
}

fn trace(mut path: PathBuilder, loops: &[Vec<Arc>], origin: Point<Pixels>) -> PathBuilder {
    let at = |[x, y]: [f32; 2]| point(px(x), px(y));
    for turns in loops {
        for (i, arc) in turns.iter().enumerate() {
            if i == 0 {
                path.move_to(at(arc.start));
            } else {
                path.line_to(at(arc.start));
            }
            let radii = [0, 1].map(|axis| (arc.end[axis] - arc.start[axis]).abs());
            if radii.contains(&0.) {
                path.line_to(at(arc.end));
            } else {
                path.arc_to(at(radii), px(0.), false, arc.clockwise, at(arc.end));
            }
        }
        path.close();
    }
    path.translate(origin);
    path
}

/// The painted outline as rectangles in row order, clipped to the mask. Glass
/// samples these in cells wider than the difference at a rounded corner. An equal
/// span in the next row extends its rectangle, to stay within glass's budget.
/// The rectangles never overlap, so this cannot change what is on top.
fn coverage(
    loops: &[Vec<Arc>],
    rows: impl Iterator<Item = Row>,
    mask: Bounds<Pixels>,
) -> Vec<Bounds<Pixels>> {
    let rows: Vec<_> = rows.map(|row| row.top..row.bottom).collect();
    bands(loops, &rows, mask)
}

// Withdrawal can outlive the rows it covered. Reconstruct the horizontal
// bands from the previous outline, without looking up deleted rows.
fn outline_coverage(loops: &[Vec<Arc>], mask: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let mut edges: Vec<_> = loops.iter().flatten().map(|arc| corner(arc)[1]).collect();
    edges.sort_unstable_by(f32::total_cmp);
    edges.dedup_by(|a, b| (*a - *b).abs() < 0.001);
    let rows: Vec<_> = edges.windows(2).map(|pair| pair[0]..pair[1]).collect();
    bands(loops, &rows, mask)
}

fn bands(loops: &[Vec<Arc>], rows: &[Range<f32>], mask: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let middle = |row: &Range<f32>| (row.start + row.end) * 0.5;
    // Undo the rounding: opposite the center of each arc is its square corner.
    let mut sides = Vec::new();
    for turns in loops {
        for (i, arc) in turns.iter().enumerate() {
            let [x, y] = corner(arc);
            let [u, v] = corner(&turns[(i + 1) % turns.len()]);
            if (v - y).abs() <= (u - x).abs() {
                continue;
            }
            let (top, bottom) = (y.min(v), y.max(v));
            let first = rows.partition_point(|row| middle(row) <= top);
            for (i, row) in rows.iter().enumerate().skip(first) {
                if middle(row) >= bottom {
                    break;
                }
                sides.push((i, x, top.max(row.start), bottom.min(row.end)));
            }
        }
    }
    sides.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut areas: Vec<Bounds<Pixels>> = Vec::new();
    // Rectangles that end in the previous and in the current row, by position.
    let mut above = Vec::new();
    let mut here = Vec::new();
    let mut current = None;
    let mut next = 0;
    for &[(row, left, top, bottom), (_, right, ..)] in sides.as_chunks::<2>().0 {
        if current != Some(row) {
            above = std::mem::take(&mut here);
            current = Some(row);
            next = 0;
        }
        let area = Bounds::from_corners(point(px(left), px(top)), point(px(right), px(bottom)))
            .intersect(&mask);
        if area.is_empty() {
            continue;
        }
        while above
            .get(next)
            .is_some_and(|&i: &usize| areas[i].left() < area.left())
        {
            next += 1;
        }
        let same = above.get(next).copied().filter(|&i| {
            let above = areas[i];
            above.left() == area.left()
                && above.right() == area.right()
                && above.bottom() == area.top()
        });
        if let Some(i) = same {
            areas[i] = Bounds::from_corners(areas[i].origin, area.bottom_right());
            here.push(i);
        } else {
            here.push(areas.len());
            areas.push(area);
        }
    }
    areas
}
