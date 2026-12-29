//! Observe table paint in order. A moving row retains its independent band.
//! Coordinates follow the current neighbour offsets, including during landing.
use super::super::motion::Lift;
use super::{Cells, Layout, Palette, Viewport, clips};
use crate::surfaces::Layer;
use gpui::{Bounds, Canvas, PaintQuad, Pixels, Styled, Window, canvas, point, px};
use pell_design::appearance::Color;

pub(in crate::content::table) fn missing(base: &Layer) -> Canvas<()> {
    let base = base.clone();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let bounds = Layer::cover(bounds, window.scale_factor());
            base.mark_device(window, bounds, |source| source.missing(bounds));
        },
    )
    .absolute()
    .inset_0()
}

pub(in crate::content::table) fn rounded_fill(
    base: &Layer,
    rgb: u32,
    alpha: f32,
    radius: f32,
) -> Canvas<()> {
    let base = base.clone();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let bounds = snapped(window, bounds);
            base.mark_device(window, bounds, |source| {
                source.rounded(bounds, radius, Color { rgb, alpha })
            });
        },
    )
    .absolute()
    .inset_0()
}

fn snapped(window: &Window, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(
        window.pixel_snap_point(bounds.origin),
        window.pixel_snap_point(bounds.bottom_right()),
    )
}

pub(super) fn ink(rgba: gpui::Rgba) -> Color {
    Color {
        rgb: u32::from(rgba) >> 8,
        alpha: rgba.a,
    }
}

pub(super) fn quad(base: &Layer, window: &Window, q: &PaintQuad) {
    if !base.enabled() {
        return;
    }
    let b = snapped(window, q.bounds);
    base.mark_device(window, b, |source| {
        let Some(fill) = q.background.as_solid() else {
            source.missing(b);
            return;
        };
        let edges = q.border_widths;
        // Reject the whole border before corners subdivide the clip.
        if edges != gpui::Edges::default() && q.corner_radii != gpui::Corners::default() {
            source.missing(b);
            return;
        }
        if fill.a > 0. {
            source.corners(b, q.corner_radii, ink(fill.to_rgb()));
        }
        if edges != gpui::Edges::default() {
            let stroke = |w: Pixels| {
                if w == px(0.) {
                    w
                } else {
                    window.pixel_snap(w).max(px(1. / window.scale_factor()))
                }
            };
            let (l, r, t, d) = (b.left(), b.right(), b.top(), b.bottom());
            let top = t + stroke(edges.top);
            let bottom = d - stroke(edges.bottom);
            let color = ink(q.border_color.to_rgb());
            for (x, y, right, end) in [
                (l, t, r, top),
                (l, bottom, r, d),
                (l, top, l + stroke(edges.left), bottom),
                (r - stroke(edges.right), top, r, bottom),
            ] {
                if right > x && end > y {
                    source.rect(
                        Bounds::from_corners(point(x, y), point(right, end)),
                        color.rgb,
                        color.alpha,
                    );
                }
            }
        }
    });
}

struct Label {
    x: f32,
    y: f32,
    width: f32,
    text: gpui::SharedString,
}

pub(super) struct Backdrop {
    layer: Layer,
    top: f32,
    height: f32,
    zoom: f32,
    labels: Vec<Label>,
    rules: Vec<(f32, f32, f32)>,
    complete: bool,
}

impl Backdrop {
    pub(super) fn new(layer: &Layer, layout: &Layout<'_>, lift: Lift) -> Option<Self> {
        layer.enabled().then(|| Self {
            layer: layer.clone(),
            top: lift.top,
            height: layout.row_height(),
            zoom: layout.zoom(),
            labels: Vec::new(),
            rules: Vec::new(),
            complete: true,
        })
    }

    pub(super) fn record(
        &mut self,
        layout: &Layout<'_>,
        view: Viewport,
        windows: &[Cells; 2],
        row: usize,
        y: f32,
    ) {
        if !self.complete || (self.top - y).abs() > self.height + 32. {
            return;
        }
        let pad = if view.compact { 7. } else { 10. } * self.zoom;
        let start = layout.gutter().end;
        let mut end = start;
        for (cells, clip) in windows.iter().zip(clips(layout, view.width)) {
            for i in cells.columns.clone() {
                let Some(span) = layout.column(i) else {
                    continue;
                };
                end = span.end.min(clip.end);
                let x = span.start + pad;
                let width = end - x - pad;
                if width <= 0. || x < clip.start {
                    continue;
                }
                let Some(cell) = cells.cell(row, i) else {
                    continue;
                };
                if cell.preview().is_empty() {
                    continue;
                }
                if self.labels.len() >= 128 {
                    self.complete = false;
                    return;
                }
                self.labels.push(Label {
                    x,
                    y,
                    width,
                    text: cell.preview().to_owned().into(),
                });
            }
        }
        if end > start {
            self.rules.push((start, y + self.height - 1., end));
        }
    }

    pub(super) fn finish(self, p: Palette) -> Canvas<()> {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if !self.complete {
                    return;
                }
                let Some(mut source) = self.layer.record(bounds, window.scale_factor()) else {
                    return;
                };
                let at = |x, y| bounds.origin + point(px(x), px(y));
                for (start, y, end) in self.rules {
                    source.rect(
                        gpui::Bounds::from_corners(at(start, y), at(end, y + 1.)),
                        p.line,
                        0.55,
                    );
                }
                let size = px(13. * self.zoom);
                for label in self.labels {
                    let shape = |text: gpui::SharedString| {
                        let run = window.text_style().to_run(text.len());
                        window.text_system().layout_line(text, size, &[run], None)
                    };
                    let mut line = shape(label.text.clone());
                    if let Some(i) = line.index_for_x(px(label.width)) {
                        let Some(prefix) = label.text.get(..i) else {
                            return;
                        };
                        line = shape(prefix.to_owned().into());
                    }
                    source.line(at(label.x, label.y), px(self.height - 1.), &line, p.ink);
                }
                self.layer.publish(source);
            },
        )
        .absolute()
        .inset_0()
    }
}
