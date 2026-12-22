//! Automatic right-hand heading ruler. All coordinates are logical pixels
//! in the same space as the supplied pane.

const WIDTHS: [f32; 6] = [24., 17., 11., 7., 6., 5.];
const WIDTH: f32 = 36.;
const MARGIN: f32 = 10.;
/// Bound storage even if given an implausibly tall pane.
const MAX_STROKES: usize = 1024;

/// Free rectangle after reserving editor content and stationary controls.
/// The right edge is the pane edge before the ruler's own margin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// Zero-based row in the original outline.
    pub index: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
}

impl Stroke {
    /// Pass the index returned by [Ruler::active] for the current section.
    pub fn height(self, active: Option<usize>) -> f32 {
        if active == Some(self.index) { 3. } else { 2. }
    }
}

pub struct Ruler {
    bounds: Bounds,
    strokes: Vec<Stroke>,
}

impl Ruler {
    /// Hit and focus rectangle.
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    pub fn strokes(&self) -> &[Stroke] {
        &self.strokes
    }

    /// The last visible stroke at or before the current outline row.
    /// Reject rows beyond the outline instead of highlighting the end.
    pub fn active(&self, row: usize) -> Option<usize> {
        if row > self.strokes.last()?.index {
            return None;
        }
        let end = self.strokes.partition_point(|stroke| stroke.index <= row);
        Some(self.strokes[end - 1].index)
    }

    /// Within the ruler, choose the closest stroke by vertical position.
    /// Ties go to the earlier row. Revalidate the outline before jumping.
    pub fn nearest(&self, y: f32) -> Option<usize> {
        if !(self.bounds.top..=self.bounds.bottom).contains(&y) {
            return None;
        }
        let next = self.strokes.partition_point(|stroke| stroke.top < y);
        let before = self.strokes[next.saturating_sub(1)];
        match self.strokes.get(next) {
            Some(after) if after.top - y < y - before.top => Some(after.index),
            _ => Some(before.index),
        }
    }
}

/// Fit a scrollable source pane using an ordered, bounded outline snapshot.
/// Supply heading depths 1 through 6. Rebuild only when the outline, free
/// bounds or scrollability change. Scrolling and pointer movement can reuse
/// the result. Keep it with the snapshot whose row indices it references.
pub fn fit<T>(
    available: Bounds,
    scrollable: bool,
    headings: &[T],
    depth: impl Fn(&T) -> usize,
) -> Option<Ruler> {
    let room = available.bottom - available.top;
    let width = available.right - available.left;
    if !scrollable
        || headings.len() < 2
        || !room.is_finite()
        || room < 48.
        || !width.is_finite()
        || width < WIDTH + MARGIN
    {
        return None;
    }

    let last = headings.len() - 1;
    let height = room.min(22. + (10. * last as f32).min(room * 0.67));
    let top = available.top + (room - height) / 2.;
    let right = available.right - MARGIN;
    let bounds = Bounds {
        left: right - WIDTH,
        top,
        right,
        bottom: top + height,
    };
    let capacity = ((height - 12.) / 6.) as usize;
    let count = headings.len().min(capacity.clamp(3, MAX_STROKES));
    let mut strokes = Vec::with_capacity(count);
    let mut pools = [Pool::default(); 6];
    if count < headings.len() {
        // Count only interior rows. Both ends always have a stroke.
        for heading in &headings[1..last] {
            pools.get_mut(depth(heading).checked_sub(1)?)?.total += 1;
        }
        let mut remaining = count - 2;
        for pool in &mut pools {
            pool.quota = remaining.min(pool.total);
            remaining -= pool.quota;
        }
    }

    let step = (height - 22.) / (count - 1) as f32;
    for (index, heading) in headings.iter().enumerate() {
        let level = depth(heading).checked_sub(1)?;
        let width = *WIDTHS.get(level)?;
        if count < headings.len() && index != 0 && index != last && !pools[level].take() {
            continue;
        }
        strokes.push(Stroke {
            index,
            left: right - 5. - width,
            top: top + 11. + strokes.len() as f32 * step,
            width,
        });
    }
    Some(Ruler { bounds, strokes })
}

#[derive(Clone, Copy, Default)]
struct Pool {
    total: usize,
    quota: usize,
    seen: usize,
    taken: usize,
}

impl Pool {
    // Select the midpoint of each equal-sized bucket in this depth,
    // preserving source order without storing a list of candidates.
    fn take(&mut self) -> bool {
        let rank = self.seen;
        self.seen += 1;
        if self.taken == self.quota {
            return false;
        }
        let midpoint = (2 * self.taken + 1) as u128 * self.total as u128 / (2 * self.quota) as u128;
        if rank as u128 != midpoint {
            return false;
        }
        self.taken += 1;
        true
    }
}

#[cfg(test)]
mod tests;
