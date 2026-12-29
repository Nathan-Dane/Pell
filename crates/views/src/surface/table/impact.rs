use super::*;

/// Counts include nonempty fields outside the current projection.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Impact {
    pub row: usize,
    pub column: usize,
    pub hidden: usize,
    pub selection_filled: bool,
}

impl<S: Deref<Target = TablePane>> GridState<'_, S> {
    /// Copy the bounded input now, then count off the event thread. Only the
    /// menu for this same revision and projection may accept the result.
    pub fn deletion_impact(
        &self,
        row: Option<usize>,
        column: usize,
    ) -> impl FnOnce() -> Option<Impact> + Send + 'static + use<S> {
        self.cancellable_impact(row, column, || false)
    }

    pub fn cancellable_impact<C: Fn() -> bool + Send + 'static>(
        &self,
        row: Option<usize>,
        column: usize,
        cancelled: C,
    ) -> impl FnOnce() -> Option<Impact> + Send + 'static + use<S, C> {
        let bytes = std::sync::Arc::clone(&self.index.bytes);
        let offsets = self.index.offsets.clone();
        let key = self.index.key;
        let selection = self.selection();
        let projected = self.state.projection.as_ref().map(|p| p.records.clone());
        let header = self.header();
        move || {
            if cancelled() {
                return None;
            }
            let index = TableIndex {
                bytes: std::borrow::Cow::Borrowed(&bytes),
                offsets,
                key,
            };
            let mut fields = Vec::new();
            let mut count = Impact::default();
            // Sweep non-overlapping rectangles in display order. At a shared
            // boundary remove the ending interval before adding its successor.
            let mut events = std::collections::BTreeSet::new();
            for r in selection.rectangles() {
                if cancelled() {
                    return None;
                }
                events.insert((r.rows.start, true, r.columns.start, r.columns.end));
                events.insert((r.rows.end, false, r.columns.start, r.columns.end));
            }
            let mut events = events.into_iter().peekable();
            let mut active = std::collections::BTreeMap::new();
            let mut visit = |record, display: Option<usize>| {
                if cancelled() {
                    return None;
                }
                if let Some(r) = display {
                    while let Some((_, add, start, end)) = events.next_if(|e| e.0 <= r) {
                        if cancelled() {
                            return None;
                        }
                        if add {
                            active.insert(start, end);
                        } else {
                            active.remove(&start);
                        }
                    }
                }
                let (body, at) = index.record(record, &mut fields).ok()?;
                for (i, f) in fields.iter().enumerate() {
                    let selected = !count.selection_filled
                        && display.is_some()
                        && active
                            .range(..=i)
                            .next_back()
                            .is_some_and(|(_, end)| i < *end);
                    if (selected || i == column || Some(record) == row)
                        && !value(body, at, f, key.dialect).ok()?.is_empty()
                    {
                        count.selection_filled |= selected;
                        if Some(record) == row {
                            count.row += 1;
                        }
                        if i == column {
                            count.column += 1;
                            if display.is_none() {
                                count.hidden += 1;
                            }
                        }
                    }
                }
                Some(())
            };
            if let Some(records) = projected {
                let mut seen = vec![false; index.records()];
                let visible = (0..usize::from(header && !seen.is_empty()))
                    .chain(records.iter().copied().filter(|&id| !header || id != 0));
                for (rank, id) in visible.enumerate() {
                    seen[id] = true;
                    visit(id, Some(rank))?;
                }
                for (id, shown) in seen.into_iter().enumerate() {
                    if !shown {
                        visit(id, None)?;
                    }
                }
            } else {
                for id in 0..index.records() {
                    visit(id, Some(id))?;
                }
            }
            Some(count)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::presentation::gallery_table::example;
    #[test]
    fn cancellation_stops_an_active_count() {
        let grid = example();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let work = grid.cancellable_impact(None, 0, move || {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2
        });
        assert!(work().is_none());
    }
}
