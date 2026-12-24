use super::{Screen, WindowSessions};
use crate::{
    presentation::{Presenter, TableMove, TableMoveReply, TableMoveWork},
    surface::SurfaceKey,
};
use pell_actions::{OpenId, Rejection};

impl WindowSessions {
    fn move_presenter(&mut self, open: OpenId) -> Result<&mut Presenter, Rejection> {
        if self.active_id() != Some(open) {
            return Err(Rejection::Stale);
        }
        if self.writer() == Some(open) || self.holds_review(open) {
            return Err(Rejection::Busy);
        }
        match self.active_mut() {
            Some(Screen::Example(p)) => Ok(p),
            _ => Err(Rejection::Unavailable),
        }
    }

    /// Select the source in the live grid first. Pass the original hit or keyboard frame.
    pub fn capture_table_move(&mut self, surface: SurfaceKey) -> Result<TableMove, Rejection> {
        self.move_presenter(surface.open)?.capture_move(surface)
    }

    /// Drop on a zero-based final file record. Schedule the returned work off-thread.
    pub fn start_table_move(
        &mut self,
        target: TableMove,
        destination: usize,
    ) -> Result<TableMoveWork, Rejection> {
        self.move_presenter(target.open())?
            .plan_move(target, destination)
    }

    /// Cancel the current gesture or pending drop on Escape, resize or lost capture.
    pub fn cancel_table_move(&mut self) {
        if let Some(Screen::Example(p)) = self.active_mut() {
            p.cancel_move();
        }
    }

    /// Returns false for a byte-identical move. A change requires a fresh table index.
    pub fn deliver_table_move(&mut self, reply: TableMoveReply) -> Result<bool, Rejection> {
        self.move_presenter(reply.open())?.apply_move(reply)
    }
}
