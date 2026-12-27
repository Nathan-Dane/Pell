use super::*;
use pell_design::table::{
    DragPreview,
    motion::{Elevation, Gutter, GutterMotion, Neighbour, RowTop, Sway, Time},
};
use std::{collections::BTreeMap, time::Instant};

pub(super) struct Landing {
    pub row: usize,
    top: RowTop,
    elevation: Elevation,
    lag: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Lift {
    pub source: usize,
    pub destination: usize,
    pub top: f32,
    pub level: f32,
    pub lag: f32,
}

#[derive(Default)]
pub(crate) struct Motion {
    pub pointer: Option<(f32, f32)>,
    pub held: Option<usize>,
    pub preview: Option<DragPreview>,
    pub reduced: bool,
    pub scrolling: bool,
    /// Supplied by the order owner for the current projection before render.
    pub sort_stale: bool,
    rows: BTreeMap<usize, (GutterMotion, Neighbour)>,
    slot: Option<RowTop>,
    pickup: Option<f32>,
    sway: Sway,
    lag: f32,
    painted_top: Option<f32>,
    elevation: Elevation,
    pub(super) glass: crate::surfaces::Local,
    pub(super) landing: Option<Landing>,
}

pub(super) struct Drawing {
    pub rows: Vec<Row>,
    pub hover: Option<Hit>,
    pub sort_stale: bool,
    pub slot: Option<f32>,
    pub lift: Option<Lift>,
    pub animate: bool,
}

impl Drawing {
    pub(super) fn displaced(&self) -> bool {
        self.lift.is_some() || self.rows.iter().any(|row| row.offset != 0.)
    }
}

pub(super) struct Row {
    pub grip: Option<f32>,
    pub offset: f32,
    pub movable: bool,
}

fn hover(layout: &Layout<'_>, width: f32, point: Option<(f32, f32)>) -> Option<Hit> {
    let (x, y) = point?;
    if !(0.0..width).contains(&x) {
        return None;
    }
    layout.hit(x, y)
}

impl Motion {
    /// A pending scroll already schedules paint. Keep the latest point for
    /// that frame even when the previous layout no longer applies.
    pub(super) fn update_pointer(
        &mut self,
        layout: Option<&Layout<'_>>,
        width: f32,
        point: Option<(f32, f32)>,
    ) -> bool {
        let previous = std::mem::replace(&mut self.pointer, point);
        layout.is_some_and(|layout| hover(layout, width, previous) != hover(layout, width, point))
    }

    pub fn reset(&mut self) {
        *self = Self {
            pointer: self.pointer,
            reduced: self.reduced,
            ..Default::default()
        };
    }

    pub fn land(&mut self, moved: bool) {
        self.held = None;
        self.slot = None;
        if let Some(preview) = self.preview.take() {
            let row = if moved {
                self.rows.clear();
                preview.movement.to
            } else {
                preview.movement.from
            };
            self.pickup = None;
            self.elevation.release();
            self.sway = Sway::default();
            self.landing = Some(Landing {
                row,
                lag: self.lag,
                top: RowTop::landing(self.painted_top.take().unwrap_or(preview.top)),
                elevation: std::mem::take(&mut self.elevation),
            });
        }
    }

    pub(super) fn sample(&mut self, layout: &Layout<'_>, view: Viewport, locked: bool) -> Drawing {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        let time = if self.reduced {
            Time::Instant
        } else {
            Time::At(START.elapsed())
        };
        self.sample_at(layout, view, locked, time)
    }

    pub(super) fn sample_at(
        &mut self,
        layout: &Layout<'_>,
        view: Viewport,
        locked: bool,
        time: Time,
    ) -> Drawing {
        let mut animate = false;
        let mut slot = None;
        let mut lift = None;
        if let Some(preview) = self.preview {
            let m = preview.movement;
            let level = self.elevation.lift(time);
            animate |= level < 1.;
            // Ease out the initial drag threshold without lagging subsequent moves.
            let pickup = self.pickup.get_or_insert_with(|| {
                layout
                    .row(m.from)
                    .map_or(0., |r| (r.start - preview.top).clamp(-3., 3.))
            });
            let top = preview.top + *pickup * (1. - level);
            self.painted_top = Some(top);
            let sway = self.sway.update(preview.top, time);
            animate |= sway.needs_frame;
            self.lag = sway.pixels;
            lift = Some(Lift {
                source: m.from,
                destination: m.to,
                lag: self.lag * level,
                top,
                level,
            });
            if let Some(span) = layout.row(m.to) {
                let top = self
                    .slot
                    .get_or_insert_with(|| RowTop::slot(span.start))
                    .update(span.start, time);
                slot = Some(top.pixels);
                animate |= top.needs_frame;
            }
        } else if let Some(landing) = &mut self.landing {
            if let Some(span) = layout.row(landing.row) {
                let top = landing.top.update(span.start, time);
                let level = landing.elevation.settle(time);
                if top.needs_frame || level > 0. {
                    lift = Some(Lift {
                        source: landing.row,
                        destination: landing.row,
                        lag: landing.lag * level,
                        top: top.pixels,
                        level,
                    });
                    slot = Some(span.start);
                    animate = true;
                }
            }
            if lift.is_none() {
                self.landing = None;
            }
        }
        let movable = !locked && view.records > usize::from(view.header) + 1;
        let hover = if self.scrolling || self.held.is_some() || lift.is_some() {
            None
        } else {
            hover(layout, view.width, self.pointer)
        };
        let visible = layout.rows();
        self.rows.retain(|i, _| visible.contains(i));
        let rows = visible
            .map(|i| {
                let target = if !movable || lift.is_some() {
                    Gutter::Number
                } else if self.held == Some(i) || hover == Some(Hit::Grip(i)) {
                    Gutter::Grip
                } else if hover.and_then(Hit::row) == Some(i) {
                    Gutter::RowHover
                } else {
                    Gutter::Number
                };
                let (gutter, neighbour) = self.rows.entry(i).or_default();
                let opacity = gutter.update(target, time);
                let shift = neighbour.offset(
                    i,
                    self.preview.map(|p| p.movement),
                    layout.row_height(),
                    time,
                );
                animate |= opacity.needs_frame || shift.needs_frame;
                Row {
                    grip: (opacity.grip > 0.).then_some(opacity.grip),
                    offset: shift.pixels,
                    movable,
                }
            })
            .collect();
        Drawing {
            hover,
            sort_stale: self.sort_stale,
            rows,
            slot,
            lift,
            animate,
        }
    }
}
