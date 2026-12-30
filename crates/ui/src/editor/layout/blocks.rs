use super::splice::shift;
use super::{Arc, LineLayout, Pixels, Range, Rc, Row, RowMetrics, SourceRow};
use crate::caret::visual::Visual;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX: usize = 128;
const MIN: usize = MAX / 2;

// Only the directory depends on where a block occurs in this frame.
pub(super) struct Entry {
    first: usize,
    base: usize,
    block: Rc<Block>,
}

struct Block {
    rows: Box<[Kept]>,
    width: Pixels,
}

/// A measured row with what belongs to it wherever later edits place it.
#[derive(Clone)]
pub(super) struct Kept {
    pub row: Row,
    /// Never reused, even by equal text or another pane.
    pub id: u64,
    // A short line needs an index only if some of its glyphs must be arranged
    // into letters. Any other short line is read when painted.
    visual: Option<Rc<Visual>>,
}

impl Kept {
    /// The text is the row without its break. It is only read here.
    pub fn new(row: Row, text: &str) -> Self {
        Self {
            id: Self::fresh(),
            visual: Visual::measured(&row.line, text).map(Rc::new),
            row,
        }
    }

    /// Another row with the same glyphs and their index.
    pub fn again(&self, source: SourceRow) -> Self {
        let mut kept = self.clone();
        kept.id = Self::fresh();
        kept.row.source = source;
        kept
    }

    fn fresh() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
}

pub(super) struct RowRef<'a> {
    pub source: SourceRow,
    pub line: &'a Arc<LineLayout>,
    pub kept: &'a Kept,
}

impl<'a> RowRef<'a> {
    pub fn visual(&self) -> Option<&'a Rc<Visual>> {
        self.kept.visual.as_ref()
    }
}

impl RowMetrics {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    fn block_index(&self, index: usize) -> usize {
        self.blocks.partition_point(|entry| entry.first <= index) - 1
    }

    pub(super) fn owner(&self, byte: usize) -> usize {
        let index = self.blocks.partition_point(|entry| entry.base <= byte) - 1;
        let entry = &self.blocks[index];
        let local = byte - entry.base;
        let rows = &entry.block.rows;
        entry.first + rows.partition_point(|kept| kept.row.source.precedes(local))
    }

    pub(super) fn get(&self, index: usize) -> Option<RowRef<'_>> {
        if index >= self.len {
            return None;
        }
        let entry = &self.blocks[self.block_index(index)];
        let kept = &entry.block.rows[index - entry.first];
        Some(RowRef {
            source: shift(kept.row.source, 0, entry.base)?,
            line: &kept.row.line,
            kept,
        })
    }

    pub(super) fn at(&self, index: usize) -> RowRef<'_> {
        self.get(index).expect("measured row")
    }

    #[cfg(test)]
    pub(super) fn new(rows: Box<[Row]>) -> Self {
        Self::from_rows(rows.into_vec().into_iter())
    }

    /// Without text, every glyph's byte counts as a letter of its own.
    #[cfg(test)]
    pub(super) fn from_rows(rows: impl Iterator<Item = Row>) -> Self {
        Self::from_kept(rows.map(|row| Kept::new(row, "")))
    }

    pub(super) fn from_kept(rows: impl Iterator<Item = Kept>) -> Self {
        let mut metrics = Self::default();
        // Keep enough lookahead to balance the last two blocks without
        // counting breaks in a separate pass over the projection.
        let mut pending = Vec::new();
        for row in rows {
            pending.push(row);
            if pending.len() == MAX + MIN {
                metrics
                    .pack(MAX, pending.drain(..MAX).map(Some))
                    .expect("bounded source rows");
            }
        }
        metrics
            .pack(pending.len(), pending.into_iter().map(Some))
            .expect("bounded source rows");
        metrics
    }

    fn append(&mut self, block: Rc<Block>) -> Option<()> {
        let first = self.len;
        let base = self.bytes;
        self.len = first.checked_add(block.rows.len())?;
        self.bytes = base.checked_add(block.rows.last()?.row.source.next)?;
        self.width = self.width.max(block.width);
        self.blocks.push(Entry { first, base, block });
        Some(())
    }

    // Repack by row lengths. Retained edges and new rows may all have
    // different origins. Distribute rows evenly to avoid a short tail.
    fn pack(
        &mut self,
        mut count: usize,
        mut rows: impl Iterator<Item = Option<Kept>>,
    ) -> Option<()> {
        while count > 0 {
            let blocks = count.div_ceil(MAX);
            let size = count.div_ceil(blocks);
            let mut chunk = Vec::with_capacity(size);
            let mut next = 0;
            let mut width = Pixels::default();
            for _ in 0..size {
                let mut kept = rows.next()??;
                let row = &mut kept.row;
                row.source = shift(row.source, row.source.start, next)?;
                next = row.source.next;
                width = width.max(row.line.width);
                chunk.push(kept);
            }
            self.append(Rc::new(Block {
                rows: chunk.into_boxed_slice(),
                width,
            }))?;
            count -= size;
        }
        rows.next().is_none().then_some(())
    }

    pub(super) fn replace(
        &self,
        range: Range<usize>,
        count: usize,
        rows: impl Iterator<Item = Option<Kept>>,
        bytes: usize,
    ) -> Option<Self> {
        let len = self.len.checked_sub(range.len())?.checked_add(count)?;
        let left = self.block_index(range.start);
        let right = self.block_index(range.end - 1);
        let mut prefix = &self.blocks[..left];
        let mut suffix = &self.blocks[right + 1..];
        let head = &self.blocks[left];
        let tail = &self.blocks[right];
        let before = &head.block.rows[..range.start - head.first];
        let after = &tail.block.rows[range.end - tail.first..];
        let mut seam = before.len().checked_add(count)?.checked_add(after.len())?;

        // One intact neighbor always supplies enough rows, unless this
        // seam already represents the entire document.
        let mut extra_before: &[Kept] = &[];
        let mut extra_after: &[Kept] = &[];
        if (1..MIN).contains(&seam) {
            if let Some(entry) = suffix.split_off_first() {
                extra_after = &entry.block.rows;
            } else if let Some(entry) = prefix.split_off_last() {
                extra_before = &entry.block.rows;
            }
            seam += extra_before.len() + extra_after.len();
        }
        let mut result = Self::default();
        result
            .blocks
            .reserve(prefix.len() + seam.div_ceil(MAX) + suffix.len());
        for entry in prefix {
            result.append(entry.block.clone())?;
        }
        let left_rows = extra_before.iter().chain(before).cloned().map(Some);
        let right_rows = after.iter().chain(extra_after).cloned().map(Some);
        result.pack(seam, left_rows.chain(rows).chain(right_rows))?;
        for entry in suffix {
            result.append(entry.block.clone())?;
        }
        (result.len == len && result.bytes == bytes).then_some(result)
    }
}

#[cfg(test)]
mod tests;
