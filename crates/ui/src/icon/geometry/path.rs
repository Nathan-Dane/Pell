//! Outlines built from straight lines, circular arcs and rounded corners.
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::icon) struct Point {
    pub x: f32,
    pub y: f32,
}

/// One step of an outline, in logical pixels from the icon's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::icon) enum Step {
    Move(Point),
    Line(Point),
    /// Part of a circle, or of an oval with one radius across and one down. It
    /// takes the longer way around if `large`.
    Arc {
        radii: Point,
        large: bool,
        clockwise: bool,
        to: Point,
    },
    Curve {
        control: Point,
        to: Point,
    },
    Close,
}

/// A corner of a line or polygon, and how far it is rounded.
#[derive(Clone, Copy)]
pub(super) struct Corner {
    x: f32,
    y: f32,
    radius: f32,
}

pub(super) const fn at(x: f32, y: f32) -> Corner {
    round(x, y, 0.)
}

pub(super) const fn round(x: f32, y: f32, radius: f32) -> Corner {
    Corner { x, y, radius }
}

fn unit(from: Corner, to: Corner) -> (f32, f32) {
    let (x, y) = (to.x - from.x, to.y - from.y);
    let length = x.hypot(y);
    (x / length, y / length)
}

#[derive(Default)]
pub(super) struct Path(Vec<Step>);

impl Path {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn finish(self) -> Vec<Step> {
        self.0
    }

    pub fn start(mut self, x: f32, y: f32) -> Self {
        self.0.push(Step::Move(Point { x, y }));
        self
    }

    pub fn to(mut self, x: f32, y: f32) -> Self {
        self.0.push(Step::Line(Point { x, y }));
        self
    }

    pub fn arc(mut self, radius: f32, large: bool, clockwise: bool, x: f32, y: f32) -> Self {
        self.0.push(Step::Arc {
            radii: Point {
                x: radius,
                y: radius,
            },
            large,
            clockwise,
            to: Point { x, y },
        });
        self
    }

    /// The shorter way along an oval, with its radius across and its radius down.
    pub fn oval(mut self, radii: (f32, f32), clockwise: bool, x: f32, y: f32) -> Self {
        let (across, down) = radii;
        self.0.push(Step::Arc {
            radii: Point { x: across, y: down },
            large: false,
            clockwise,
            to: Point { x, y },
        });
        self
    }

    pub fn curve(mut self, control: (f32, f32), x: f32, y: f32) -> Self {
        let (cx, cy) = control;
        self.0.push(Step::Curve {
            control: Point { x: cx, y: cy },
            to: Point { x, y },
        });
        self
    }

    pub fn close(mut self) -> Self {
        self.0.push(Step::Close);
        self
    }

    pub fn line(self, x: f32, y: f32, to_x: f32, to_y: f32) -> Self {
        self.start(x, y).to(to_x, to_y)
    }

    /// Lines through these corners. The two ends are never rounded.
    pub fn open(self, corners: &[Corner]) -> Self {
        self.corners(corners, false)
    }

    pub fn polygon(self, corners: &[Corner]) -> Self {
        self.corners(corners, true).close()
    }

    fn corners(mut self, corners: &[Corner], closed: bool) -> Self {
        let count = corners.len();
        for (index, &corner) in corners.iter().enumerate() {
            let Corner { x, y, radius } = corner;
            let inside = closed || (index > 0 && index + 1 < count);
            let rounded = radius > 0. && inside;
            let (enter, leave, clockwise) = if rounded {
                let before = unit(corner, corners[(index + count - 1) % count]);
                let after = unit(corner, corners[(index + 1) % count]);
                let turn = (before.0 * after.0 + before.1 * after.1).clamp(-1., 1.);
                let cut = radius / (turn.acos() / 2.).tan();
                (
                    (x + before.0 * cut, y + before.1 * cut),
                    (x + after.0 * cut, y + after.1 * cut),
                    before.0 * after.1 - before.1 * after.0 < 0.,
                )
            } else {
                ((x, y), (x, y), false)
            };
            self = if index == 0 {
                self.start(enter.0, enter.1)
            } else {
                self.to(enter.0, enter.1)
            };
            if rounded {
                self = self.arc(radius, false, clockwise, leave.0, leave.1);
            }
        }
        self
    }

    pub fn ring(self, x: f32, y: f32, radius: f32) -> Self {
        self.start(x - radius, y)
            .arc(radius, true, true, x + radius, y)
            .arc(radius, true, true, x - radius, y)
            .close()
    }

    /// Part of a circle, clockwise between two angles in degrees.
    pub fn sweep(self, center: f32, radius: f32, from: f32, to: f32) -> Self {
        let on = |angle: f32| {
            let angle = angle * PI / 180.;
            (center + radius * angle.cos(), center + radius * angle.sin())
        };
        let (start, end) = (on(from), on(to));
        self.start(start.0, start.1)
            .arc(radius, to - from > 180., true, end.0, end.1)
    }

    /// A line that ends in an arrowhead, whose sides reach back this far.
    pub fn arrow(self, x: f32, y: f32, to_x: f32, to_y: f32, head: f32) -> Self {
        let (dx, dy) = unit(at(x, y), at(to_x, to_y));
        let (dx, dy) = (dx * head, dy * head);
        self.line(x, y, to_x, to_y).open(&[
            at(to_x - dx - dy, to_y - dy + dx),
            at(to_x, to_y),
            at(to_x - dx + dy, to_y - dy - dx),
        ])
    }
}
