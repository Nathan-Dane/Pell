use super::{Presenter, Screen, WindowSessions};
use crate::surface::Display;
use pell_actions::{
    Edit, EditOutcome, OpenId, Rejection, Snapshot,
    command::{DocumentPort, DocumentText},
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
    pub fn document_port(&mut self, open: OpenId, input: HostInput) -> impl DocumentPort + '_ {
        Port {
            window: self,
            open,
            input,
        }
    }

    pub(super) fn edit_blocked(&self, open: OpenId, p: &Presenter, table: bool) -> bool {
        self.holds_review(open)
            || p.pending_close().is_some()
            || (table && self.writer() == Some(open))
    }
}

impl Port<'_> {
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
        if self.window.workspace.is_closing()
            || self.window.edit_blocked(self.open, p, table)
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
