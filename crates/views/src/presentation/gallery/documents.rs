//! Synthetic open documents for the gallery's tabs, overflow and file panel.

use super::en::documents as copy;
use super::find::Document;
use super::patterns::{self, RecoveryDraft, recovery::DraftSnapshot};
use std::hash::{Hash, Hasher};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

mod en;

pub use copy::{
    DISCARD_TITLE, DISCARD_WARNING, DISMISS_FILES, DISMISS_OVERFLOW, EMPTY, FILES, OPEN_DOCUMENTS,
    OPEN_TABS, RECOVERED, RESET, RESIZE_FILES, RESTORE_NOTICE, SIMULATE_RECOVERED_EDIT, WORKSPACE,
    files_title, modified_parent, open_documents_title,
};
pub use en::{
    CLEAR_READING_SELECTION, RESET_ZOOM, SELECT_PASSAGE, SIMULATE_EDIT, WRAP_LINES, ZOOM_IN,
    ZOOM_OUT,
};
pub use en::{FAIL_CHECKPOINT, QUIT_SAMPLE, SAMPLE_COMMANDS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocumentId {
    HarborNotes,
    IslandNotes,
    Survey,
    TideLog,
    Checklist,
    Inventory,
    Recovered(RecoveredId),
}

#[derive(Clone, Copy, Debug)]
pub struct RecoveredId {
    serial: u64,
    snapshot: &'static DraftSnapshot,
}

impl PartialEq for RecoveredId {
    fn eq(&self, other: &Self) -> bool {
        self.serial == other.serial
    }
}

impl Eq for RecoveredId {}

impl Hash for RecoveredId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.serial.hash(state);
    }
}

impl RecoveredId {
    pub(super) fn text(self, edited: bool) -> &'static str {
        if edited {
            self.snapshot.edited_text
        } else {
            self.snapshot.payload.text
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: DocumentId,
    pub title: &'static str,
    pub parent: &'static str,
    pub modified: bool,
}

impl Row {
    pub fn body(self) -> &'static str {
        copy::body(self.id)
    }

    pub fn find_document(self) -> Document {
        Document {
            text: self.body(),
            outline: copy::outline(self.id),
        }
    }

    /// Origin and modification time captured from the recovery draft.
    pub fn recovery(self) -> Option<RecoveryDraft> {
        let DocumentId::Recovered(id) = self.id else {
            return None;
        };
        Some(id.snapshot.payload.draft)
    }

    /// Secondary label for Files and overflow.
    pub fn details(self) -> String {
        if self.modified || matches!(self.id, DocumentId::Recovered(_)) {
            copy::modified_parent(self)
        } else {
            self.parent.to_owned()
        }
    }

    /// Full name shared by the tab strip, overflow list and Files.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sample {
    Single,
    Many,
}

impl Sample {
    pub fn label(self) -> &'static str {
        copy::sample_label(self)
    }

    pub fn compact_label(self) -> &'static str {
        en::compact_sample_label(self)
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
    pending_close: Option<PendingClose>,
    checkpoint_failed: bool,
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
    pub title: &'static str,
    pub message: &'static str,
    /// Modified documents still awaiting review, including this row, during Quit.
    pub remaining_modified: Option<usize>,
    quit_total: Option<usize>,
    pub cancel_label: &'static str,
    pub discard_label: &'static str,
    pub cancel: Decision,
    pub discard: Decision,
}

impl CloseConfirmation {
    pub fn progress_label(&self) -> Option<String> {
        let total = self.quit_total?;
        Some(en::quit_progress(
            total + 1 - self.remaining_modified?,
            total,
        ))
    }
}

pub struct CheckpointWarning {
    pub message: &'static str,
    pub retry_label: &'static str,
    pub retry: Decision,
}

#[derive(Clone, Copy)]
enum PendingClose {
    Document(DocumentId),
    Quit { original: DocumentId, total: usize },
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Switch(DocumentId),
    Move { from: usize, to: usize },
    Close(usize),
    RequestDiscard(DocumentId),
    QuitSample,
    ConfirmDiscard,
    CancelClose,
    FailCheckpoint,
    RetryCheckpoint,
}

impl Collection {
    pub fn reset(&mut self, sample: Sample) {
        let checkpoint_failed = self.checkpoint_failed;
        *self = Self::new(sample);
        self.checkpoint_failed = checkpoint_failed;
    }

    pub fn new(sample: Sample) -> Self {
        let rows = match sample {
            Sample::Single => &copy::ROWS[..1],
            Sample::Many => &copy::ROWS[..],
        };
        Self {
            rows: rows.to_vec(),
            active: rows.first().map(|row| row.id),
            pending_close: None,
            checkpoint_failed: false,
            generation: Arc::new(()),
        }
    }

    pub fn view(&self) -> View<'_> {
        View { collection: self }
    }

    /// Restore the exact displayed draft as a new dirty tab with no destination.
    /// Resolve the returned row focus after dismissing the recovery surface.
    pub fn restore_copy(
        &mut self,
        example: &mut patterns::Example,
        decision: &patterns::Decision,
    ) -> Option<Focus> {
        if self.pending_close.is_some() {
            return None;
        }
        let snapshot = example.accept_restore(decision)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = DocumentId::Recovered(RecoveredId {
            serial: NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("recovered document identifiers exhausted"),
            snapshot,
        });
        self.rows.push(Row {
            id,
            title: snapshot.payload.draft.name,
            parent: snapshot.payload.draft.origin,
            modified: true,
        });
        self.active = Some(id);
        self.generation = Arc::new(());
        Some(Focus::Row(id))
    }

    /// Insert a clean catalog sample, optionally making it the active tab.
    pub fn open_sample(&mut self, id: DocumentId, activate: bool) -> bool {
        if self.pending_close.is_some() || self.rows.iter().any(|row| row.id == id) {
            return false;
        }
        let Some(row) = copy::ROWS.iter().find(|row| row.id == id) else {
            return false;
        };
        self.rows.push(Row {
            modified: false,
            ..*row
        });
        if activate || self.active.is_none() {
            self.active = Some(id);
        }
        self.generation = Arc::new(());
        true
    }

    /// Compare the accepted synthetic revision with the original Harbor text.
    pub fn update_harbor_modified(&mut self, text: &str) {
        if self.pending_close.is_none()
            && self.active == Some(DocumentId::HarborNotes)
            && let Some(row) = self
                .rows
                .iter_mut()
                .find(|row| row.id == DocumentId::HarborNotes)
        {
            row.modified = row.body() != text;
            self.generation = Arc::new(());
        }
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
            Action::RequestDiscard(id) => {
                self.pending_close = Some(PendingClose::Document(id));
                Focus::CancelClose
            }
            Action::QuitSample => self.continue_quit(
                self.active?,
                self.rows.iter().filter(|row| row.modified).count(),
            ),
            Action::ConfirmDiscard => {
                let (index, pending) = self.pending_target()?;
                self.pending_close = None;
                let focus = self.remove(index);
                match pending {
                    PendingClose::Document(_) => focus,
                    PendingClose::Quit { original, total } => self.continue_quit(original, total),
                }
            }
            Action::CancelClose => {
                let (index, pending) = self.pending_target()?;
                self.pending_close = None;
                let reviewed = self.rows[index].id;
                let target = match pending {
                    PendingClose::Document(_) => reviewed,
                    PendingClose::Quit { original, .. } => {
                        let target = if self.rows.iter().any(|row| row.id == original) {
                            original
                        } else {
                            reviewed
                        };
                        self.active = Some(target);
                        target
                    }
                };
                Focus::Row(target)
            }
            Action::FailCheckpoint | Action::RetryCheckpoint => {
                self.checkpoint_failed = matches!(decision.action, Action::FailCheckpoint);
                if self.pending_close.is_some() {
                    Focus::CancelClose
                } else {
                    self.active.map_or(Focus::Empty, Focus::Row)
                }
            }
        };
        self.generation = Arc::new(());
        Some(focus)
    }

    fn pending_target(&self) -> Option<(usize, PendingClose)> {
        let pending = self.pending_close?;
        let index = self.rows.iter().position(|row| match pending {
            PendingClose::Document(id) => row.id == id,
            PendingClose::Quit { .. } => row.modified,
        })?;
        Some((index, pending))
    }

    fn continue_quit(&mut self, original: DocumentId, total: usize) -> Focus {
        if let Some(row) = self.rows.iter().find(|row| row.modified) {
            self.active = Some(row.id);
            self.pending_close = Some(PendingClose::Quit { original, total });
            Focus::CancelClose
        } else {
            self.rows.clear();
            self.active = None;
            Focus::Empty
        }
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
            Action::RequestDiscard(id)
        } else {
            Action::Close(index)
        };
        Some(self.decision(action))
    }

    pub fn quit_sample(&self) -> Option<Decision> {
        (self.collection.pending_close.is_none() && !self.rows().is_empty())
            .then(|| self.decision(Action::QuitSample))
    }

    /// Inject a failure into the sample's local draft checkpoint.
    pub fn fail_checkpoint(&self) -> Option<Decision> {
        (self.collection.pending_close.is_none()
            && !self.collection.checkpoint_failed
            && !self.rows().is_empty())
        .then(|| self.decision(Action::FailCheckpoint))
    }

    /// Retry the synthetic checkpoint without changing any document's save state.
    pub fn checkpoint_warning(&self) -> Option<CheckpointWarning> {
        self.collection
            .checkpoint_failed
            .then(|| CheckpointWarning {
                message: en::CHECKPOINT_WARNING,
                retry_label: en::RETRY_CHECKPOINT,
                retry: self.decision(Action::RetryCheckpoint),
            })
    }

    pub fn close_confirmation(&self) -> Option<CloseConfirmation> {
        let (index, pending) = self.collection.pending_target()?;
        let remaining_modified = matches!(pending, PendingClose::Quit { .. })
            .then(|| self.rows().iter().filter(|row| row.modified).count());
        Some(CloseConfirmation {
            row: self.rows()[index],
            title: match pending {
                PendingClose::Document(_) => copy::DISCARD_TITLE,
                PendingClose::Quit { .. } => en::QUIT_TITLE,
            },
            message: crate::en::FINAL_DISCARD_WARNING,
            remaining_modified,
            quit_total: match pending {
                PendingClose::Quit { total, .. } => Some(total),
                PendingClose::Document(_) => None,
            },
            cancel_label: crate::en::CANCEL,
            discard_label: match remaining_modified {
                Some(1) => en::DISCARD_AND_QUIT,
                Some(_) => en::DISCARD_AND_CONTINUE,
                None => copy::DISCARD_AND_CLOSE,
            },
            cancel: self.decision(Action::CancelClose),
            discard: self.decision(Action::ConfirmDiscard),
        })
    }

    /// Collection navigation is suspended while a close confirmation is pending.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_document_body_follows_switch_and_dirty_close_keeps_neighbor_identity() {
        let mut collection = Collection::new(Sample::Many);
        let read = |collection: &Collection| {
            let view = collection.view();
            view.rows()
                .iter()
                .find(|row| Some(row.id) == view.active())
                .map(|row| row.body())
        };
        let initial_body = read(&collection);
        let island = DocumentId::IslandNotes;
        let switch = collection
            .view()
            .switch(island)
            .expect("switch to island notes");
        assert!(collection.activate(switch));
        let island_body = read(&collection);
        assert_ne!(initial_body, island_body);

        let close = collection
            .view()
            .close(island)
            .expect("request dirty close");
        assert_eq!(
            collection.activate_with_focus(close),
            Some(Focus::CancelClose)
        );
        let confirmation = collection
            .view()
            .close_confirmation()
            .expect("pending dirty close");
        assert_eq!(
            collection.activate_with_focus(confirmation.cancel),
            Some(Focus::Row(island))
        );
        assert_eq!(read(&collection), island_body);
        assert!(!collection.activate(confirmation.discard));

        let close = collection
            .view()
            .close(island)
            .expect("request dirty close again");
        assert!(collection.activate(close));
        let discard = collection
            .view()
            .close_confirmation()
            .expect("second pending dirty close")
            .discard;
        let neighbor = DocumentId::Survey;
        assert_eq!(
            collection.activate_with_focus(discard),
            Some(Focus::Row(neighbor))
        );
        assert_eq!(collection.view().active(), Some(neighbor));
        assert_ne!(read(&collection), island_body);
    }
}
