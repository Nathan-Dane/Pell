//! Directed selections attached to one shared editing session.
use pell_actions::{Delta, Edit, EditOutcome, Rejection, Session, Snapshot};
pub use pell_navigation::{Affinity, Anchor};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub anchor: Anchor,
    pub head: Anchor,
}

impl Selection {
    pub fn caret(head: Anchor) -> Self {
        Self { anchor: head, head }
    }

    fn normalized(self) -> Self {
        if self.anchor.byte == self.head.byte {
            Self::caret(self.head)
        } else {
            self
        }
    }

    fn remap(self, delta: &Delta) -> Result<Self, Rejection> {
        let anchor = self.anchor.remap(delta)?;
        let head = self.head.remap(delta)?;
        // Opposing affinities inside a replacement can cross. The moving
        // end determines the single caret in that case and on coincidence.
        if anchor.byte.cmp(&head.byte) != self.anchor.byte.cmp(&self.head.byte) {
            return Ok(Self::caret(head));
        }
        Ok(Self { anchor, head })
    }
}

/// Captured when queuing input. A live target keeps its pane identity unique.
#[derive(Clone)]
pub struct Target {
    pane: Arc<()>,
    generation: u64,
    snapshot: Snapshot,
}

pub struct Pane {
    target: Target,
    selection: Selection,
}

impl Pane {
    pub fn new(session: &Session) -> Self {
        Self {
            target: Target {
                pane: Arc::new(()),
                generation: 0,
                snapshot: session.snapshot(),
            },
            selection: Selection::caret(Anchor {
                byte: 0,
                affinity: Affinity::After,
            }),
        }
    }

    pub fn target(&self) -> Target {
        self.target.clone()
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn select(&mut self, session: &Session, selection: Selection) -> Result<(), Rejection> {
        if self.target.snapshot != session.snapshot() {
            return Err(Rejection::Stale);
        }
        let text = session.document().content();
        selection.anchor.check(text)?;
        selection.head.check(text)?;
        let selection = selection.normalized();
        if self.selection != selection {
            self.target.generation = self
                .target
                .generation
                .checked_add(1)
                .ok_or(Rejection::RevisionExhausted)?;
            self.selection = selection;
        }
        Ok(())
    }

    /// Apply once and place the initiating caret after the inserted text.
    pub fn replace(
        &mut self,
        session: &mut Session,
        target: &Target,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        if !Arc::ptr_eq(&target.pane, &self.target.pane)
            || target.generation != self.target.generation
            || target.snapshot != self.target.snapshot
        {
            return Err(Rejection::Stale);
        }
        let a = self.selection.anchor.byte;
        let b = self.selection.head.byte;
        let outcome = session.apply(
            target.snapshot,
            Edit::Replace {
                range: a.min(b)..a.max(b),
                value,
            },
        )?;
        if let Some(delta) = outcome.delta() {
            self.selection = Selection::caret(Anchor {
                byte: delta.new.end,
                affinity: Affinity::After,
            });
            self.target.snapshot = outcome.snapshot();
        }
        Ok(outcome)
    }

    /// Deliver each accepted change in order, including undo and redo.
    pub fn observe(&mut self, outcome: &EditOutcome) -> Result<(), Rejection> {
        if self.target.snapshot != outcome.before() {
            return Err(Rejection::Stale);
        }
        if let Some(delta) = outcome.delta() {
            self.selection = self.selection.remap(delta)?;
            self.target.snapshot = outcome.snapshot();
        }
        Ok(())
    }
}
