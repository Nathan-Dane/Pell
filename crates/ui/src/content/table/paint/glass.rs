//! Supply the shared local blur with only the band behind a moving row.
//! Coordinates follow the current neighbour offsets, including during landing.
use super::super::motion::Lift;
use super::{Cells, Layout, Palette, Viewport, clips};
use crate::surfaces::Layer;
use gpui::{Canvas, Styled, canvas, point, px};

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
