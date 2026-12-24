use super::{EditTarget, Model, Presenter};
use crate::{
    presentation::files::DraftTarget,
    surface::{
        SurfaceKey,
        table::{IndexKey, MoveInput},
    },
};
use pell_actions::{Edit, Rejection};
use pell_format_tabular::{MoveError, RecordMove, move_record};
use std::sync::Weak;

/// Single-use capture of the selected file record, before drag or keyboard motion.
pub struct TableMove {
    surface: SurfaceKey,
    index: IndexKey,
    edit: EditTarget,
    draft: DraftTarget,
    selected: (usize, usize),
    token: Weak<()>,
}

pub struct TableMoveWork {
    target: TableMove,
    input: MoveInput,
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
    pub fn run(self, mut canceled: impl FnMut() -> bool) -> Result<TableMoveReply, MoveError> {
        let plan = match move_record(
            &self.input.bytes,
            self.target.index.dialect,
            self.target.selected.0,
            self.destination,
            || self.target.token.strong_count() == 0 || canceled(),
        ) {
            Ok(plan) => Ok(plan),
            // Deliver a refused replacement through the same freshness checks as an edit.
            Err(MoveError::ChangedBoundaries | MoveError::Incomplete(_)) => {
                Err(Rejection::Unavailable)
            }
            Err(error) => return Err(error),
        };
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
            || grid.moves_locked()
        {
            return Err(Rejection::Unavailable);
        }
        let selected = grid.selected.ok_or(Rejection::Unavailable)?;
        let movable = usize::from(grid.header())..grid.display_rows();
        if !movable.contains(&selected.0)
            || selected.1 >= grid.index().columns()
            || destination.is_some_and(|row| !movable.contains(&row))
        {
            return Err(Rejection::InvalidRange);
        }
        Ok((grid.index_key(), edit, selected))
    }

    pub(crate) fn capture_move(&mut self, surface: SurfaceKey) -> Result<TableMove, Rejection> {
        let (index, edit, selected) = self.move_target(surface, None)?;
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
            || self.move_target(target.surface, Some(destination))?
                != (target.index, target.edit, target.selected)
        {
            return Err(Rejection::Stale);
        }
        Ok(())
    }

    pub(crate) fn plan_move(
        &mut self,
        target: TableMove,
        destination: usize,
        busy: bool,
    ) -> Result<TableMoveWork, Rejection> {
        self.check_move(&target, destination)?;
        let Model::Editor(e) = &mut self.0 else {
            unreachable!()
        };
        let input = if busy {
            Err(Rejection::Busy)
        } else {
            e.pane.table.as_ref().expect("checked grid").move_input()
        }
        .inspect_err(|&error| e.report_edit_failure(error))?;
        Ok(TableMoveWork {
            target,
            input,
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
        e.pane
            .observe(&outcome)
            .expect("checked pane observes its own move");
        e.pane
            .table
            .as_mut()
            .expect("checked grid")
            .select_moved(destination, target.selected.1);
        Ok(true)
    }
}
