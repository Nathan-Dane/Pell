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
        let bytes = self.index.bytes.to_vec();
        let offsets = self.index.offsets.clone();
        let key = self.index.key;
        let selection = self.selection();
        let mapping = self.order().map(|_| {
            (0..self.index.records())
                .map(|r| self.display_row(r))
                .collect::<Vec<_>>()
        });
        move || {
            let index = TableIndex {
                bytes: &bytes,
                offsets,
                key,
            };
            let mut fields = Vec::new();
            let mut count = Impact::default();
            for record in 0..index.records() {
                let (body, at) = index.record(record, &mut fields).ok()?;
                let display = mapping.as_ref().map_or(Some(record), |m| m[record]);
                for (i, f) in fields.iter().enumerate() {
                    let selected = !count.selection_filled
                        && display.is_some_and(|r| selection.contains(r, i));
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
            }
            Some(count)
        }
    }
}
