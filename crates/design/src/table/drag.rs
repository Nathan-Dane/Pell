use super::{BOTTOM_CLEARANCE, Hit, Layout, Scroll, Viewport};
use std::time::Duration;

const ARM_DISTANCE: f32 = 8.;

/// Projected indices. The destination is the final index after removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowMove {
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragPreview {
    pub movement: RowMove,
    pub top: f32,
    /// Use this scroll for painting and the next update.
    pub scroll: Scroll,
}

/// One primary pointer. The caller routes matching events and checks the
/// captured identity, projection and move permission on every sample.
#[derive(Default)]
pub struct RowDrag {
    capture: Option<Capture>,
}

struct Capture {
    view: Viewport,
    height: f32,
    fit: Option<super::Fit>,
    from: usize,
    start: f32,
    start_top: f32,
    lifted: bool,
    armed: bool,
}

impl RowDrag {
    /// Returns the pressed display row, even before a lift.
    pub fn press(
        &mut self,
        layout: &Layout<'_>,
        x: f32,
        y: f32,
        primary: bool,
        allowed: impl FnOnce(usize) -> bool,
    ) -> Option<usize> {
        if !primary || self.capture.is_some() {
            return None;
        }
        let Hit::Grip(from) = layout.hit(x, y)? else {
            return None;
        };
        if !allowed(from) {
            return None;
        }
        self.capture = Some(Capture {
            view: layout.view,
            height: layout.row_height,
            fit: layout.fit,
            from,
            start: y,
            start_top: layout.row(from)?.start,
            lifted: false,
            armed: layout.edge_distance(y) == 0.,
        });
        Some(from)
    }

    pub fn captured(&self) -> Option<usize> {
        self.capture.as_ref().map(|c| c.from)
    }

    /// Call on Escape, focus or capture loss, resize and view changes.
    pub fn cancel(&mut self) {
        self.capture = None;
    }

    /// Sample vertical motion or tick a stationary pointer. Count each
    /// elapsed interval once. A held click has no preview until lift.
    pub fn update(
        &mut self,
        layout: &Layout<'_>,
        y: f32,
        primary_down: bool,
        elapsed: Duration,
        allowed: impl FnOnce(usize) -> bool,
    ) -> Option<DragPreview> {
        let mut c = self.capture.take()?;
        if !primary_down || !c.valid(layout, y, allowed) {
            return None;
        }
        let over = layout.edge_distance(y);
        let travel = y - c.start;
        c.armed |= over == 0.
            || over.signum() != layout.edge_distance(c.start).signum()
            || travel * over.signum() >= ARM_DISTANCE;
        c.lifted |= travel.abs() > 3.;
        let preview = if c.lifted {
            if c.armed && over != 0. {
                let speed = (120. + over.abs() * 12.).min(840.);
                let scroll = layout.shift_rows(over.signum() * speed * elapsed.as_secs_f32());
                let next = layout.columns.layout(layout.view, scroll);
                Some(c.preview(&next, y)?)
            } else {
                Some(c.preview(layout, y)?)
            }
        } else {
            None
        };
        self.capture = Some(c);
        preview
    }

    /// Window containment is independent of the gutter and table bounds.
    /// Consume the capture even when the drop is rejected.
    pub fn release(
        &mut self,
        layout: &Layout<'_>,
        y: f32,
        inside_window: bool,
        allowed: impl FnOnce(usize) -> bool,
    ) -> Option<RowMove> {
        let c = self.capture.take()?;
        if !inside_window || !c.lifted || !c.valid(layout, y, allowed) {
            return None;
        }
        let movement = c.preview(layout, y)?.movement;
        (movement.from != movement.to).then_some(movement)
    }
}

impl Capture {
    fn valid(&self, layout: &Layout<'_>, y: f32, allowed: impl FnOnce(usize) -> bool) -> bool {
        y.is_finite()
            && self.view == layout.view
            && self.height == layout.row_height
            && self.fit == layout.fit
            && allowed(self.from)
    }

    fn preview(&self, layout: &Layout<'_>, y: f32) -> Option<DragPreview> {
        // Allow initial travel around a clipped grab. Once the sheet moves,
        // extend the bounds only as far as the source slot is still visible.
        let (mut min, mut max) = layout.lift_bounds();
        if let Some(row) = layout.row(self.from) {
            if row.start == self.start_top {
                min = min.min(row.start - ARM_DISTANCE);
                max = max.max(row.start + ARM_DISTANCE);
            } else {
                min = min.min(row.start.max(self.start_top));
                max = max.max(row.start.min(self.start_top));
            }
        }
        let (top, to) = layout.lift(y, self.start - self.start_top, (min, max))?;
        Some(DragPreview {
            movement: RowMove {
                from: self.from,
                to,
            },
            top,
            scroll: layout.scroll(),
        })
    }
}

impl Layout<'_> {
    fn edge_distance(&self, y: f32) -> f32 {
        if self.is_fitted() {
            return 0.;
        }
        let upper = self.body_top() + self.row_height * 0.8;
        if y < upper {
            y - upper
        } else {
            (y - (self.view.height - BOTTOM_CLEARANCE)).max(0.)
        }
    }

    // Layout normalizes positive offsets. For upward motion first borrow
    // whole rows, preserving precision even at distant record indices.
    fn shift_rows(&self, delta: f32) -> Scroll {
        let mut scroll = self.scroll();
        scroll.offset += delta;
        if scroll.offset < 0. {
            let rows = (-scroll.offset / self.row_height).ceil() as usize;
            if rows > scroll.record - usize::from(self.view.header) {
                scroll.record = usize::from(self.view.header);
                scroll.offset = 0.;
            } else {
                scroll.record -= rows;
                scroll.offset += rows as f32 * self.row_height;
            }
        }
        scroll
    }
}
