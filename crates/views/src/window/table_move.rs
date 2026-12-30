use super::{GridState, Screen, TablePane, WindowSessions};
use crate::{
    presentation::{
        Presenter, TableEdit, TableMove, TableMoveReply, TableMoveWork, table_tools::menu::Intent,
    },
    surface::SurfaceKey,
};
use pell_actions::{OpenId, Rejection};

impl WindowSessions {
    /// Recheck the originating surface before dispatch and after asynchronous work.
    /// Selection-specific validation remains with the operation.
    pub fn table_intent_authority(
        &self,
        surface: SurfaceKey,
        intent: Intent,
    ) -> Result<(), Rejection> {
        match intent {
            Intent::Copy | Intent::Order(..) => self.current_table_grid(surface).map(|_| ()),
            Intent::Cut | Intent::Clear | Intent::Paste | Intent::Rename(_) => {
                self.table_edit_authority(surface)
            }
        }
    }

    /// Undo and Redo act on document history even when the current index
    /// stopped early or a new display order is pending.
    pub fn table_history_authority(&self, surface: SurfaceKey) -> Result<(), Rejection> {
        self.table_editor(surface.open)?;
        self.current_table_grid(surface).map(|_| ())
    }

    /// The window owns writer and review admission. The current grid also
    /// needs a complete index and a settled projection for cell edits.
    pub fn table_edit_authority(&self, surface: SurfaceKey) -> Result<(), Rejection> {
        self.table_editor(surface.open)?;
        if self.current_table_grid(surface)?.edits_locked() {
            return Err(Rejection::Unavailable);
        }
        Ok(())
    }

    fn current_table_grid(
        &self,
        surface: SurfaceKey,
    ) -> Result<GridState<'_, &TablePane>, Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        if self.active_id() != Some(surface.open) {
            return Err(Rejection::Stale);
        }
        self.active()
            .and_then(|screen| screen.table(surface.open))
            .filter(|grid| grid.surface_key() == surface)
            .ok_or(Rejection::Stale)
    }

    fn table_editor(&self, open: OpenId) -> Result<(), Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        if self.active_id() != Some(open) {
            return Err(Rejection::Stale);
        }
        let Some(Screen::Example(p)) = self.active() else {
            return Err(Rejection::Unavailable);
        };
        if self.edit_blocked(open, true) {
            return Err(Rejection::Busy);
        }
        if !p.can_capture_draft() {
            return Err(Rejection::Unavailable);
        }
        Ok(())
    }

    fn move_presenter(&mut self, open: OpenId) -> Result<(&mut Presenter, bool), Rejection> {
        // Preserve the presenter's stale-target checks and busy feedback.
        let busy = match self.table_editor(open) {
            Ok(()) => false,
            Err(Rejection::Busy) => true,
            Err(error) => return Err(error),
        };
        match self.active_mut() {
            Some(Screen::Example(p)) => Ok((p, busy)),
            _ => Err(Rejection::Unavailable),
        }
    }

    /// Capture the active cell for a keyboard move.
    pub fn capture_table_move(&mut self, surface: SurfaceKey) -> Result<TableMove, Rejection> {
        self.capture_row(surface, None)
    }

    /// The grip identifies a file row independently of the active cell.
    pub fn capture_table_drag(
        &mut self,
        surface: SurfaceKey,
        record: usize,
    ) -> Result<TableMove, Rejection> {
        self.capture_row(surface, Some(record))
    }

    fn capture_row(
        &mut self,
        surface: SurfaceKey,
        drag: Option<usize>,
    ) -> Result<TableMove, Rejection> {
        let (presenter, busy) = self.move_presenter(surface.open)?;
        if busy {
            return Err(Rejection::Busy);
        }
        presenter.capture_move(surface, None, drag)
    }

    /// Schedule against the current file selection and deliver via `deliver_table_move`.
    pub fn start_table_edit(
        &mut self,
        surface: SurfaceKey,
        edit: TableEdit,
    ) -> Result<TableMoveWork, Rejection> {
        let (presenter, busy) = self.move_presenter(surface.open)?;
        presenter.plan_edit(surface, edit, busy)
    }

    /// Drop on a zero-based final file record. Schedule the returned work off-thread.
    pub fn start_table_move(
        &mut self,
        target: TableMove,
        destination: usize,
    ) -> Result<TableMoveWork, Rejection> {
        let (presenter, busy) = self.move_presenter(target.open())?;
        presenter.plan_move(target, destination, busy)
    }

    /// Cancel the current gesture or pending drop on Escape, resize or lost capture.
    pub fn cancel_table_move(&mut self) {
        if self.is_terminal() {
            return;
        }
        // Focus loss and resize also retire pointer capture. Starting a
        // gesture already took input authority through move_presenter.
        if let Some(Screen::Example(p)) = self.workspace.active_mut() {
            p.cancel_move();
        }
    }

    /// Returns false for a byte-identical edit. A change requires a fresh table index.
    pub fn deliver_table_move(&mut self, reply: TableMoveReply) -> Result<bool, Rejection> {
        let (presenter, busy) = self.move_presenter(reply.open())?;
        presenter.apply_move(reply, busy)
    }
}
