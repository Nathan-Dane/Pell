//! Directed selections and transient composition in a shared editing session.
mod commands;

pub use commands::{CommandError, Direction};
use pell_actions::{Delta, Edit, EditOutcome, Rejection, Session, Snapshot};
pub use pell_navigation::{Affinity, Anchor};
use std::ops::Range;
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

    fn range(self) -> Range<usize> {
        let a = self.anchor.byte;
        let b = self.head.byte;
        a.min(b)..a.max(b)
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

/// Keep the original target alive with a distinct identity for each start.
#[derive(Clone)]
pub struct Composition(Arc<Target>);

pub struct Preedit {
    composition: Composition,
    text: String,
    selection: Selection,
}

impl Preedit {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Directed UTF-8 byte offsets relative to the marked text.
    pub fn selection(&self) -> Selection {
        self.selection
    }
}

pub struct Pane {
    target: Target,
    selection: Selection,
    preedit: Option<Preedit>,
}

impl Pane {
    pub fn new(session: &Session) -> Self {
        Self {
            preedit: None,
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

    pub(crate) fn selection_target(&self) -> (Snapshot, u64) {
        (self.target.snapshot, self.target.generation)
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
            self.preedit = None;
        }
        Ok(())
    }

    fn check_target(&self, session: &Session, target: &Target) -> Result<(), Rejection> {
        if !Arc::ptr_eq(&target.pane, &self.target.pane)
            || target.generation != self.target.generation
            || target.snapshot != self.target.snapshot
            || target.snapshot != session.snapshot()
        {
            return Err(Rejection::Stale);
        }
        Ok(())
    }

    /// The mark overlays the pane selection only while its snapshot is current.
    pub fn preedit(&self, session: &Session) -> Option<&Preedit> {
        self.preedit
            .as_ref()
            .filter(|_| self.target.snapshot == session.snapshot())
    }

    pub fn begin_composition(
        &mut self,
        session: &Session,
        target: &Target,
    ) -> Result<Composition, Rejection> {
        self.check_target(session, target)?;
        if self.preedit.is_some() {
            return Err(Rejection::Stale);
        }
        let composition = Composition(Arc::new(target.clone()));
        self.preedit = Some(Preedit {
            composition: composition.clone(),
            text: String::new(),
            selection: Selection::caret(Anchor {
                byte: 0,
                affinity: Affinity::After,
            }),
        });
        Ok(composition)
    }

    fn active(
        &mut self,
        session: &Session,
        composition: &Composition,
    ) -> Result<&mut Preedit, Rejection> {
        self.check_target(session, &composition.0)?;
        self.preedit
            .as_mut()
            .filter(|mark| Arc::ptr_eq(&mark.composition.0, &composition.0))
            .ok_or(Rejection::Stale)
    }

    pub fn update_composition(
        &mut self,
        session: &Session,
        composition: &Composition,
        text: &str,
        selection: Selection,
    ) -> Result<(), Rejection> {
        let mark = self.active(session, composition)?;
        if !text.is_char_boundary(selection.anchor.byte)
            || !text.is_char_boundary(selection.head.byte)
        {
            return Err(Rejection::InvalidRange);
        }
        text.clone_into(&mut mark.text);
        mark.selection = selection.normalized();
        Ok(())
    }

    pub fn cancel_composition(
        &mut self,
        session: &Session,
        composition: &Composition,
    ) -> Result<(), Rejection> {
        self.active(session, composition)?;
        self.preedit = None;
        Ok(())
    }

    pub fn commit_composition(
        &mut self,
        session: &mut Session,
        composition: &Composition,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        self.active(session, composition)?;
        let outcome = self.replace(session, &composition.0, value)?;
        // Even an identical commit ends this composition.
        self.preedit = None;
        Ok(outcome)
    }

    /// Apply once and place the initiating caret after the inserted text.
    pub fn replace(
        &mut self,
        session: &mut Session,
        target: &Target,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        self.replace_range(session, target, self.selection.range(), value)
    }

    fn replace_range(
        &mut self,
        session: &mut Session,
        target: &Target,
        range: Range<usize>,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        self.check_target(session, target)?;
        let outcome = session.apply(target.snapshot, Edit::Replace { range, value })?;
        if let Some(delta) = outcome.delta() {
            self.selection = Selection::caret(Anchor {
                byte: delta.new.end,
                affinity: Affinity::After,
            });
            self.target.snapshot = outcome.snapshot();
            self.preedit = None;
        }
        Ok(outcome)
    }

    /// Deliver each accepted change in order, including undo and redo.
    pub fn observe(&mut self, outcome: &EditOutcome) -> Result<(), Rejection> {
        self.observe_from(outcome, self.selection)
    }

    /// A native mark can temporarily cover a different range on the same snapshot.
    pub(crate) fn observe_from(
        &mut self,
        outcome: &EditOutcome,
        selection: Selection,
    ) -> Result<(), Rejection> {
        if self.target.snapshot != outcome.before() {
            return Err(Rejection::Stale);
        }
        if let Some(delta) = outcome.delta() {
            self.selection = selection.remap(delta)?;
            self.target.snapshot = outcome.snapshot();
            self.preedit = None;
        }
        Ok(())
    }
}
