//! Files and folders, the ways to move among them, and kinds of file.
use super::{
    Drawing, Grid,
    path::{Corner, Path, at, round},
};
use std::f32::consts::FRAC_1_SQRT_2;

/// A folder's back: its top and bottom lines, its shoulder and its tab.
struct Folder {
    top: f32,
    bottom: f32,
    shoulder: f32,
    tab: f32,
    /// Where the slope down from the tab meets the shoulder.
    slope: f32,
}

impl Folder {
    fn new(g: &Grid) -> Self {
        let top = 2. * g.u + g.w / 2.;
        let tab = g.a + 4.9 * g.u;
        Self {
            top,
            bottom: g.s - 2. * g.u - g.w / 2.,
            shoulder: top + 2.35 * g.u,
            tab,
            slope: tab + 2.2 * g.u,
        }
    }

    /// From the slope around the tab to the lower left corner.
    fn back(&self, g: &Grid) -> [Corner; 4] {
        let u = g.u;
        [
            round(self.slope, self.shoulder, 1.1 * u),
            round(self.tab, self.top, 1.1 * u),
            round(g.a, self.top, 2.1 * u),
            round(g.a, self.bottom, 2.5 * u),
        ]
    }

    /// Open at the lower right, for an action's mark.
    fn cut(&self, g: &Grid, x: f32, y: f32) -> Path {
        let [slope, tab, top, bottom] = self.back(g);
        Path::new().open(&[
            at(g.b, y),
            round(g.b, self.shoulder, g.u),
            slope,
            tab,
            top,
            bottom,
            at(x, self.bottom),
        ])
    }
}

/// Where the small mark of an action goes, at the lower right.
pub(super) struct Mark {
    pub low: f32,
    pub high: f32,
    pub middle: f32,
    /// Where the shape around it has to end.
    pub cut: f32,
}

impl Mark {
    pub fn new(g: &Grid) -> Self {
        let (s, u, w) = (g.s, g.u, g.w);
        let low = s - 1. - 5.7 * u + w / 2.;
        let high = s - 1. - w / 2.;
        Self {
            low,
            high,
            middle: (low + high) / 2.,
            cut: s - 1. - 5.7 * u - 1.25 * u - w / 2.,
        }
    }
}

/// A window with a pane on its left, whose inner edge is here.
fn window(g: &Grid, corner: f32, pane: f32) -> Path {
    let top = 1.75 * g.u + g.w / 2.;
    let bottom = g.s - top;
    Path::new()
        .polygon(&[
            round(g.a, top, corner),
            round(g.b, top, corner),
            round(g.b, bottom, corner),
            round(g.a, bottom, corner),
        ])
        .line(pane, top + 0.3 * g.w, pane, bottom - 0.3 * g.w)
}

pub(super) fn sidebar(g: &Grid) -> Drawing {
    let pane = g.a + g.w + 2.35 * g.u;
    Drawing::lines(g, window(g, g.r * 1.15, pane))
}

/// The pane with an arrowhead beside it, to the right or the left.
fn resized(g: &Grid, right: f32) -> Drawing {
    let (c, u) = (g.c, g.u);
    let pane = g.a + g.w + 1.75 * u;
    let reach = 1.75 * u;
    let middle = (pane + g.b) / 2. + 0.05 * u;
    let head = Path::new().open(&[
        at(middle - right * reach / 2., c - reach),
        at(middle + right * reach / 2., c),
        at(middle - right * reach / 2., c + reach),
    ]);
    Drawing::lines(g, window(g, 2.3 * u, pane)).with_inner(g.w * 0.95, head)
}

pub(super) fn sidebar_full(g: &Grid) -> Drawing {
    resized(g, 1.)
}

pub(super) fn sidebar_restore(g: &Grid) -> Drawing {
    resized(g, -1.)
}

pub(super) fn folder(g: &Grid) -> Drawing {
    let (f, u) = (Folder::new(g), g.u);
    let shape = Path::new().polygon(&[
        round(g.a, f.top, 2.1 * u),
        round(f.tab, f.top, 1.1 * u),
        round(f.slope, f.shoulder, 1.1 * u),
        round(g.b, f.shoulder, 2.3 * u),
        round(g.b, f.bottom, 2.5 * u),
        round(g.a, f.bottom, 2.5 * u),
    ]);
    Drawing::lines(g, shape)
}

/// One continuous line around the back and the raised front flap. The clear gap
/// between the two is the only thing that sets the flap's height.
pub(super) fn folder_open(g: &Grid) -> Drawing {
    let (f, u, w) = (Folder::new(g), g.u, g.w);
    let (a, bottom) = (g.a, f.bottom);
    let gap = g.by_size([0.8, 0.8, 1.]);
    let flap = f.shoulder + w + gap;
    let edge = g.b - 2. * u;
    let base = g.b - 1.75 * u;
    let radius = 1.4 * u;
    // Half the angle where the flap's side, from the base up to this corner,
    // meets a level line.
    let half = |x: f32, y: f32| (-(base - x) / (base - x).hypot(bottom - y)).acos() / 2.;
    let straight = |x: f32, y: f32| x - radius / half(x, y).tan();
    // The flap's corner is where its top line ends as long as at this height.
    let (reference, height) = (g.b + 0.3 * u, f.shoulder + w + 1.25 * u);
    let goal = straight(reference, height);
    let (mut low, mut high) = (reference - 2. * u, reference + 2. * u);
    for _ in 0..24 {
        let middle = (low + high) / 2.;
        if straight(middle, flap) < goal {
            low = middle;
        } else {
            high = middle;
        }
    }
    let corner = (low + high) / 2.;
    // The base keeps its end point, so its corner follows the side's slope.
    let end = 2. * u * half(reference, height).tan();
    let foot = end / half(corner, flap).tan();
    let line = Path::new().open(&[
        at(a + w + 1.3 * u, bottom - w - u),
        round(a + w + 2.45 * u, flap, 1.2 * u),
        round(corner, flap, radius),
        round(base, bottom, foot),
        round(a, bottom, 2.5 * u),
        round(a, f.top, 2.1 * u),
        round(f.tab, f.top, 1.1 * u),
        round(f.slope, f.shoulder, 1.1 * u),
        round(edge, f.shoulder, 1.8 * u),
        at(edge, flap),
    ]);
    Drawing::lines(g, line)
}

pub(super) fn folder_browse(g: &Grid) -> Drawing {
    let (mark, u, w) = (Mark::new(g), g.u, g.w);
    let radius = (4.9 * u - w) / 2. + 0.12 * w;
    let lens = mark.high - 1.5 * u - FRAC_1_SQRT_2 * radius;
    let end = lens - radius - w - 1.05 * u;
    let rim = lens + radius * FRAC_1_SQRT_2;
    let path = Folder::new(g)
        .cut(g, end, end)
        .ring(lens, lens, radius)
        .line(rim, rim, mark.high, mark.high);
    Drawing::lines(g, path)
}

pub(super) fn folder_enter(g: &Grid) -> Drawing {
    let mark = Mark::new(g);
    let path = Folder::new(g).cut(g, mark.cut, mark.cut - 0.2 * g.u).arrow(
        mark.low,
        mark.middle,
        mark.high,
        mark.middle,
        1.95 * g.u,
    );
    Drawing::lines(g, path)
}

pub(super) fn folder_new(g: &Grid) -> Drawing {
    let mark = Mark::new(g);
    let path = Folder::new(g)
        .cut(g, mark.cut, mark.cut)
        .line(mark.low, mark.middle, mark.high, mark.middle)
        .line(mark.middle, mark.low, mark.middle, mark.high);
    Drawing::lines(g, path)
}

/// Open at the upper right, for the mark of a state.
pub(super) fn folder_warning(g: &Grid) -> Drawing {
    let (f, u, w) = (Folder::new(g), g.u, g.w);
    let x = g.b - 0.3 * u;
    let [slope, tab, top, bottom] = f.back(g);
    let path = Path::new()
        .open(&[
            at(x - w - 1.35 * u, f.shoulder),
            slope,
            tab,
            top,
            bottom,
            round(g.b, f.bottom, 1.5 * u),
            at(g.b, 9.75 * u + 0.72 * w),
        ])
        .line(x, 1. + w / 2., x, 1. + w / 2. + 2.6 * u);
    let dot = 1. + w + 2.6 * u + 1.1 * u + 0.55 * w;
    Drawing::lines(g, path).with_dot(x, dot, w * 0.52)
}

/// A magnifier's lens, by its diameter.
fn lens(g: &Grid) -> (f32, f32) {
    let diameter = g.by_size([12., 14., 19.]);
    (1. + diameter / 2., (diameter - g.w) / 2.)
}

pub(super) fn search(g: &Grid) -> Drawing {
    let (center, radius) = lens(g);
    let rim = center + radius * FRAC_1_SQRT_2;
    let path = Path::new()
        .ring(center, center, radius)
        .line(rim, rim, g.b, g.b);
    Drawing::lines(g, path)
}

fn zoom(g: &Grid, sign: impl Fn(Path, f32, f32) -> Path) -> Drawing {
    let (center, _) = lens(g);
    search(g).with_inner(g.w * 0.88, sign(Path::new(), center, 1.75 * g.u))
}

pub(super) fn zoom_in(g: &Grid) -> Drawing {
    zoom(g, |path, c, reach| {
        path.line(c - reach, c, c + reach, c)
            .line(c, c - reach, c, c + reach)
    })
}

pub(super) fn zoom_out(g: &Grid) -> Drawing {
    zoom(g, |path, c, reach| path.line(c - reach, c, c + reach, c))
}

pub(super) fn zoom_reset(g: &Grid) -> Drawing {
    let apart = 1.35 * g.u + 0.02 * g.w;
    zoom(g, |path, c, reach| {
        path.line(c - reach, c - apart, c + reach, c - apart).line(
            c - reach,
            c + apart,
            c + reach,
            c + apart,
        )
    })
}

pub(super) fn sort(g: &Grid) -> Drawing {
    let (a, b, u, w) = (g.a, g.b, g.u, g.w);
    let x = g.s - 1. - w / 2. - 2.6 * u;
    let head = 2.6 * u;
    let (top, bottom) = (a + 0.5 * u, b - 0.5 * u);
    let mut path = Path::new();
    for (y, length) in [(top, 5.8), (g.c, 4.2), (bottom, 2.6)] {
        path = path.line(a, y, a + length * u - (w - 2. * u) / 2., y);
    }
    let path = path.line(x, top, x, bottom).open(&[
        at(x - head, bottom - head),
        at(x, bottom),
        at(x + head, bottom - head),
    ]);
    Drawing::lines(g, path)
}

pub(super) fn link(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let r = (8.4 * u - g.w) / 2.;
    let gap = 0.75 * u + g.w / 2.;
    let path = Path::new()
        .line(c - gap, c - r, a + r, c - r)
        .arc(r, false, false, a + r, c + r)
        .to(c - gap, c + r)
        .line(c + gap, c - r, b - r, c - r)
        .arc(r, false, true, b - r, c + r)
        .to(c + gap, c + r)
        .line(c - 2.6 * u, c, c + 2.6 * u, c);
    Drawing::lines(g, path)
}

pub(super) fn unavailable(g: &Grid) -> Drawing {
    let radius = g.c - g.a;
    let q = radius * FRAC_1_SQRT_2;
    let path = Path::new()
        .ring(g.c, g.c, radius)
        .line(g.c - q, g.c - q, g.c + q, g.c + q);
    Drawing::lines(g, path)
}

/// A page's left and right lines.
pub(super) fn page_sides(g: &Grid) -> (f32, f32) {
    let (left, right) = g.by_size([(2., 14.), (2., 15.), (3., 21.)]);
    (left + g.w / 2., right - g.w / 2.)
}

/// How far a page's folded corner reaches along its edges.
pub(super) fn page_fold(g: &Grid) -> f32 {
    (g.w / 2. + 0.56 * g.u) / 0.2929
}

fn page(g: &Grid) -> Path {
    let (a, b, u, w, r) = (g.a, g.b, g.u, g.w, g.r);
    let ((x, z), fold) = (page_sides(g), page_fold(g));
    Path::new()
        .polygon(&[
            round(x, a, r),
            round(z - fold, a, 0.9 * u),
            round(z, a + fold, 0.9 * u),
            round(z, b, r),
            round(x, b, r),
        ])
        .open(&[
            at(z - fold, a + 0.35 * w),
            round(z - fold, a + fold, 0.45 * u),
            at(z - 0.35 * w, a + fold),
        ])
}

pub(super) fn file(g: &Grid) -> Drawing {
    let (x, z) = page_sides(g);
    let y = (g.a + page_fold(g) + g.b) / 2.;
    let inset = x + g.w / 2. + 1.35 * g.u + g.w * 0.46;
    let text = Path::new().line(inset, y, x + z - inset, y);
    Drawing::lines(g, page(g)).with_inner(g.w * 0.92, text)
}

pub(super) fn file_other(g: &Grid) -> Drawing {
    Drawing::lines(g, page(g))
}

/// A square frame with rounded corners.
fn frame(g: &Grid) -> Path {
    let (a, b, r) = (g.a, g.b, g.r);
    Path::new().polygon(&[
        round(a, a, r),
        round(b, a, r),
        round(b, b, r),
        round(a, b, r),
    ])
}

pub(super) fn table(g: &Grid) -> Drawing {
    let rule = 1. + 1.5 * g.w + 2.5 * g.u;
    let (low, high) = (g.a + 0.3 * g.w, g.b - 0.3 * g.w);
    let path = frame(g)
        .line(rule, low, rule, high)
        .line(low, rule, high, rule);
    Drawing::lines(g, path)
}

pub(super) fn data(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (stem, end) = (a + 2.15 * u, a + 4.1 * u);
    let (outer, waist) = (1.75 * u, 1.25 * u);
    let brace = |path: Path, side: &dyn Fn(f32) -> f32| {
        path.open(&[
            at(side(end), a),
            round(side(stem), a, outer),
            round(side(stem), c, waist),
            at(side(a), c),
        ])
        .open(&[
            at(side(a), c),
            round(side(stem), c, waist),
            round(side(stem), b, outer),
            at(side(end), b),
        ])
    };
    let left = brace(Path::new(), &|x| x);
    Drawing::lines(g, brace(left, &|x| g.s - x))
}

pub(super) fn log(g: &Grid) -> Drawing {
    let (a, b, u) = (g.a, g.b, g.u);
    let mut path = Path::new();
    for (line, short) in [(-4.4, 0.), (0., 2.4), (4.4, 0.9)] {
        let y = g.c + line * u;
        path =
            path.line(a, y, a + 0.7 * u, y)
                .line(a + 0.7 * u + g.w + 1.4 * u, y, b - short * u, y);
    }
    Drawing::lines(g, path)
}

pub(super) fn config(g: &Grid) -> Drawing {
    let (a, b) = (g.a, g.b);
    let r = (6.5 * g.u - g.w) / 2.;
    let y = 1. + 3.25 * g.u;
    let below = g.s - y;
    let path = Path::new()
        .ring(b - r, y, r)
        .line(a, y, b - 2. * r, y)
        .ring(a + r, below, r)
        .line(a + 2. * r, below, b, below);
    Drawing::lines(g, path)
}

pub(super) fn code(g: &Grid) -> Drawing {
    let (a, b, c) = (g.a, g.b, g.c);
    let h = 3.7 * g.u;
    let path = Path::new()
        .open(&[at(a + h, c - h), at(a, c), at(a + h, c + h)])
        .open(&[at(b - h, c - h), at(b, c), at(b - h, c + h)]);
    Drawing::lines(g, path)
}

pub(super) fn image(g: &Grid) -> Drawing {
    let (a, b, u, w) = (g.a, g.b, g.u, g.w);
    let path = frame(g).open(&[
        at(a + 0.2 * w, b - 1.9 * u),
        round(a + 4.3 * u, b - 5.6 * u, 0.9 * u),
        at(b - 3.2 * u, b - 0.2 * w),
    ]);
    let sun = (b - w / 2. - 2.3 * u, a + w / 2. + 2.4 * u);
    Drawing::lines(g, path).with_dot(sun.0, sun.1, 1.15 * u)
}
