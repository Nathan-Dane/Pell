//! Table commands. The compact line weight keeps the clipboard, scissors
//! and bin open at small sizes, including at the heaviest weight.
use super::{
    Drawing, Grid,
    path::{Path, at, round},
};

fn lines(g: &Grid, path: Path) -> Drawing {
    Drawing::lines_at(g.w * g.by_size([0.72, 0.75, 0.715]), path)
}

fn rect(path: Path, x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    path.polygon(&[
        round(x, y, r),
        round(x + w, y, r),
        round(x + w, y + h, r),
        round(x, y + h, r),
    ])
}

/// An open table corner leaves space around both arms of the plus.
pub(super) fn rows_and_columns(g: &Grid) -> Drawing {
    let (a, b) = (g.a, g.b);
    let rule = g.c - g.by_size([1.25, 1.5, 2.]);
    let joint = rule + g.by_size([0.5, 0.5, 0.75]);
    let arm = g.by_size([2.5, 3., 4.]);
    let center = b - arm;
    let path = Path::new()
        .open(&[
            at(b, rule),
            round(b, a, g.r),
            round(a, a, g.r),
            round(a, b, g.r),
            at(rule, b),
        ])
        .line(a, rule, joint, rule)
        .line(rule, a, rule, joint)
        .line(center, center - arm, center, b)
        .line(center - arm, center, b, center);
    Drawing::lines(g, path)
}

pub(super) fn cut(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .ring(6. * u, 6. * u, 3. * u)
            .ring(6. * u, 18. * u, 3. * u)
            .line(8.2 * u, 8.2 * u, g.c, g.c)
            .line(20. * u, 4. * u, 8.2 * u, 15.8 * u)
            .line(14.8 * u, 14.8 * u, 20. * u, 20. * u),
    )
}
pub(super) fn copy(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        rect(Path::new(), 9. * u, 9. * u, 12. * u, 12. * u, 2.5 * u)
            .start(5. * u, 15. * u)
            .arc(2. * u, false, true, 3. * u, 13. * u)
            .to(3. * u, 5. * u)
            .arc(2. * u, false, true, 5. * u, 3. * u)
            .to(13. * u, 3. * u)
            .arc(2. * u, false, true, 15. * u, 5. * u),
    )
}
pub(super) fn paste(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        rect(Path::new(), 8.5 * u, 2.5 * u, 7. * u, 4. * u, 1.4 * u)
            .start(8.5 * u, 4.5 * u)
            .to(6.5 * u, 4.5 * u)
            .arc(2. * u, false, false, 4.5 * u, 6.5 * u)
            .to(4.5 * u, 19.5 * u)
            .arc(2. * u, false, false, 6.5 * u, 21.5 * u)
            .to(17.5 * u, 21.5 * u)
            .arc(2. * u, false, false, 19.5 * u, 19.5 * u)
            .to(19.5 * u, 6.5 * u)
            .arc(2. * u, false, false, 17.5 * u, 4.5 * u)
            .to(15.5 * u, 4.5 * u),
    )
}
pub(super) fn clear(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .start(7. * u, 21. * u)
            .to(2.9 * u, 16.9 * u)
            .arc(2.4 * u, false, true, 2.9 * u, 13.5 * u)
            .to(12.3 * u, 4. * u)
            .arc(2.4 * u, false, true, 15.7 * u, 4. * u)
            .to(21.1 * u, 9.4 * u)
            .arc(2.4 * u, false, true, 21.1 * u, 12.8 * u)
            .to(13. * u, 21. * u)
            .line(21.8 * u, 21. * u, 7. * u, 21. * u)
            .line(7.5 * u, 8.9 * u, 16.5 * u, 17.5 * u),
    )
}

fn insert(g: &Grid, column: bool, after: bool) -> Drawing {
    let u = g.s / 24.;
    let start = if after { 3. * u } else { 14.5 * u };
    let plus = if after { 17.5 * u } else { 6.5 * u };
    let (x, y, w, h, cx, cy) = if column {
        (start, 3. * u, 6.5 * u, 18. * u, plus, g.c)
    } else {
        (3. * u, start, 18. * u, 6.5 * u, g.c, plus)
    };
    let r = 3.5 * u;
    lines(
        g,
        rect(Path::new(), x, y, w, h, 2. * u)
            .line(cx - r, cy, cx + r, cy)
            .line(cx, cy - r, cx, cy + r),
    )
}
pub(super) fn above(g: &Grid) -> Drawing {
    insert(g, false, false)
}
pub(super) fn below(g: &Grid) -> Drawing {
    insert(g, false, true)
}
pub(super) fn left(g: &Grid) -> Drawing {
    insert(g, true, false)
}
pub(super) fn right(g: &Grid) -> Drawing {
    insert(g, true, true)
}

pub(super) fn delete(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .line(3.5 * u, 6. * u, 20.5 * u, 6. * u)
            .start(18.5 * u, 6. * u)
            .to(18.5 * u, 19.5 * u)
            .arc(2. * u, false, true, 16.5 * u, 21.5 * u)
            .to(7.5 * u, 21.5 * u)
            .arc(2. * u, false, true, 5.5 * u, 19.5 * u)
            .to(5.5 * u, 6. * u)
            .start(8.5 * u, 6. * u)
            .to(8.5 * u, 4.5 * u)
            .arc(2. * u, false, true, 10.5 * u, 2.5 * u)
            .to(13.5 * u, 2.5 * u)
            .arc(2. * u, false, true, 15.5 * u, 4.5 * u)
            .to(15.5 * u, 6. * u)
            .line(10. * u, 11. * u, 10. * u, 16.5 * u)
            .line(14. * u, 11. * u, 14. * u, 16.5 * u),
    )
}
pub(super) fn rename(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .start(4. * u, 20. * u)
            .to(4.9 * u, 15.8 * u)
            .to(16.6 * u, 4.1 * u)
            .arc(2.34 * u, false, true, 19.9 * u, 7.4 * u)
            .to(8.2 * u, 19.1 * u)
            .close()
            .line(14. * u, 6.7 * u, 17.3 * u, 10. * u),
    )
}
pub(super) fn sort(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .arrow(7. * u, 20. * u, 7. * u, 4. * u, 4. * u)
            .arrow(17. * u, 4. * u, 17. * u, 20. * u, 4. * u),
    )
}
pub(super) fn width(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .line(3. * u, 5. * u, 3. * u, 19. * u)
            .line(21. * u, 5. * u, 21. * u, 19. * u)
            .arrow(g.c, g.c, 7.2 * u, g.c, 2.8 * u)
            .arrow(g.c, g.c, 16.8 * u, g.c, 2.8 * u),
    )
}
pub(super) fn fit(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .line(g.c, 4. * u, g.c, 20. * u)
            .arrow(2.5 * u, g.c, 8.3 * u, g.c, 2.8 * u)
            .arrow(21.5 * u, g.c, 15.7 * u, g.c, 2.8 * u),
    )
}
pub(super) fn reset(g: &Grid) -> Drawing {
    let u = g.s / 24.;
    lines(
        g,
        Path::new()
            .start(4.1 * u, 7.7 * u)
            .arc(8.9 * u, true, true, 3.1 * u, 12.8 * u)
            .start(3.7 * u, 2.7 * u)
            .to(3.7 * u, 8. * u)
            .to(9. * u, 8. * u),
    )
}

// Smaller controls use the kit's optical control sizes.
fn control(g: &Grid, path: Path) -> Drawing {
    Drawing::lines_at(g.w * 0.54, path)
}
pub(super) fn file(g: &Grid) -> Drawing {
    let d = g.c * 0.53;
    let mut path = Path::new();
    for y in [g.c - d, g.c, g.c + d] {
        path = path.line(3. * g.u, y, 13. * g.u, y);
    }
    control(g, path)
}
fn order(g: &Grid, up: bool) -> Drawing {
    let (a, b) = if up {
        (3. * g.u, 13. * g.u)
    } else {
        (13. * g.u, 3. * g.u)
    };
    control(g, Path::new().arrow(g.c, b, g.c, a, g.c * 0.54))
}
pub(super) fn up(g: &Grid) -> Drawing {
    order(g, true)
}
pub(super) fn down(g: &Grid) -> Drawing {
    order(g, false)
}
pub(super) fn less(g: &Grid) -> Drawing {
    let d = g.c * 0.54;
    control(g, Path::new().line(g.c - d, g.c, g.c + d, g.c))
}
pub(super) fn more(g: &Grid) -> Drawing {
    let d = g.c * 0.54;
    control(
        g,
        Path::new()
            .line(g.c - d, g.c, g.c + d, g.c)
            .line(g.c, g.c - d, g.c, g.c + d),
    )
}
