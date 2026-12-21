use super::{LineLayout, Pixels, SourceRow, nearest};
use gpui::ShapedGlyph;
use std::cell::RefCell;

const GROUP_SIZE: usize = 256;
const MIN_LENGTH: usize = 4 * GROUP_SIZE;

// Row indices are stable only within one immutable RowMetrics. Even a splice
// that shares blocks starts with a fresh cache.
#[derive(Default)]
pub(super) struct Cache(RefCell<Entry>);

#[derive(Default)]
struct Entry {
    row: usize,
    placements: u8,
    groups: Option<Vec<Group>>,
}

impl Entry {
    fn groups(&mut self, row: usize, line: &LineLayout, hit: bool) -> Option<&[Group]> {
        if self.row != row {
            *self = Self {
                row,
                ..Self::default()
            };
        }
        // A fresh frame can both reveal and paint the caret. Wait for reuse
        // unless we're about to scan the entire line for a hit anyway.
        if !hit && self.groups.is_none() && self.placements < 2 {
            self.placements += 1;
            return None;
        }
        let groups = self.groups.get_or_insert_with(|| build(line));
        (!groups.is_empty()).then_some(groups)
    }
}

impl Cache {
    pub(super) fn x_for_index(&self, row: usize, line: &LineLayout, column: usize) -> Pixels {
        // Early columns usually need only a few stops. They shouldn't
        // build an index or evict another row's groups.
        if line.len < MIN_LENGTH || column == 0 {
            return line.x_for_index(column);
        }
        let mut entry = self.0.borrow_mut();
        if column < line.len / 4 && (entry.row != row || entry.groups.is_none()) {
            return line.x_for_index(column);
        }
        let Some(groups) = entry.groups(row, line, false) else {
            return line.x_for_index(column);
        };
        groups
            .iter()
            .find(|group| group.max_byte >= column)
            .and_then(|group| group.glyphs(line).find(|glyph| glyph.index >= column))
            .map_or(line.width, |glyph| glyph.position.x)
    }

    pub(super) fn closest(
        &self,
        row: usize,
        source: SourceRow,
        line: &LineLayout,
        x: Pixels,
    ) -> usize {
        let stop = |glyph: &ShapedGlyph| (glyph.index, glyph.position.x);
        if line.len >= MIN_LENGTH
            && f32::from(x).is_finite()
            && let Some(groups) = self.0.borrow_mut().groups(row, line, true)
            && worth_filtering(groups, x)
        {
            // Both extrema are real stops. Compare distances in Pixels just
            // like nearest: subtraction can round distinct distances to a tie
            // (even infinity). Keep all ties in traversal order.
            let bound = groups.iter().fold((line.width - x).abs(), |best, group| {
                best.min((group.min_x - x).abs())
                    .min((group.max_x - x).abs())
            });
            let candidates = groups
                .iter()
                .filter(|group| (x.clamp(group.min_x, group.max_x) - x).abs() <= bound)
                .flat_map(|group| group.glyphs(line));
            return nearest(source, x, line.width, candidates.map(stop));
        }
        let glyphs = line.runs.iter().flat_map(|run| &run.glyphs);
        nearest(source, x, line.width, glyphs.map(stop))
    }
}

// Each interval containing x must be scanned. Prefer the original walk
// unless at least half of the groups could be skipped.
fn worth_filtering(groups: &[Group], x: Pixels) -> bool {
    groups
        .iter()
        .filter(|g| x < g.min_x || x > g.max_x)
        .nth((groups.len() - 1) / 2)
        .is_some()
}

struct Group {
    run: usize,
    first: usize,
    min_x: Pixels,
    max_x: Pixels,
    max_byte: usize,
}

impl Group {
    fn glyphs<'a>(&'a self, line: &'a LineLayout) -> impl Iterator<Item = &'a ShapedGlyph> {
        let runs = &line.runs[self.run..];
        runs[0].glyphs[self.first..]
            .iter()
            .chain(runs[1..].iter().flat_map(|run| &run.glyphs))
            .take(GROUP_SIZE)
    }
}

// An empty result remembers that this line needs the original scan.
fn build(line: &LineLayout) -> Vec<Group> {
    let count: usize = line.runs.iter().map(|run| run.glyphs.len()).sum();
    if count < MIN_LENGTH || !f32::from(line.width).is_finite() {
        return Vec::new();
    }
    let mut groups = Vec::with_capacity(count.div_ceil(GROUP_SIZE));
    let mut remaining = 0;
    for (run, shaped) in line.runs.iter().enumerate() {
        for (first, glyph) in shaped.glyphs.iter().enumerate() {
            let x = glyph.position.x;
            if !f32::from(x).is_finite() {
                return Vec::new();
            }
            if remaining == 0 {
                groups.push(Group {
                    run,
                    first,
                    min_x: x,
                    max_x: x,
                    max_byte: glyph.index,
                });
                remaining = GROUP_SIZE;
            } else {
                let group = groups.last_mut().expect("group started");
                group.min_x = group.min_x.min(x);
                group.max_x = group.max_x.max(x);
                group.max_byte = group.max_byte.max(glyph.index);
            }
            remaining -= 1;
        }
    }
    groups
}

#[cfg(test)]
mod tests;
