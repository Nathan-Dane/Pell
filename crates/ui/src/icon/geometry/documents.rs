//! A file's commands and states, and the text inside it.
use super::{
    Drawing, Grid,
    files::{Mark, page_fold, page_sides},
    path::{Path, at, round},
};
use std::f32::consts::FRAC_1_SQRT_2;

/// A page open at the lower right, for an action's mark.
fn page_cut(g: &Grid, cut: f32) -> Path {
    let (a, b, u, w, r) = (g.a, g.b, g.u, g.w, g.r);
    let (x, z) = (1.4 * u + w / 2., 12.8 * u - w / 2.);
    let fold = (w / 2. + 0.5 * u) / 0.2929;
    Path::new()
        .open(&[
            at(cut, b),
            round(x, b, r),
            round(x, a, r),
            round(z - fold, a, 0.9 * u),
            at(z, a + fold),
        ])
        .open(&[
            at(z - fold, a + 0.35 * w),
            round(z - fold, a + fold, 0.45 * u),
            at(z - 0.1 * w, a + fold),
        ])
}

/// A page open at the upper right, for the mark of a state.
fn page_top(g: &Grid, x: f32, y: f32) -> Path {
    let (left, right) = (1.4 * g.u + g.w / 2., 13.2 * g.u - g.w / 2.);
    Path::new().open(&[
        at(x, g.a),
        round(left, g.a, g.r),
        round(left, g.b, g.r),
        round(right, g.b, 1.7 * g.u),
        at(right, y),
    ])
}

pub(super) fn new_note(g: &Grid) -> Drawing {
    let (s, u, w, a, b, r) = (g.s, g.u, g.w, g.a, g.b, g.r);
    let arm = (g.by_size([6., 6.2 * u, 6.2 * u]) - w) / 2.;
    let (x, y) = (s - 1. - arm - w / 2., 1. + arm + w / 2.);
    let gap = 1.35 * u + w;
    let path = Path::new()
        .open(&[
            at(x - arm - gap, a),
            round(a, a, r),
            round(a, b, r),
            round(b, b, r),
            at(b, y + arm + gap),
        ])
        .line(x - arm, y, x + arm, y)
        .line(x, y - arm, x, y + arm);
    Drawing::lines(g, path)
}

pub(super) fn open_file(g: &Grid) -> Drawing {
    let Mark { low, high, cut, .. } = Mark::new(g);
    let head = 3.5 * g.u;
    let path = page_cut(g, cut).line(low, high, high, low).open(&[
        at(high - head, low),
        at(high, low),
        at(high, low + head),
    ]);
    Drawing::lines(g, path)
}

pub(super) fn save(g: &Grid) -> Drawing {
    let (a, b, c, r) = (g.a, g.b, g.c, g.r);
    let (tip, head) = (c + 1.65 * g.u, 3.1 * g.u);
    let rim = g.s * 0.655;
    let path = Path::new()
        .line(c, a, c, tip)
        .open(&[
            at(c - head, tip - head),
            at(c, tip),
            at(c + head, tip - head),
        ])
        .open(&[at(a, rim), round(a, b, r), round(b, b, r), at(b, rim)]);
    Drawing::lines(g, path)
}

pub(super) fn save_as(g: &Grid) -> Drawing {
    let mark = Mark::new(g);
    let path = page_cut(g, mark.cut).arrow(mark.middle, mark.low, mark.middle, mark.high, 2. * g.u);
    Drawing::lines(g, path)
}

pub(super) fn file_details(g: &Grid) -> Drawing {
    let (a, b, u, w, r) = (g.a, g.b, g.u, g.w, g.r);
    let (x, z) = page_sides(g);
    let fold = 3.1 * u;
    let (middle, y) = ((x + z) / 2., (a + b) / 2. + 0.55 * u);
    let page = Path::new().polygon(&[
        round(x, a, r),
        round(z - fold, a, u),
        round(z, a + fold, u),
        round(z, b, r),
        round(x, b, r),
    ]);
    let stem = Path::new().line(middle, y + 0.25 * u, middle, y + 2.55 * u);
    Drawing::lines(g, page)
        .with_inner(w * 0.95, stem)
        .with_dot(middle, y - 3.1 * u, w * 0.48)
}

pub(super) fn file_marked(g: &Grid) -> Drawing {
    let (u, w) = (g.u, g.w);
    let radius = 1.55 * u + 0.35 * w;
    let (x, y) = (g.s - 1. - radius, 1. + radius);
    let gap = 1.3 * u + w / 2.;
    let left = 1.4 * u + w + 1.5 * u + w * 0.46;
    let right = 13.2 * u - w - 1.5 * u - w * 0.46;
    let line = g.b - w / 2. - 1.7 * u - w * 0.46;
    Drawing::lines(g, page_top(g, x - radius - gap, y + radius + gap))
        .with_inner(w * 0.92, Path::new().line(left, line, right, line))
        .with_dot(x, y, radius)
}

pub(super) fn file_changed(g: &Grid) -> Drawing {
    let (a, u, w) = (g.a, g.u, g.w);
    let x = g.s - 1. - 0.7 * u - w / 2.;
    let end = a + 3.3 * u;
    let radius = w * 0.56;
    let dot = end + w / 2. + u + radius;
    let path = page_top(g, x - w - 1.4 * u, dot + radius + 1.25 * u + w / 2.).line(x, a, x, end);
    Drawing::lines(g, path).with_dot(x, dot, radius)
}

pub(super) fn file_missing(g: &Grid) -> Drawing {
    let (a, b, u, r) = (g.a, g.b, g.u, g.r);
    let ((x, z), fold) = (page_sides(g), page_fold(g));
    let middle = (a + b) / 2.;
    let gap = g.w / 2. + 0.75 * u;
    let center = (x + z) / 2.;
    let path = Path::new()
        .open(&[
            at(x, middle - gap),
            round(x, a, r),
            round(z - fold, a, 0.9 * u),
            round(z, a + fold, 0.9 * u),
            at(z, a + fold + 0.7 * u),
        ])
        .open(&[at(x, middle + gap), round(x, b, r), at(center - gap, b)])
        .open(&[
            at(center + gap, b),
            round(z, b, r),
            at(z, middle + gap + 1.6 * u),
        ]);
    Drawing::lines(g, path)
}

pub(super) fn copy(g: &Grid) -> Drawing {
    let (a, b, u, w, r) = (g.a, g.b, g.u, g.w, g.r);
    let front = g.s - 1. - 9.6 * u + w / 2.;
    let end = front - w - 1.25 * u;
    let back = g.s - front - 0.4 * u;
    let path = Path::new()
        .polygon(&[
            round(front, front, r),
            round(b, front, r),
            round(b, b, r),
            round(front, b, r),
        ])
        .open(&[
            at(end, back),
            round(a, back, u),
            round(a, a, 1.7 * u),
            round(back, a, u),
            at(back, end),
        ]);
    Drawing::lines(g, path)
}

pub(super) fn replace(g: &Grid) -> Drawing {
    let (a, b, u, w) = (g.a, g.b, g.u, g.w);
    let side = 5.9 * u - w;
    let square = |low: f32| {
        let (high, corner) = (low + side, 1.3 * u);
        [
            round(low, low, corner),
            round(high, low, corner),
            round(high, high, corner),
            round(low, high, corner),
        ]
    };
    let x = b - side / 2.;
    let tip = b - side - w - 1.15 * u;
    let head = 1.9 * u;
    let path = Path::new()
        .polygon(&square(a))
        .polygon(&square(b - side))
        .open(&[
            at(a + side + w + 1.25 * u, a),
            round(x, a, 1.5 * u),
            at(x, tip),
        ])
        .open(&[
            at(x - head, tip - head),
            at(x, tip),
            at(x + head, tip - head),
        ]);
    Drawing::lines(g, path)
}

pub(super) fn lock(g: &Grid) -> Drawing {
    let (a, b, c, u, w, r) = (g.a, g.b, g.c, g.u, g.w, g.r);
    let (x, y) = (2. * u + w / 2., 6.6 * u + w / 2.);
    let left = c - 3.3 * u + 0.1 * w;
    let arch = c - left;
    let path = Path::new()
        .polygon(&[
            round(x, y, r),
            round(2. * c - x, y, r),
            round(2. * c - x, b, r),
            round(x, b, r),
        ])
        .line(left, y - 0.3 * w, left, a + arch)
        .arc(arch, false, true, c + arch, a + arch)
        .to(c + arch, y - 0.3 * w);
    Drawing::lines(g, path)
}

pub(super) fn disk(g: &Grid) -> Drawing {
    let (a, b, c, u, w, r) = (g.a, g.b, g.c, g.u, g.w, g.r);
    let half = 4.9 * u - w / 2.;
    let radius = 0.56 * w;
    let path = Path::new()
        .polygon(&[
            round(a, c - half, r),
            round(b, c - half, r),
            round(b, c + half, r),
            round(a, c + half, r),
        ])
        .line(a + w + 1.35 * u, c, a + w + 2.9 * u, c);
    Drawing::lines(g, path).with_dot(b - w / 2. - 1.3 * u - radius, c, radius)
}

/// An arrow that turns back on itself, to the left or mirrored.
fn turn_back(g: &Grid, mirrored: bool) -> Drawing {
    let (a, u, w) = (g.a, g.u, g.w);
    let head = 3. * u;
    let y = 1. + 0.6 * u + w / 2. + head;
    let radius = (g.s - 1. - 0.9 * u - w / 2. - y) / 2.;
    let x = |x: f32| if mirrored { g.s - x } else { x };
    let path = Path::new()
        .open(&[
            at(x(a + head), y - head),
            at(x(a), y),
            at(x(a + head), y + head),
        ])
        .line(x(a), y, x(g.b - radius), y)
        .arc(radius, false, !mirrored, x(g.b - radius), y + 2. * radius)
        .to(x(a + head + 0.4 * u), y + 2. * radius);
    Drawing::lines(g, path)
}

pub(super) fn undo(g: &Grid) -> Drawing {
    turn_back(g, false)
}

pub(super) fn redo(g: &Grid) -> Drawing {
    turn_back(g, true)
}

/// A pencil from its round end down to the point, `length` along each axis.
fn pencil(path: Path, x: f32, y: f32, width: f32, length: f32, tip: (f32, f32)) -> Path {
    let (low_x, low_y) = (x - length, y + length);
    path.line(low_x, low_y, x, y)
        .arc(width * FRAC_1_SQRT_2, false, true, x + width, y + width)
        .to(low_x + width, low_y + width)
        .to(tip.0, tip.1)
        .close()
}

pub(super) fn edit(g: &Grid) -> Drawing {
    let (u, w) = (g.u, g.w);
    let width = 3.15 * u + 0.35 * (w - 1.8 * u);
    let end = width * FRAC_1_SQRT_2;
    let x = g.s - 1.45 * u - w / 2. - width / 2. - end;
    let y = 1.45 * u + w / 2. + end - width / 2.;
    let length = x - (g.a + 0.75 * u);
    Drawing::lines(g, pencil(Path::new(), x, y, width, length, (g.a, g.b)))
}

pub(super) fn edit_copy(g: &Grid) -> Drawing {
    let (s, u, w, a, b, r) = (g.s, g.u, g.w, g.a, g.b, g.r);
    let width = 2.45 * u + 0.6 * (w - 1.8 * u);
    let end = width * FRAC_1_SQRT_2;
    let x = s - 1. - 0.35 * u - w / 2. - width / 2. - end;
    let y = 1. + 0.35 * u + w / 2. + end - width / 2.;
    let length = 4.75 * u;
    let tip = (x - length - 0.75 * u, y + length + width + 0.75 * u);
    let top = 2.6 * u + w / 2.;
    let gap = 6.7 * u - 0.7 * w;
    let path = pencil(Path::new(), x, y, width, length, tip).open(&[
        at(gap, top),
        round(a, top, r),
        round(a, b, r),
        round(s - top, b, r),
        at(s - top, s - gap),
    ]);
    Drawing::lines(g, path)
}

pub(super) fn source(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (lean, apart) = (0.75 * u, 2.55 * u);
    let path = Path::new()
        .line(c - apart + lean, a, c - apart - lean, b)
        .line(c + apart + lean, a, c + apart - lean, b)
        .line(a + 0.5 * u, c - apart, b, c - apart)
        .line(a, c + apart, b - 0.5 * u, c + apart);
    Drawing::lines(g, path)
}

pub(super) fn note_view(g: &Grid) -> Drawing {
    let (a, b, c, u, w) = (g.a, g.b, g.c, g.u, g.w);
    let top = 2. * u + w / 2.;
    let bottom = g.s - 3.1 * u - w / 2.;
    let (dip, page) = (1.35 * u, 2.1 * u);
    let (inner, outer) = (1.6 * u, 1.5 * u);
    let path = Path::new()
        .polygon(&[
            at(c, top + dip),
            round(c - page, top, inner),
            round(a, top, outer),
            round(a, bottom, outer),
            round(c - page, bottom, inner),
            at(c, bottom + dip),
            round(c + page, bottom, inner),
            round(b, bottom, outer),
            round(b, top, outer),
            round(c + page, top, inner),
        ])
        .line(c, top + dip, c, bottom + dip);
    Drawing::lines(g, path)
}

pub(super) fn outline(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (apart, indent) = (4.4 * u, a + 3.6 * u);
    let path = Path::new()
        .line(a, c - apart, b - 3. * u, c - apart)
        .line(indent, c, b, c)
        .line(indent, c + apart, b - 2.4 * u, c + apart);
    Drawing::lines(g, path)
}

pub(super) fn text_details(g: &Grid) -> Drawing {
    let (a, c, u, w) = (g.a, g.c, g.u, g.w);
    let x = g.b - 0.35 * u;
    let end = x - w - 1.5 * u;
    let apart = 4.6 * u;
    let path = Path::new()
        .line(a, c - apart, end, c - apart)
        .line(a, c, end, c)
        .line(a, c + apart, end - 2. * u, c + apart)
        .line(x, c - 0.6 * u, x, c + apart);
    Drawing::lines(g, path).with_dot(x, c - apart, w * 0.58)
}

pub(super) fn wrap(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let y = c - 0.75 * u;
    let radius = 2.45 * u;
    let head = 1.8 * u;
    let x = c - 0.4 * u;
    let low = y + 2. * radius;
    let path = Path::new()
        .line(a, a + 0.7 * u, b, a + 0.7 * u)
        .line(a, y, b - radius, y)
        .arc(radius, false, true, b - radius, low)
        .to(x, low)
        .open(&[
            at(x + head, low - head),
            at(x, low),
            at(x + head, low + head),
        ])
        .line(a, low, a + 1.6 * u, low);
    Drawing::lines(g, path)
}

pub(super) fn results(g: &Grid) -> Drawing {
    let (a, b, c, u, w) = (g.a, g.b, g.c, g.u, g.w);
    let radius = (5.6 * u - w) / 2. + 0.1 * w;
    let x = g.s - 1. - 1.7 * u - w / 2. - radius - 0.1 * u;
    let y = x + 0.2 * u;
    let end = x - radius - w - 1.3 * u;
    let rim = radius * FRAC_1_SQRT_2;
    let path = Path::new()
        .line(a, a + 0.6 * u, b, a + 0.6 * u)
        .line(a, c - 0.2 * u, end, c - 0.2 * u)
        .line(a, b - u, end, b - u)
        .ring(x, y, radius)
        .line(x + rim, y + rim, b, b);
    Drawing::lines(g, path)
}
