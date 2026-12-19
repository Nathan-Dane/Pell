//! Synthetic open documents for the gallery's tabs, overflow and file panel.

use super::en::documents as copy;
use std::sync::Arc;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    Single,
    Many,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Before,
    After,
}

pub struct Collection {
    rows: Vec<Row>,
    active: DocumentId,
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

#[derive(Clone, Copy, Debug)]
enum Action {
    Switch(DocumentId),
    Move { from: usize, to: usize },
}

impl Collection {
    pub fn new(sample: Sample) -> Self {
        let rows = match sample {
            Sample::Single => &copy::ROWS[..1],
            Sample::Many => &copy::ROWS[..],
        };
        Self {
            rows: rows.to_vec(),
            active: rows[0].id,
            generation: Arc::new(()),
        }
    }

    pub fn view(&self) -> View<'_> {
        View { collection: self }
    }

    /// Apply a decision from the current display of this collection.
    pub fn activate(&mut self, decision: Decision) -> bool {
        if !Arc::ptr_eq(&self.generation, &decision.generation) {
            return false;
        }

        match decision.action {
            Action::Switch(id) => self.active = id,
            Action::Move { from, to } => {
                let row = self.rows.remove(from);
                self.rows.insert(to, row);
            }
        }
        self.generation = Arc::new(());
        true
    }
}

impl View<'_> {
    /// Every open row in display order, including rows that overflow the tab strip.
    pub fn rows(&self) -> &[Row] {
        &self.collection.rows
    }

    pub fn active(&self) -> DocumentId {
        self.collection.active
    }

    pub fn switch(&self, id: DocumentId) -> Option<Decision> {
        self.position(id)?;
        (id != self.active()).then(|| self.decision(Action::Switch(id)))
    }

    pub fn reorder(
        &self,
        id: DocumentId,
        anchor: DocumentId,
        placement: Placement,
    ) -> Option<Decision> {
        let from = self.position(id)?;
        let anchor = self.position(anchor)?;
        if from == anchor {
            return None;
        }
        // Account for removing the source before inserting beside the anchor.
        let to = anchor - usize::from(from < anchor) + usize::from(placement == Placement::After);
        (from != to).then(|| self.decision(Action::Move { from, to }))
    }

    fn position(&self, id: DocumentId) -> Option<usize> {
        self.rows().iter().position(|row| row.id == id)
    }

    fn decision(&self, action: Action) -> Decision {
        Decision {
            generation: self.collection.generation.clone(),
            action,
        }
    }
}
