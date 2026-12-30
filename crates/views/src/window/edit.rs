use super::{
    Presenter, Screen, WindowSessions,
    find::{Delivery, Work},
};
use crate::{
    presentation::{
        Direction,
        find::{Case, Find, FindReply, Position, Step},
    },
    surface::{ContentKey, Display},
};
use pell_actions::{
    Edit, EditOutcome, OpenId, Rejection, Snapshot,
    command::{DocumentPort, DocumentText, FindPort, SearchResult},
};

/// State held outside Views. Sample it for the named document on each request.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum HostInput {
    Idle,
    /// Unfinished input, a pending gesture or a mounted decision, even if hidden.
    Held,
}

struct Port<'a> {
    window: &'a mut WindowSessions,
    open: OpenId,
    input: HostInput,
}

impl WindowSessions {
    pub fn document_port(
        &mut self,
        open: OpenId,
        input: HostInput,
    ) -> impl FindPort<
        Case = Case,
        Work = Work<Find>,
        Position = Position,
        Direction = Direction,
        Step = Step,
    > + '_ {
        Port {
            window: self,
            open,
            input,
        }
    }

    pub(super) fn edit_blocked(&self, open: OpenId, table: bool) -> bool {
        self.holds_review(open) || (table && self.writer() == Some(open))
    }
}

impl Port<'_> {
    fn checked_find(&self, delivery: Delivery<Find>) -> Result<(Snapshot, FindReply), Rejection> {
        let reply = self.window.deliver_find(delivery)?;
        let ContentKey::Session(snapshot) = reply.content() else {
            return Err(Rejection::Unavailable);
        };
        if self.snapshot() != Some(snapshot) {
            return Err(Rejection::Stale);
        }
        Ok((snapshot, reply))
    }

    fn presenter(&self) -> Result<&Presenter, Rejection> {
        let (_, screen) = self
            .window
            .items()
            .find(|(id, _)| *id == self.open)
            .ok_or(Rejection::Stale)?;
        match screen {
            Screen::Example(p) => Ok(p),
            Screen::Inspection(_) => Err(Rejection::Unavailable),
        }
    }
}

impl FindPort for Port<'_> {
    type Case = Case;
    type Work = Work<Find>;
    type Position = Position;
    type Direction = Direction;
    type Step = Step;

    fn find_search(
        &self,
        expected: Snapshot,
        query: &str,
        case: Case,
    ) -> Result<Self::Work, Rejection> {
        self.window
            .find_search(self.open, ContentKey::Session(expected), query, case)
    }

    fn deliver_find(&self, delivery: Delivery<Find>) -> Result<SearchResult, Rejection> {
        let (snapshot, reply) = self.checked_find(delivery)?;
        Ok(SearchResult {
            snapshot,
            hidden_rows: reply.hidden_rows(),
            hits: reply.into_hits(),
        })
    }

    fn find_step(
        &self,
        delivery: Delivery<Find>,
        from: &Position,
        direction: Direction,
        wrap: bool,
    ) -> Result<Option<Step>, Rejection> {
        let (_, reply) = self.checked_find(delivery)?;
        reply.step(from, direction, wrap)
    }
}

impl DocumentPort for Port<'_> {
    fn open(&self) -> OpenId {
        self.open
    }

    fn snapshot(&self) -> Option<Snapshot> {
        self.presenter().ok()?.document_snapshot()
    }

    fn read(&self) -> Result<DocumentText, Rejection> {
        self.presenter()?.document_text()
    }

    fn edit(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection> {
        let p = self.presenter()?;
        if expected != p.document_snapshot().ok_or(Rejection::Unavailable)? {
            return Err(Rejection::Stale);
        }
        // Window close collects dirty documents only once.
        let table = p
            .shown()
            .is_some_and(|shown| shown.display == Display::Table);
        if self.window.is_terminal()
            || self.window.workspace.is_closing()
            || self.window.edit_blocked(self.open, table)
            || p.pending_close().is_some()
            || self.input == HostInput::Held
        {
            return Err(Rejection::Busy);
        }
        let Some((_, Screen::Example(p))) = self
            .window
            .workspace
            .iter_mut()
            .find(|(id, _)| *id == self.open)
        else {
            unreachable!("checked document is still borrowed")
        };
        p.edit_document(expected, edit)
    }
}
