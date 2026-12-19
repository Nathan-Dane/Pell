//! Synthetic open documents for the gallery's tabs, overflow and file panel.

use super::en::documents as copy;
use std::sync::Arc;

pub use copy::{EMPTY, OPEN_DOCUMENTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocumentId {
    HarborNotes,
    IslandNotes,
    Survey,
    TideLog,
    Checklist,
    Inventory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: DocumentId,
    pub title: &'static str,
    pub parent: &'static str,
    pub modified: bool,
}

impl Row {
    /// Full name shared by the tab strip and the overflow list.
    pub fn accessible_name(self) -> String {
        copy::row_name(self)
    }

    pub fn close_label(self) -> String {
        copy::close_label(self)
    }

    pub fn move_earlier_label(self) -> String {
        copy::move_earlier_label(self)
    }

    pub fn move_later_label(self) -> String {
        copy::move_later_label(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    Single,
    Many,
}

impl Sample {
    pub fn label(self) -> &'static str {
        copy::sample_label(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Before,
    After,
}

pub struct Collection {
    rows: Vec<Row>,
    active: Option<DocumentId>,
    pending_close: Option<usize>,
    generation: Arc<()>,
}

pub struct View<'a> {
    collection: &'a Collection,
}

#[derive(Clone, Debug)]
pub struct Decision {
    generation: Arc<()>,
    action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Row(DocumentId),
    CancelClose,
    Empty,
}

pub struct CloseConfirmation {
    pub row: Row,
    pub message: &'static str,
    pub cancel_label: &'static str,
    pub discard_label: &'static str,
    pub cancel: Decision,
    pub discard: Decision,
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Switch(DocumentId),
    Move { from: usize, to: usize },
    Close(usize),
    RequestDiscard(usize),
    ConfirmDiscard,
    CancelClose,
}

impl Collection {
    pub fn new(sample: Sample) -> Self {
        let rows = match sample {
            Sample::Single => &copy::ROWS[..1],
            Sample::Many => &copy::ROWS[..],
        };
        Self {
            rows: rows.to_vec(),
            active: rows.first().map(|row| row.id),
            pending_close: None,
            generation: Arc::new(()),
        }
    }

    pub fn view(&self) -> View<'_> {
        View { collection: self }
    }

    /// Apply a decision from the current display of this collection.
    pub fn activate(&mut self, decision: Decision) -> bool {
        self.activate_with_focus(decision).is_some()
    }

    /// Return the semantic focus target after applying a current decision.
    /// The caller resolves row targets in the strip, overflow or file panel.
    pub fn activate_with_focus(&mut self, decision: Decision) -> Option<Focus> {
        if !Arc::ptr_eq(&self.generation, &decision.generation) {
            return None;
        }

        let focus = match decision.action {
            Action::Switch(id) => {
                self.active = Some(id);
                Focus::Row(id)
            }
            Action::Move { from, to } => {
                let row = self.rows.remove(from);
                self.rows.insert(to, row);
                Focus::Row(row.id)
            }
            Action::Close(index) => self.remove(index),
            Action::RequestDiscard(index) => {
                self.pending_close = Some(index);
                Focus::CancelClose
            }
            Action::ConfirmDiscard => {
                let index = self.pending_close.take()?;
                self.remove(index)
            }
            Action::CancelClose => {
                let index = self.pending_close.take()?;
                Focus::Row(self.rows[index].id)
            }
        };
        self.generation = Arc::new(());
        Some(focus)
    }

    fn remove(&mut self, index: usize) -> Focus {
        let closed = self.rows.remove(index);
        let neighbor = self
            .rows
            .get(index)
            .or_else(|| self.rows.last())
            .map(|row| row.id);
        if self.active == Some(closed.id) {
            self.active = neighbor;
        }
        neighbor.map_or(Focus::Empty, Focus::Row)
    }
}

impl View<'_> {
    /// Every open row in display order, including rows that overflow the tab strip.
    pub fn rows(&self) -> &[Row] {
        &self.collection.rows
    }

    /// The active row, or none after closing the final example document.
    pub fn active(&self) -> Option<DocumentId> {
        self.collection.active
    }

    pub fn switch(&self, id: DocumentId) -> Option<Decision> {
        self.available_position(id)?;
        (Some(id) != self.active()).then(|| self.decision(Action::Switch(id)))
    }

    pub fn reorder(
        &self,
        id: DocumentId,
        anchor: DocumentId,
        placement: Placement,
    ) -> Option<Decision> {
        let from = self.available_position(id)?;
        let anchor = self.available_position(anchor)?;
        if from == anchor {
            return None;
        }
        // Account for removing the source before inserting beside the anchor.
        let to = anchor - usize::from(from < anchor) + usize::from(placement == Placement::After);
        (from != to).then(|| self.decision(Action::Move { from, to }))
    }

    pub fn move_earlier(&self, id: DocumentId) -> Option<Decision> {
        let index = self.available_position(id)?.checked_sub(1)?;
        self.reorder(id, self.rows()[index].id, Placement::Before)
    }

    pub fn move_later(&self, id: DocumentId) -> Option<Decision> {
        let index = self.available_position(id)?;
        let next = self.rows().get(index + 1)?;
        self.reorder(id, next.id, Placement::After)
    }

    pub fn close(&self, id: DocumentId) -> Option<Decision> {
        let index = self.available_position(id)?;
        let action = if self.rows()[index].modified {
            Action::RequestDiscard(index)
        } else {
            Action::Close(index)
        };
        Some(self.decision(action))
    }

    pub fn close_confirmation(&self) -> Option<CloseConfirmation> {
        let index = self.collection.pending_close?;
        Some(CloseConfirmation {
            row: self.rows()[index],
            message: copy::DISCARD_WARNING,
            cancel_label: crate::en::CANCEL,
            discard_label: copy::DISCARD_AND_CLOSE,
            cancel: self.decision(Action::CancelClose),
            discard: self.decision(Action::ConfirmDiscard),
        })
    }

    /// Only the confirmation choices are available while a dirty close is pending.
    fn available_position(&self, id: DocumentId) -> Option<usize> {
        if self.collection.pending_close.is_some() {
            return None;
        }
        self.rows().iter().position(|row| row.id == id)
    }

    fn decision(&self, action: Action) -> Decision {
        Decision {
            generation: self.collection.generation.clone(),
            action,
        }
    }
}
