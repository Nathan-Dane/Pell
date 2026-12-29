//! Reversible pane metadata for the document's history steps. No file bytes
//! or independent undo commands live here.
use super::{TablePane, order::Projection};
use pell_actions::HistoryCommand;
use pell_format_tabular::TableEdit;
use std::{collections::BTreeMap, sync::Arc};
mod packed;
use packed::{Cache, Packed};

type Cell = (usize, usize);

#[derive(Default)]
pub(super) struct Changes {
    depth: i64,
    last_step: i64,
    cache: Cache,
    steps: BTreeMap<i64, Step>,
}

struct Step {
    selection: Option<Cell>,
    change: Change,
    retired_projection: Option<Packed>,
}

enum Change {
    Cells,
    Row {
        record: usize,
        insert: bool,
        rank: Option<usize>,
    },
    Column {
        column: usize,
        insert: bool,
        width: Option<f32>,
        pinned: bool,
        retired: Option<Packed>,
    },
    Source(Option<Packed>),
}

impl Changes {
    pub(super) fn advance(&mut self, pane: &mut TablePane, edit: Option<(&TableEdit, Cell)>) {
        self.depth += 1;
        if self
            .steps
            .last_key_value()
            .is_some_and(|(&key, _)| key >= self.depth)
        {
            drop(self.steps.split_off(&self.depth));
        }
        let selection = pane.cursor.selected;
        let mut change = match edit {
            None if pane.projection.is_none() => return,
            None => Change::Source(None),
            Some((TableEdit::Replace(_) | TableEdit::ReplaceCells(_), _)) => Change::Cells,
            Some((
                edit @ (TableEdit::AppendRow
                | TableEdit::InsertRow { .. }
                | TableEdit::DeleteRow(_)),
                (record, _),
            )) => {
                let rank = pane.projection.as_ref().map(|p| match edit {
                    TableEdit::InsertRow {
                        anchor: 0,
                        after: true,
                    } if pane.header => 0,
                    TableEdit::InsertRow { anchor, after } => {
                        p.rows[*anchor].expect("visible anchor") + usize::from(*after)
                    }
                    _ => p.records.len(),
                });
                Change::Row {
                    record,
                    insert: !matches!(edit, TableEdit::DeleteRow(_)),
                    rank,
                }
            }
            Some((edit, (_, column))) => Change::Column {
                column,
                insert: !matches!(edit, TableEdit::DeleteColumn(_)),
                width: None,
                pinned: column < pane.requested_pins,
                retired: None,
            },
        };
        if let Some((_, cell)) = edit {
            pane.follow_source = false;
            pane.set_selected(Some(cell));
        }
        change.apply(pane, true, &mut self.cache);
        self.last_step = self.depth;
        self.steps.insert(
            self.depth,
            Step {
                selection,
                change,
                retired_projection: None,
            },
        );
    }

    // The rebuilt index determines whether removing a ragged row also
    // removed a projected column. Keep the transformed ranks until reversal.
    pub(super) fn reconcile_order(&mut self, pane: &mut TablePane, columns: usize) {
        if pane
            .projection
            .as_ref()
            .is_some_and(|p| !p.order.fits(columns))
        {
            let retired = pane.projection.take();
            if let Some(step) = self.steps.get_mut(&self.last_step) {
                step.retired_projection = retired.map(|p| self.cache.pack(p));
            }
        }
    }

    pub(super) fn travel(&mut self, pane: &mut TablePane, command: HistoryCommand) {
        if command == HistoryCommand::Redo {
            self.depth += 1;
        }
        self.last_step = self.depth;
        if let Some(step) = self.steps.get_mut(&self.depth) {
            if let Some(saved) = step.retired_projection.take() {
                pane.projection = Some(saved.restore());
            }
            let previous = pane.cursor.selected;
            step.change.apply(pane, false, &mut self.cache);
            if !matches!(step.change, Change::Source(_)) {
                pane.set_selected(step.selection);
                step.selection = previous;
            }
        } else {
            pane.projection = None;
        }
        if command == HistoryCommand::Undo {
            self.depth -= 1;
        }
    }
}

impl Change {
    fn apply(&mut self, pane: &mut TablePane, initial: bool, cache: &mut Cache) {
        match self {
            Self::Source(saved) => {
                let next = pane.projection.take().map(|p| cache.pack(p));
                pane.projection = saved.take().map(Packed::restore);
                *saved = next;
            }
            Self::Cells => {}
            Self::Row {
                record,
                insert,
                rank,
            } => {
                if let Some(p) = &mut pane.projection {
                    let records = Arc::make_mut(&mut p.records);
                    if *insert {
                        for id in records.iter_mut() {
                            if *id >= *record {
                                *id += 1;
                            }
                        }
                        p.rows.insert(*record, None);
                        let at = rank.unwrap_or(records.len()).min(records.len());
                        records.insert(at, *record);
                    } else {
                        *rank = p.rows.remove(*record);
                        if let Some(at) = *rank {
                            records.remove(at);
                        }
                        for id in records.iter_mut() {
                            if *id > *record {
                                *id -= 1;
                            }
                        }
                        if initial {
                            let column = pane.cursor.selected.expect("deletion target").1;
                            let at = rank.unwrap_or(0);
                            let next = records[at..]
                                .iter()
                                .chain(records[..at].iter().rev())
                                .copied()
                                .find(|&id| !pane.header || id != 0)
                                .or(pane.header.then_some(0));
                            pane.cursor.selected = next.map(|id| (id, column));
                        }
                    }
                    for (i, &id) in records.iter().enumerate() {
                        p.rows[id] = Some(i);
                    }
                }
                *insert = !*insert;
            }
            Self::Column {
                column,
                insert,
                width,
                pinned,
                retired,
            } => {
                let c = *column;
                let widths = &mut pane.column_widths;
                if *insert {
                    if width.is_some() || !widths.is_empty() {
                        widths.resize(widths.len().max(c), None);
                        widths.insert(c, *width);
                    }
                    if *pinned {
                        pane.requested_pins = pane.requested_pins.saturating_add(1);
                    }
                } else {
                    *width = if c < widths.len() {
                        widths.remove(c)
                    } else {
                        None
                    };
                    *pinned = c < pane.requested_pins;
                    if *pinned {
                        pane.requested_pins -= 1;
                    }
                }
                if let Some(saved) = retired.take() {
                    pane.projection = Some(saved.restore());
                } else if let Some(p) = &mut pane.projection {
                    // Ranks and membership were computed together. Losing
                    // either key invalidates the entire projected order.
                    if !*insert
                        && (p.order.sort.is_some_and(|(key, _)| key == c)
                            || p.order.filter.as_ref().is_some_and(|(key, _)| *key == c))
                    {
                        *retired = pane.projection.take().map(|p| cache.pack(p));
                    } else {
                        let order = Arc::make_mut(&mut p.order);
                        shift(&mut order.sort, c, *insert);
                        shift(&mut order.filter, c, *insert);
                    }
                }
                *insert = !*insert;
            }
        }
    }
}

fn shift<T>(key: &mut Option<(usize, T)>, column: usize, insert: bool) {
    if let Some((index, _)) = key {
        if insert && *index >= column {
            *index += 1;
        } else if !insert && *index > column {
            *index -= 1;
        }
    }
}
