use super::{Range, Row};

/// Join the previous end to start with a line, then draw a quarter ellipse.
/// Close each loop and fill together. Holes wind opposite to the perimeter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub start: [f32; 2],
    pub end: [f32; 2],
    pub center: [f32; 2],
    /// In screen coordinates.
    pub clockwise: bool,
}

type Line = (Row, Vec<Range<f32>>);

fn overlaps(spans: &[Range<f32>], span: &Range<f32>) -> bool {
    let i = spans.partition_point(|other| other.end <= span.start);
    spans.get(i).is_some_and(|other| other.start < span.end)
}

struct Side {
    x: f32,
    from: f32,
    to: f32,
    radius: f32,
    next: Option<usize>,
}

pub(super) fn trace(
    lines: &[Line],
    joins_outside: impl Fn(usize, usize, &Range<f32>) -> bool,
) -> Vec<Vec<Arc>> {
    // Orient vertical sides with ink to the right. At each seam, crossing
    // an endpoint toggles whether exactly one of the two rows is selected.
    // Pairing sorted endpoints therefore gives just the exposed horizontals.
    let mut sides = Vec::new();
    let mut ends = Vec::new();
    for (i, (row, spans)) in lines.iter().enumerate() {
        let height = row.bottom - row.top;
        let inset = 1.5_f32.min(height * 0.5);
        for span in spans {
            let joined_above = i > 0
                && lines[i - 1].0.bottom == row.top
                && (overlaps(&lines[i - 1].1, span) || joins_outside(i, i - 1, span));
            let joined_below = lines.get(i + 1).is_some_and(|(below, xs)| {
                below.top == row.bottom && (overlaps(xs, span) || joins_outside(i, i + 1, span))
            });
            let top = if joined_above {
                row.top
            } else {
                row.top + inset
            };
            let bottom = if joined_below {
                row.bottom
            } else {
                row.bottom - inset
            };
            if top >= bottom {
                continue;
            }
            for (x, from, to) in [(span.start, bottom, top), (span.end, top, bottom)] {
                let id = sides.len();
                sides.push(Side {
                    x,
                    from,
                    to,
                    radius: row.radius(),
                    next: None,
                });
                ends.push((from, x, id));
                ends.push((to, x, id));
            }
        }
    }

    // Right edges precede left edges at a point contact, keeping the
    // two perimeters separate even when both spans join elsewhere.
    ends.sort_unstable_by(|&(y, x, a), &(v, u, b)| {
        // Signed zero denotes the same physical edge.
        (y, x)
            .partial_cmp(&(v, u))
            .expect("finite row coordinates")
            .then_with(|| {
                let left = |i: usize| sides[i].from > sides[i].to;
                left(a).cmp(&left(b))
            })
    });
    for pair in ends.as_chunks::<2>().0 {
        let (y, _, a) = pair[0];
        let (v, _, b) = pair[1];
        debug_assert_eq!(y, v);
        let (source, target) = if sides[a].to == y { (a, b) } else { (b, a) };
        sides[source].next = Some(target);
    }

    let mut loops = Vec::new();
    for start in 0..sides.len() {
        let mut turns = Vec::new();
        let mut i = start;
        while let Some(next) = sides[i].next.take() {
            let a = &sides[i];
            let b = &sides[next];
            // A zero length link continues straight across the seam.
            if a.x != b.x {
                turns.push(([a.x, a.to], a.radius));
                turns.push(([b.x, b.from], b.radius));
            }
            i = next;
        }
        if !turns.is_empty() {
            loops.push(round(&turns));
        }
    }
    loops
}

fn round(turns: &[([f32; 2], f32)]) -> Vec<Arc> {
    let n = turns.len();
    turns
        .iter()
        .enumerate()
        .map(|(i, &([x, y], radius))| {
            // Trim each axis independently so a narrow step retains its rise.
            let trim = |delta: f32| delta.signum() * radius.min(delta.abs() * 0.5);
            let offset = |[u, v]: [f32; 2]| [trim(u - x), trim(v - y)];
            let [ax, ay] = offset(turns[(i + n - 1) % n].0);
            let [bx, by] = offset(turns[(i + 1) % n].0);
            Arc {
                start: [x + ax, y + ay],
                end: [x + bx, y + by],
                center: [x + ax + bx, y + ay + by],
                clockwise: ay * bx > ax * by,
            }
        })
        .collect()
}
