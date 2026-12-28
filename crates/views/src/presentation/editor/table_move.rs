use super::{EditTarget, Model, Presenter};
use crate::{
    presentation::files::DraftTarget,
    surface::{
        SurfaceKey,
        table::{IndexKey, MoveInput, clipboard::Targets},
    },
};
use pell_actions::{Edit, Rejection};
use pell_format_tabular::{MoveError, RecordMove, TableEdit, edit_table, move_record};
use std::sync::Weak;

/// Single-use capture of a file record, before drag or keyboard motion.
pub struct TableMove {
    surface: SurfaceKey,
    index: IndexKey,
    edit: EditTarget,
    draft: DraftTarget,
    selected: (usize, usize),
    drag: Option<usize>,
    mutation: Option<TableEdit>,
    token: Weak<()>,
}

pub struct TableMoveWork {
    target: TableMove,
    input: MoveInput,
    bulk: Option<Targets>,
    destination: usize,
}

pub struct TableMoveReply {
    target: TableMove,
    destination: usize,
    plan: Result<Option<RecordMove>, Rejection>,
}

impl TableMove {
    pub(crate) fn open(&self) -> pell_actions::OpenId {
        self.surface.open
    }
}
impl TableMoveReply {
    pub(crate) fn open(&self) -> pell_actions::OpenId {
        self.target.open()
    }
}

impl TableMoveWork {
    /// Run off the input thread. A replacement gesture or retired pane also cancels work.
    pub fn run(mut self, mut canceled: impl FnMut() -> bool) -> Result<TableMoveReply, MoveError> {
        let stopped = || self.target.token.strong_count() == 0 || canceled();
        let file = &self.input.bytes;
        let dialect = self.target.index.dialect;
        let selected = self.target.selected;
        let admission = match (&self.target.mutation, self.bulk) {
            (Some(TableEdit::Replace(text)), _) if text.len() > pell_actions::EDITABLE_LIMIT => {
                Err(Rejection::TooLarge)
            }
            (Some(TableEdit::ReplaceCells(cells)), targets) => targets
                .ok_or(Rejection::Unavailable)
                .and_then(|targets| targets.check(cells)),
            _ => Ok(()),
        };
        let plan = if let Err(error) = admission {
            Err(error)
        } else {
            let result = match &self.target.mutation {
                Some(edit) => edit_table(file, dialect, selected, edit, stopped),
                None => move_record(file, dialect, selected.0, self.destination, stopped),
            };
            match result {
                Ok(plan) => Ok(plan),
                Err(MoveError::InvalidIndex)
                    if matches!(self.target.mutation, Some(TableEdit::ReplaceCells(_))) =>
                {
                    Err(Rejection::InvalidRange)
                }
                // Deliver a refusal through the same freshness checks as an edit.
                Err(MoveError::ChangedBoundaries | MoveError::Incomplete(_)) => {
                    Err(Rejection::Unavailable)
                }
                Err(error) => return Err(error),
            }
        };
        // History needs only the operation kind. Drop potentially many
        // strings here instead of on the input thread.
        if let Some(TableEdit::ReplaceCells(cells)) = &mut self.target.mutation {
            drop(std::mem::take(cells));
        }
        Ok(TableMoveReply {
            target: self.target,
            destination: self.destination,
            plan,
        })
    }
}

impl Presenter {
    fn move_target(
        &self,
        surface: SurfaceKey,
        mutation: Option<&TableEdit>,
        drag: Option<usize>,
        destination: Option<usize>,
    ) -> Result<(IndexKey, EditTarget, (usize, usize)), Rejection> {
        let Model::Editor(e) = &self.0 else {
            return Err(Rejection::Unavailable);
        };
        let grid = self.table(surface.open).ok_or(Rejection::Stale)?;
        let edit = e.edit_target();
        if grid.surface_key() != surface || edit.snapshot != e.session.actions.snapshot() {
            return Err(Rejection::Stale);
        }
        if e.close.is_some()
            || e.pane.composition.is_some()
            || e.pane.source.preedit(&e.session.actions).is_some()
            || if mutation.is_some() {
                grid.edits_locked()
            } else {
                grid.moves_locked()
            }
        {
            return Err(Rejection::Unavailable);
        }
        if grid.index().records() == 0 {
            return Err(Rejection::Unavailable);
        }
        let rows = grid.index().records();
        let columns = grid.index().columns();
        let first = usize::from(grid.header());
        let current = grid
            .selected
            .unwrap_or((grid.file_record(0).unwrap_or(0), 0));
        let target = |cell| Ok((grid.index_key(), edit, cell));
        let selected = match mutation {
            Some(TableEdit::InsertRow { anchor, after }) => {
                if grid.display_row(*anchor).is_none() || (*anchor < first && !after) {
                    return Err(Rejection::InvalidRange);
                }
                return target((*anchor + usize::from(*after), 0));
            }
            Some(TableEdit::DeleteRow(row)) => {
                if rows < 2 || *row < first || grid.display_row(*row).is_none() {
                    return Err(Rejection::InvalidRange);
                }
                return target((*row, current.1));
            }
            Some(TableEdit::InsertColumn(c)) => {
                if *c > columns {
                    return Err(Rejection::InvalidRange);
                }
                return target((if grid.header() { 0 } else { current.0 }, *c));
            }
            Some(TableEdit::DeleteColumn(c)) => {
                if columns < 2 || *c >= columns {
                    return Err(Rejection::InvalidRange);
                }
                return target((current.0, *c));
            }
            Some(TableEdit::AppendRow) => {
                return Ok((grid.index_key(), edit, (grid.index().records(), 0)));
            }
            Some(TableEdit::AppendColumn) => {
                return Ok((
                    grid.index_key(),
                    edit,
                    (grid.file_record(0).unwrap_or(0), grid.index().columns()),
                ));
            }
            None => drag
                .map(|record| (record, 0))
                .or(grid.selected)
                .ok_or(Rejection::Unavailable)?,
            _ => grid.selected.ok_or(Rejection::Unavailable)?,
        };
        if matches!(mutation, Some(TableEdit::ReplaceCells(_))) && selected.0 < first {
            return Err(Rejection::InvalidRange);
        }
        if mutation.is_some() && grid.display_row(selected.0).is_none() {
            return Err(Rejection::Unavailable);
        }
        let movable = usize::from(mutation.is_none() && grid.header())..grid.index().records();
        if !movable.contains(&selected.0)
            || selected.1 >= grid.index().columns()
            || destination.is_some_and(|row| !movable.contains(&row))
        {
            return Err(Rejection::InvalidRange);
        }
        Ok((grid.index_key(), edit, selected))
    }

    pub(crate) fn capture_move(
        &mut self,
        surface: SurfaceKey,
        mutation: Option<TableEdit>,
        drag: Option<usize>,
    ) -> Result<TableMove, Rejection> {
        let (index, edit, selected) = self.move_target(surface, mutation.as_ref(), drag, None)?;
        let draft = self.draft_target().ok_or(Rejection::Unavailable)?;
        let Model::Editor(e) = &mut self.0 else {
            unreachable!()
        };
        let token = e.pane.table.as_mut().expect("checked grid").capture_move();
        Ok(TableMove {
            surface,
            index,
            edit,
            draft,
            selected,
            drag,
            mutation,
            token,
        })
    }

    pub(crate) fn cancel_move(&mut self) {
        if let Model::Editor(e) = &mut self.0
            && let Some(table) = &mut e.pane.table
        {
            table.cancel_move();
        }
    }

    fn check_move(&self, target: &TableMove, destination: usize) -> Result<(), Rejection> {
        if target.token.strong_count() == 0
            || !self.accepts_target(&target.draft)
            || self.move_target(
                target.surface,
                target.mutation.as_ref(),
                target.drag,
                Some(destination),
            )? != (target.index, target.edit, target.selected)
        {
            return Err(Rejection::Stale);
        }
        Ok(())
    }

    pub(crate) fn plan_edit(
        &mut self,
        surface: SurfaceKey,
        edit: TableEdit,
        busy: bool,
    ) -> Result<TableMoveWork, Rejection> {
        // A busy refusal must not retire an already accepted edit.
        self.move_target(surface, Some(&edit), None, None)?;
        let input = self.move_input(busy)?;
        let bulk = matches!(edit, TableEdit::ReplaceCells(_)).then(|| {
            self.table(surface.open)
                .expect("checked grid")
                .bulk_targets()
        });
        let target = self.capture_move(surface, Some(edit), None)?;
        Ok(TableMoveWork {
            destination: target.selected.0,
            bulk,
            target,
            input,
        })
    }

    fn move_input(&mut self, busy: bool) -> Result<MoveInput, Rejection> {
        let Model::Editor(e) = &mut self.0 else {
            unreachable!()
        };
        if busy {
            Err(Rejection::Busy)
        } else {
            e.pane.table.as_ref().expect("checked grid").move_input()
        }
        .inspect_err(|&error| e.report_edit_failure(error))
    }

    pub(crate) fn plan_move(
        &mut self,
        target: TableMove,
        destination: usize,
        busy: bool,
    ) -> Result<TableMoveWork, Rejection> {
        self.check_move(&target, destination)?;
        let input = self.move_input(busy)?;
        Ok(TableMoveWork {
            target,
            input,
            bulk: None,
            destination,
        })
    }

    pub(crate) fn apply_move(
        &mut self,
        reply: TableMoveReply,
        busy: bool,
    ) -> Result<bool, Rejection> {
        let TableMoveReply {
            target,
            destination,
            plan,
        } = reply;
        self.check_move(&target, destination)?;
        let Model::Editor(e) = &mut self.0 else {
            unreachable!()
        };
        let Some(plan) = plan.inspect_err(|&error| e.report_edit_failure(error))? else {
            return Ok(false);
        };
        if busy {
            e.report_edit_failure(Rejection::Busy);
            return Err(Rejection::Busy);
        }
        // The index includes the immutable BOM. Session coordinates never do.
        let prefix = e.session.prefix().len();
        let body = |offset: usize| offset.checked_sub(prefix).ok_or(Rejection::InvalidRange);
        let range = body(plan.range.start)?..body(plan.range.end)?;
        let value = std::str::from_utf8(&plan.replacement).map_err(|_| Rejection::InvalidRange)?;
        // Session::apply checks replacement admission against the captured revision.
        let outcome = e
            .session
            .actions
            .apply(target.edit.snapshot, Edit::Replace { range, value })
            .inspect_err(|&error| e.report_edit_failure(error))?;
        if let Some(edit) = &target.mutation {
            e.pane.table.as_mut().expect("checked grid").edited_cells(
                outcome.snapshot(),
                edit,
                target.selected,
            );
        }
        e.pane
            .observe(&outcome)
            .expect("checked pane observes its own move");
        if target.mutation.is_none() {
            let table = e.pane.table.as_mut().expect("checked grid");
            if let Some(from) = target.drag {
                table.dragged(target.index, from, destination);
            } else {
                table.select_moved(destination, target.selected.1);
            }
        }
        Ok(true)
    }
}
