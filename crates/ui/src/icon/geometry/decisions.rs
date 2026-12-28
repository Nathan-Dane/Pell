//! Places in the window, decisions and status.
use super::{
    Drawing, Grid,
    path::{Corner, Path, at, round},
};
use std::f32::consts::PI;

pub(super) fn actions(g: &Grid) -> Drawing {
    let (a, b, w) = (g.a, g.b, g.w);
    let side = (g.s - 2. - 1.9 * g.u) / 2. - w;
    let corner = 1.15 * g.u;
    let mut path = Path::new();
    for x in [a, b - side] {
        for y in [a, b - side] {
            path = path.polygon(&[
                round(x, y, corner),
                round(x + side, y, corner),
                round(x + side, y + side, corner),
                round(x, y + side, corner),
            ]);
        }
    }
    Drawing::lines(g, path)
}

pub(super) fn tabs(g: &Grid) -> Drawing {
    let (a, b, u, r) = (g.a, g.b, g.u, g.r);
    let step = g.w + 1.35 * u;
    let top = a + 2. * step;
    let path = Path::new()
        .line(a + 3. * u, a, b - 3. * u, a)
        .line(a + 1.4 * u, a + step, b - 1.4 * u, a + step)
        .polygon(&[
            round(a, top, r),
            round(b, top, r),
            round(b, b, r),
            round(a, b, r),
        ]);
    Drawing::lines(g, path)
}

/// A circle that fills the square.
fn circle(g: &Grid) -> Drawing {
    Drawing::lines(g, Path::new().ring(g.c, g.c, g.c - g.a))
}

pub(super) fn recent(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    let hands = Path::new().open(&[
        at(c, c - 3. * u),
        at(c, c + 0.1 * u),
        at(c + 2.2 * u, c + 1.4 * u),
    ]);
    circle(g).with_inner(g.w * 0.95, hands)
}

pub(super) fn back(g: &Grid) -> Drawing {
    Drawing::lines(g, Path::new().arrow(g.b, g.c, g.a, g.c, 4.2 * g.u))
}

pub(super) fn more(g: &Grid) -> Drawing {
    let (c, radius, apart) = (g.c, g.w * 0.76, 5. * g.u);
    let dots = Path::new()
        .ring(c - apart, c, radius)
        .ring(c, c, radius)
        .ring(c + apart, c, radius);
    Drawing::shapes(dots)
}

/// A pin, its cap this wide, its collar at `y` and `half` as wide as that.
fn pin_shape(g: &Grid, x: f32, scale: f32, y: f32, half: f32) -> Path {
    let (a, u, w) = (g.a, g.u, g.w);
    let (cap, neck) = (2.9 * u * scale, 1.95 * u * scale);
    let shoulder = y - 3.3 * u * scale;
    Path::new()
        .line(x - cap, a, x + cap, a)
        .open(&[
            at(x - neck, a + 0.3 * w),
            round(x - neck, shoulder, 0.9 * u),
            round(x - half, y, 0.7 * u),
            round(x + half, y, 0.7 * u),
            round(x + neck, shoulder, 0.9 * u),
            at(x + neck, a + 0.3 * w),
        ])
        .line(x, y + 0.3 * w, x, g.b)
}

pub(super) fn pin(g: &Grid) -> Drawing {
    Drawing::lines(g, pin_shape(g, g.c, 1.12, g.c + 1.9 * g.u, 4.9 * g.u))
}

pub(super) fn unpin(g: &Grid) -> Drawing {
    let (b, u) = (g.b, g.u);
    let reach = 1.7 * u;
    let x = g.s - 1. - g.w / 2. - reach;
    let path = pin_shape(g, 6.1 * u, 1., g.c + 0.1 * u, 4. * u)
        .line(x - reach, b - 2. * reach, x + reach, b)
        .line(x + reach, b - 2. * reach, x - reach, b);
    Drawing::lines(g, path)
}

pub(super) fn light(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    let (inner, outer) = (c - g.a - 0.55 * u, c - g.a);
    let mut path = Path::new().ring(c, c, 2.55 * u - 0.05 * g.w);
    for ray in 0..8_u8 {
        let angle = f32::from(ray) * PI / 4.;
        let (x, y) = (angle.cos(), angle.sin());
        path = path.line(c + inner * x, c + inner * y, c + outer * x, c + outer * y);
    }
    Drawing::lines(g, path)
}

/// A crescent. Its outer edge is fixed, and the inner one sets how full it is.
pub(super) fn dark(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    let outer = c - g.a;
    let horn = 54. * PI / 180.;
    let body = (1.4414 * (outer - 0.1 * u) + g.w + 1.7 * u) / 2.;
    let half = outer * horn.sin();
    let depth = outer * horn.cos() + outer - body;
    let inner = (half * half + depth * depth) / (2. * depth);
    let on = |angle: f32| {
        let angle = angle - PI / 4.;
        (c + outer * angle.cos(), c + outer * angle.sin())
    };
    let ((x, y), (to_x, to_y)) = (on(-horn), on(horn));
    let path = Path::new()
        .start(x, y)
        .arc(outer, true, false, to_x, to_y)
        .arc(inner, false, true, x, y)
        .close();
    Drawing::lines(g, path)
}

pub(super) fn home(g: &Grid) -> Drawing {
    let (a, b, c, u, r) = (g.a, g.b, g.c, g.u, g.r);
    let (eave, wall, top) = (c - 0.6 * u, 1.7 * u, c - 1.9 * u);
    let path = Path::new()
        .open(&[at(a, eave), round(c, a, 1.4 * u), at(b, eave)])
        .open(&[
            at(a + wall, top),
            round(a + wall, b, r),
            round(b - wall, b, r),
            at(b - wall, top),
        ]);
    Drawing::lines(g, path)
}

pub(super) fn space(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let half = 3.7 * u;
    let y = a + half + 0.3 * u;
    let below = 4.6 * u;
    let path = Path::new()
        .polygon(&[
            round(c, y - half, 0.9 * u),
            round(b, y, 0.7 * u),
            round(c, y + half, 0.9 * u),
            round(a, y, 0.7 * u),
        ])
        .open(&[
            at(a, y + below),
            round(c, y + half + below, 0.9 * u),
            at(b, y + below),
        ]);
    Drawing::lines(g, path)
}

pub(super) fn branch(g: &Grid) -> Drawing {
    let (a, b, u, w) = (g.a, g.b, g.u, g.w);
    let radius = (5.1 * u - w) / 2. + 0.1 * w;
    let x = 1. + 1.1 * u + w / 2. + radius;
    let side = g.s - x;
    let (top, bottom) = (a + radius, b - radius);
    let (tip, join) = (top + 0.6 * u, g.c + 1.2 * u);
    let path = Path::new()
        .ring(x, top, radius)
        .ring(x, bottom, radius)
        .ring(side, tip, radius)
        .line(x, top + radius, x, bottom - radius)
        .open(&[
            at(side, tip + radius),
            round(side, join, 2. * u),
            at(x, join),
        ]);
    Drawing::lines(g, path)
}

/// One edge of the cog: six flat teeth between two circles.
struct Teeth {
    outer: f32,
    valley: f32,
    /// Half a tooth's width at its face and at its foot.
    face: f32,
    foot: f32,
    face_corner: f32,
    foot_corner: f32,
}

impl Teeth {
    fn corners(&self, c: f32) -> Vec<Corner> {
        let base = (self.valley * self.valley - self.foot * self.foot).sqrt();
        let mut corners = Vec::with_capacity(24);
        for tooth in 0..6_u8 {
            let angle = (f32::from(tooth) + 0.5) * PI / 3.;
            let (sin, cos) = angle.sin_cos();
            let on = |out: f32, across: f32, corner: f32| {
                round(
                    c + out * cos - across * sin,
                    c + out * sin + across * cos,
                    corner,
                )
            };
            corners.extend([
                on(base, -self.foot, self.foot_corner),
                on(self.outer, -self.face, self.face_corner),
                on(self.outer, self.face, self.face_corner),
                on(base, self.foot, self.foot_corner),
            ]);
        }
        corners
    }
}

/// One closed cog, filled between two edges that run in opposite directions, so
/// its inside is open under either fill rule. The center ring never touches it.
pub(super) fn settings(g: &Grid) -> Drawing {
    let (c, u, w) = (g.c, g.u, g.w);
    let outer = c - 1.;
    let valley = outer - 1.5 * u;
    let inside = valley - w * 0.92;
    let ring = w * 0.84;
    let edge = Teeth {
        outer,
        valley,
        face: 1.85 * u,
        foot: 2.2 * u,
        face_corner: 0.9 * u,
        foot_corner: 1.2 * u,
    };
    let hole = Teeth {
        outer: outer - w,
        valley: inside,
        face: 0.6 * u,
        foot: 1.05 * u,
        face_corner: 0.4 * u,
        foot_corner: 1.2 * u,
    };
    let mut opening = hole.corners(c);
    opening.reverse();
    let cog = Path::new().polygon(&edge.corners(c)).polygon(&opening);
    Drawing::shapes(cog).with_inner(ring, Path::new().ring(c, c, inside - u - ring / 2.))
}

pub(super) fn permission(g: &Grid) -> Drawing {
    let (a, b, c, u, w) = (g.a, g.b, g.c, g.u, g.w);
    let left = 2. * u + w / 2.;
    let right = 2. * c - left;
    let low = b - 2.2 * u;
    let shield = Path::new()
        .start(c, a)
        .to(right, a + 2. * u)
        .to(right, c)
        .curve((right, low), c, b)
        .curve((left, low), left, c)
        .to(left, a + 2. * u)
        .close();
    let tick = Path::new().open(&[
        at(c - 2.1 * u, c + 0.1 * u),
        at(c - 0.55 * u, c + 1.6 * u),
        at(c + 2.1 * u, c - 1.5 * u),
    ]);
    Drawing::lines(g, shield).with_inner(w * 0.92, tick)
}

pub(super) fn trash(g: &Grid) -> Drawing {
    let (a, b, c, u, w, r) = (g.a, g.b, g.c, g.u, g.w, g.r);
    let lid = a + w + 1.3 * u;
    let handle = 2.9 * u;
    let (top, bottom) = (1.35 * u + 0.02 * w, 1.95 * u);
    let path = Path::new()
        .line(a, lid, b, lid)
        .open(&[
            at(c - handle, lid - 0.3 * w),
            round(c - handle, a, 1.3 * u),
            round(c + handle, a, 1.3 * u),
            at(c + handle, lid - 0.3 * w),
        ])
        .open(&[
            at(a + top, lid + 0.3 * w),
            round(a + bottom, b, r),
            round(b - bottom, b, r),
            at(b - top, lid + 0.3 * w),
        ]);
    Drawing::lines(g, path)
}

pub(super) fn leave(g: &Grid) -> Drawing {
    let (a, b, c, u, r) = (g.a, g.b, g.c, g.u, g.r);
    let door = c + 0.2 * u;
    let head = 3. * u;
    let path = Path::new()
        .open(&[at(door, a), round(a, a, r), round(a, b, r), at(door, b)])
        .line(c - 1.4 * u, c, b, c)
        .open(&[at(b - head, c - head), at(b, c), at(b - head, c + head)]);
    Drawing::lines(g, path)
}

pub(super) fn warning(g: &Grid) -> Drawing {
    let (a, b, c, u, w) = (g.a, g.b, g.c, g.u, g.w);
    let top = 1. + w / 2. - 1.15 * u;
    let bottom = g.s - 1.4 * u - w / 2.;
    let sign = Path::new().polygon(&[
        round(c, top, 1.5 * u),
        round(b + 1.35 * u, bottom, 1.7 * u),
        round(a - 1.35 * u, bottom, 1.7 * u),
    ]);
    let stem = Path::new().line(c, c - 1.6 * u, c, c + 0.05 * u);
    Drawing::lines(g, sign).with_inner(w * 0.92, stem).with_dot(
        c,
        c + 2.75 * u + 0.02 * w,
        w * 0.48,
    )
}

pub(super) fn info(g: &Grid) -> Drawing {
    let (c, u, w) = (g.c, g.u, g.w);
    let stem = Path::new().line(c, c + 0.35 * u, c, c + 2.7 * u);
    circle(g)
        .with_inner(w * 0.95, stem)
        .with_dot(c, c - 2.75 * u, w * 0.54)
}

pub(super) fn saved(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    let tick = Path::new().open(&[
        at(c - 2.6 * u, c + 0.35 * u),
        at(c - 0.75 * u, c + 2.1 * u),
        at(c + 2.6 * u, c - 1.75 * u),
    ]);
    circle(g).with_inner(g.w * 0.95, tick)
}

pub(super) fn compare(g: &Grid) -> Drawing {
    let (a, b, c) = (g.a, g.b, g.c);
    let (apart, head) = (3.35 * g.u, 2.6 * g.u);
    let path =
        Path::new()
            .arrow(a, c - apart, b, c - apart, head)
            .arrow(b, c + apart, a, c + apart, head);
    Drawing::lines(g, path)
}

/// Most of a circle that ends in an arrowhead, or its mirror image.
fn around(g: &Grid, mirrored: bool) -> Path {
    let (c, u) = (g.c, g.u);
    let radius = c - g.a - 0.1 * u;
    let head = 2.9 * u;
    let on = |degrees: f32| {
        let (sin, cos) = (degrees * PI / 180.).sin_cos();
        (radius * cos, radius * sin)
    };
    let side = |x: f32| if mirrored { g.s - x } else { x };
    let (start, end) = (on(27.), on(152.));
    let (x, y) = (c - start.0, c - start.1);
    Path::new()
        .start(side(x), y)
        .arc(radius, true, !mirrored, side(c + end.0), c + end.1)
        .open(&[at(side(x), y - head), at(side(x), y), at(side(x + head), y)])
}

pub(super) fn restore(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    let hands = Path::new().open(&[
        at(c + 0.5 * u, c - 1.9 * u),
        at(c + 0.5 * u, c + 0.5 * u),
        at(c + 2.3 * u, c + 1.5 * u),
    ]);
    reset(g).with_inner(g.w * 0.95, hands)
}

pub(super) fn reset(g: &Grid) -> Drawing {
    Drawing::lines(g, around(g, false))
}

pub(super) fn retry(g: &Grid) -> Drawing {
    Drawing::lines(g, around(g, true))
}

/// A ring with a quarter left out. It does not turn.
pub(super) fn loading(g: &Grid) -> Drawing {
    Drawing::lines(g, Path::new().sweep(g.c, g.c - g.a, -90., 180.))
}
