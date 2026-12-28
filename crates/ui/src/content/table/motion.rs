use super::*;
use pell_design::table::{
    DragPreview,
    motion::{Gutter, GutterMotion, Neighbour, Opacity, RowTop, Time},
};
use std::{collections::BTreeMap, time::Instant};

pub(super) type Landing = (usize, RowTop);

#[derive(Default)]
pub(crate) struct Motion {
    pub pointer: Option<(f32, f32)>,
    pub held: Option<usize>,
    pub preview: Option<DragPreview>,
    pub reduced: bool,
    pub scrolling: bool,
    rows: BTreeMap<usize, (GutterMotion, Neighbour)>,
    slot: Option<RowTop>,
    pub(super) landing: Option<Landing>,
}

pub(super) struct Drawing {
    pub rows: Vec<Row>,
    pub slot: Option<f32>,
    // Source record, displayed place and viewport top.
    pub lift: Option<(usize, usize, f32)>,
    pub animate: bool,
}

impl Drawing {
    pub(super) fn displaced(&self) -> bool {
        self.lift.is_some() || self.rows.iter().any(|row| row.offset != 0.)
    }
}

pub(super) struct Row {
    pub opacity: Opacity,
    pub offset: f32,
    pub hot: bool,
    pub movable: bool,
}

fn hover(layout: &Layout<'_>, width: f32, point: Option<(f32, f32)>) -> Option<(usize, bool)> {
    let (x, y) = point?;
    if !(0.0..width).contains(&x) {
        return None;
    }
    Some((layout.hover(y)?, layout.gutter().contains(&x)))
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
            self.landing = Some((row, RowTop::landing(preview.top)));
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
            lift = Some((m.from, m.to, preview.top));
            if let Some(span) = layout.row(m.to) {
                let top = self
                    .slot
                    .get_or_insert_with(|| RowTop::slot(span.start))
                    .update(span.start, time);
                slot = Some(top.pixels);
                animate |= top.needs_frame;
            }
        } else if let Some((row, landing)) = &mut self.landing {
            if let Some(span) = layout.row(*row) {
                let top = landing.update(span.start, time);
                if top.needs_frame {
                    lift = Some((*row, *row, top.pixels));
                    animate = true;
                }
            }
            if lift.is_none() {
                self.landing = None;
            }
        }
        let movable = !locked && view.records > usize::from(view.header) + 1;
        let hover = hover(layout, view.width, self.pointer);
        let visible = layout.rows();
        self.rows.retain(|i, _| visible.contains(i));
        let rows = visible
            .map(|i| {
                let hot = lift.is_none() && hover.is_some_and(|(row, _)| row == i);
                let target = if !movable || lift.is_some() {
                    Gutter::Number
                } else if self.held == Some(i) || hover == Some((i, true)) {
                    Gutter::Grip
                } else if hot {
                    Gutter::RowHover
                } else {
                    Gutter::Number
                };
                let (gutter, neighbour) = self.rows.entry(i).or_default();
                let opacity = gutter.update(target, if movable { time } else { Time::Instant });
                let shift = neighbour.offset(
                    i,
                    self.preview.map(|p| p.movement),
                    layout.row_height(),
                    time,
                );
                animate |= opacity.needs_frame || shift.needs_frame;
                Row {
                    opacity,
                    offset: shift.pixels,
                    hot,
                    movable,
                }
            })
            .collect();
        Drawing {
            rows,
            slot,
            lift,
            animate,
        }
    }
}
