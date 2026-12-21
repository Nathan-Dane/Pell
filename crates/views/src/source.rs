//! Directed selections and transient composition in a shared editing session.
mod commands;

pub use commands::{CommandError, Direction};
use pell_actions::{Delta, Edit, EditOutcome, Rejection, Session, Snapshot};
use pell_navigation::utf16::IndexedText;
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

    pub(crate) fn range(self) -> Range<usize> {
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
    text: Arc<IndexedText>,
    selection: Selection,
}

impl Preedit {
    pub fn text(&self) -> &str {
        self.text.as_str()
    }

    pub(crate) fn shared_text(&self) -> &Arc<IndexedText> {
        &self.text
    }

    /// Directed UTF-8 byte offsets relative to the marked text.
    pub fn selection(&self) -> Selection {
        self.selection
    }
}

/// Tenths relative to the default text size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Zoom(i8);

impl Zoom {
    pub fn larger(self) -> Self {
        Self((self.0 + 1).min(10))
    }

    pub fn smaller(self) -> Self {
        Self((self.0 - 1).max(-3))
    }

    pub fn factor(self) -> f32 {
        1. + f32::from(self.0) / 10.
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub reading: Anchor,
    pub zoom: Zoom,
}

pub struct Pane {
    viewport: Viewport,
    target: Target,
    selection: Selection,
    preedit: Option<Preedit>,
    last_edit: Option<(Snapshot, Snapshot, Delta)>,
}

impl Pane {
    pub fn new(session: &Session) -> Self {
        let start = Anchor {
            byte: 0,
            affinity: Affinity::After,
        };
        Self {
            viewport: Viewport {
                reading: start,
                zoom: Zoom::default(),
            },
            preedit: None,
            last_edit: None,
            target: Target {
                pane: Arc::new(()),
                generation: 0,
                snapshot: session.snapshot(),
            },
            selection: Selection::caret(start),
        }
    }

    pub fn viewport(&self, session: &Session) -> Result<Viewport, Rejection> {
        if self.target.snapshot != session.snapshot() {
            return Err(Rejection::Stale);
        }
        Ok(self.viewport)
    }

    pub fn set_viewport(&mut self, session: &Session, viewport: Viewport) -> Result<(), Rejection> {
        if self.viewport(session)?.reading != viewport.reading {
            viewport.reading.check(session.document().content())?;
        }
        self.viewport = viewport;
        Ok(())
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
            text: Arc::default(),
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
        if mark.text() != text {
            mark.text = Arc::new(IndexedText::new(text));
        }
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
            let caret = Selection::caret(Anchor {
                byte: delta.new.end,
                affinity: Affinity::After,
            });
            self.advance(outcome.snapshot(), delta, caret)?;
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
            self.advance(outcome.snapshot(), delta, selection.remap(delta)?)?;
        }
        Ok(())
    }

    fn advance(
        &mut self,
        snapshot: Snapshot,
        delta: &Delta,
        selection: Selection,
    ) -> Result<(), Rejection> {
        self.viewport.reading = self.viewport.reading.remap(delta)?;
        self.selection = selection;
        self.last_edit = Some((self.target.snapshot, snapshot, delta.clone()));
        self.target.snapshot = snapshot;
        self.preedit = None;
        Ok(())
    }

    pub(crate) fn delta_between(&self, before: Snapshot, current: Snapshot) -> Option<&Delta> {
        let (from, to, delta) = self.last_edit.as_ref()?;
        (*from == before && *to == current).then_some(delta)
    }
}
