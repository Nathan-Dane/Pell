//! Synthetic open documents for the gallery's tabs, overflow and file panel.

use super::en::documents as copy;
use super::find::Document;
use super::patterns::{self, RecoveryDraft, recovery::DraftSnapshot};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

mod en;

pub use copy::{
    DISCARD_TITLE, DISCARD_WARNING, DISMISS_FILES, DISMISS_OVERFLOW, EMPTY, FILES, OPEN_DOCUMENTS,
    OPEN_TABS, RECOVERED, RESIZE_FILES, RESTORE_NOTICE, SIMULATE_RECOVERED_EDIT, WORKSPACE,
    files_title, modified_parent, open_documents_title,
};
pub use en::{
    CLEAR_READING_SELECTION, OPEN_SAMPLE, OPEN_SAMPLE_DETAIL, RESET_ZOOM, SELECT_PASSAGE,
    SIMULATE_EDIT, SWITCH_SPACE, WRAP_LINES, ZOOM_IN, ZOOM_OUT, pinned, space_button,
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
    /// A new note, which exists only in this window.
    Untitled(u32),
}

impl DocumentId {
    /// Whether closing the last tab also ends the document.
    pub fn temporary(self) -> bool {
        matches!(self, Self::Recovered(_) | Self::Untitled(_))
    }
}

/// A named working set. Switching keeps the other sets and the window's pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Space {
    None,
    Survey,
    Journal,
}

impl Space {
    pub const ALL: [Self; 3] = [Self::None, Self::Survey, Self::Journal];

    pub fn label(self) -> &'static str {
        en::space(self)
    }
}

/// The tabs of a space that is not on screen.
struct Parked {
    space: Space,
    rows: Vec<Row>,
    active: Option<DocumentId>,
}

#[derive(Clone, Copy, Debug)]
pub struct RecoveredId {
    serial: u64,
    /// Which copy of this name it is. A closed copy keeps its number.
    copy: u32,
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
    pub(super) fn copy(self) -> u32 {
        self.copy
    }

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
    /// The file name. New notes share one, so show [`Row::name`] instead.
    pub title: &'static str,
    pub parent: &'static str,
    pub modified: bool,
}

impl Row {
    /// The name to show. A new note adds its number, which stays with its id.
    pub fn name(self) -> String {
        match self.id {
            DocumentId::Untitled(number) => en::untitled(number),
            _ => self.title.to_owned(),
        }
    }

    /// Whether both rows show the same name, without making either one. Only
    /// the first note goes without a number, and no sample file has one.
    pub fn same_name(self, other: Self) -> bool {
        let number = |row: Self| match row.id {
            DocumentId::Untitled(number) => number,
            _ => 1,
        };
        self.title == other.title && number(self) == number(other)
    }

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

/// One state of something that changes. A new one differs from every other, so
/// work that kept a copy can tell whether it is still up to date.
#[derive(Clone, Debug, Default)]
pub struct Revision(Arc<()>);

impl PartialEq for Revision {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Revision {}

pub struct Collection {
    /// This space's tabs, then the window's pins.
    rows: Vec<Row>,
    pins: usize,
    space: Space,
    parked: Vec<Parked>,
    untitled: u32,
    /// How many copies of each name were restored.
    restored: HashMap<&'static str, u32>,
    active: Option<DocumentId>,
    pending_close: Option<PendingClose>,
    /// The active document of every parked space when Quit began.
    before_quit: Vec<(Space, Option<DocumentId>)>,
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
    Quit {
        /// None when Quit began in an empty space.
        original: Option<DocumentId>,
        space: Space,
        total: usize,
    },
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Switch(DocumentId),
    Move { from: usize, to: usize },
    Pin(usize),
    Unpin(usize),
    Space(Space),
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
        let parked = [
            (Space::Survey, [DocumentId::Survey, DocumentId::Inventory]),
            (Space::Journal, [DocumentId::TideLog, DocumentId::Survey]),
        ]
        .map(|(space, ids)| {
            let rows: Vec<_> = ids.into_iter().filter_map(catalog_row).collect();
            Parked {
                space,
                active: rows.first().map(|row| row.id),
                rows,
            }
        });
        Self {
            pins: 0,
            space: Space::None,
            parked: parked.into(),
            untitled: 0,
            restored: HashMap::new(),
            rows: rows.to_vec(),
            active: rows.first().map(|row| row.id),
            pending_close: None,
            before_quit: Vec::new(),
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
        let copy = self
            .restored
            .entry(snapshot.payload.draft.name)
            .or_default();
        *copy += 1;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = DocumentId::Recovered(RecoveredId {
            serial: NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("recovered document identifiers exhausted"),
            copy: *copy,
            snapshot,
        });
        self.add(Row {
            id,
            title: snapshot.payload.draft.name,
            parent: snapshot.payload.draft.origin,
            modified: true,
        });
        self.active = Some(id);
        self.generation = Arc::new(());
        Some(Focus::Row(id))
    }

    /// Add a tab to this space, before the window's pins.
    fn add(&mut self, row: Row) {
        self.rows.insert(self.rows.len() - self.pins, row);
    }

    /// Start a note in this space. It exists only in memory.
    pub fn new_note(&mut self) -> Option<Focus> {
        if self.pending_close.is_some() {
            return None;
        }
        self.untitled += 1;
        let id = DocumentId::Untitled(self.untitled);
        self.add(Row {
            id,
            title: crate::en::UNTITLED_NAME,
            parent: en::NEVER_SAVED,
            modified: false,
        });
        self.active = Some(id);
        self.generation = Arc::new(());
        Some(Focus::Row(id))
    }

    /// Bring a parked space on screen. Pins stay where they are.
    fn enter(&mut self, space: Space) {
        let Some(index) = self.parked.iter().position(|set| set.space == space) else {
            return;
        };
        let next = self.parked.swap_remove(index);
        let pins = self.rows.split_off(self.rows.len() - self.pins);
        self.parked.push(Parked {
            space: self.space,
            rows: std::mem::replace(&mut self.rows, next.rows),
            active: self.active,
        });
        self.rows.extend(pins);
        self.space = space;
        self.active = next
            .active
            .filter(|id| self.rows.iter().any(|row| row.id == *id))
            .or_else(|| self.rows.first().map(|row| row.id));
    }

    /// Modified documents in every space. One open in two spaces counts once.
    fn modified_total(&self) -> usize {
        let mut ids: Vec<DocumentId> = Vec::new();
        let parked = self.parked.iter().flat_map(|set| &set.rows);
        for row in self.rows.iter().chain(parked) {
            if row.modified && !ids.contains(&row.id) {
                ids.push(row.id);
            }
        }
        ids.len()
    }

    fn parked_row(&self, id: DocumentId) -> Option<Row> {
        self.parked
            .iter()
            .flat_map(|set| &set.rows)
            .find(|row| row.id == id)
            .copied()
    }

    /// Insert a clean catalog sample, optionally making it the active tab.
    pub fn open_sample(&mut self, id: DocumentId, activate: bool) -> bool {
        if self.pending_close.is_some() || self.rows.iter().any(|row| row.id == id) {
            return false;
        }
        // Another space may already hold it, with edits.
        let Some(row) = self.parked_row(id).or_else(|| catalog_row(id)) else {
            return false;
        };
        self.add(row);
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
            let modified = row.modified;
            for row in self.parked.iter_mut().flat_map(|set| &mut set.rows) {
                if row.id == DocumentId::HarborNotes {
                    row.modified = modified;
                }
            }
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
            Action::Pin(index) => {
                let row = self.rows.remove(index);
                // A pin belongs to the window, so no space keeps its own tab.
                for set in &mut self.parked {
                    set.rows.retain(|other| other.id != row.id);
                }
                self.rows.push(row);
                self.pins += 1;
                Focus::Row(row.id)
            }
            Action::Unpin(index) => {
                let row = self.rows.remove(index);
                self.pins -= 1;
                self.add(row);
                Focus::Row(row.id)
            }
            Action::Space(space) => {
                self.enter(space);
                self.active.map_or(Focus::Empty, Focus::Row)
            }
            Action::Close(index) => self.remove(index),
            Action::RequestDiscard(id) => {
                self.pending_close = Some(PendingClose::Document(id));
                Focus::CancelClose
            }
            Action::QuitSample => {
                self.before_quit = self
                    .parked
                    .iter()
                    .map(|set| (set.space, set.active))
                    .collect();
                self.continue_quit(self.active, self.space, self.modified_total())
            }
            Action::ConfirmDiscard => {
                let (index, pending) = self.pending_target()?;
                self.pending_close = None;
                let id = self.rows[index].id;
                let focus = self.remove(index);
                for set in &mut self.parked {
                    set.rows.retain(|row| row.id != id);
                }
                match pending {
                    PendingClose::Document(_) => focus,
                    PendingClose::Quit {
                        original,
                        space,
                        total,
                    } => self.continue_quit(original, space, total),
                }
            }
            Action::CancelClose => {
                let (index, pending) = self.pending_target()?;
                self.pending_close = None;
                let reviewed = self.rows[index].id;
                if let PendingClose::Quit {
                    original, space, ..
                } = pending
                {
                    // The review may have led to another space, and it changes
                    // the active document of every space it visits.
                    self.enter(space);
                    for (space, active) in std::mem::take(&mut self.before_quit) {
                        if let Some(set) = self.parked.iter_mut().find(|set| set.space == space) {
                            set.active = active;
                        }
                    }
                    if let Some(id) = [original, Some(reviewed)]
                        .into_iter()
                        .flatten()
                        .find(|id| self.rows.iter().any(|row| row.id == *id))
                    {
                        self.active = Some(id);
                    }
                    self.active.map_or(Focus::Empty, Focus::Row)
                } else {
                    Focus::Row(reviewed)
                }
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

    fn continue_quit(&mut self, original: Option<DocumentId>, space: Space, total: usize) -> Focus {
        if !self.rows.iter().any(|row| row.modified)
            && let Some(next) = self
                .parked
                .iter()
                .find(|set| set.rows.iter().any(|row| row.modified))
                .map(|set| set.space)
        {
            self.enter(next);
        }
        if let Some(row) = self.rows.iter().find(|row| row.modified) {
            self.active = Some(row.id);
            self.pending_close = Some(PendingClose::Quit {
                original,
                space,
                total,
            });
            Focus::CancelClose
        } else {
            for set in &mut self.parked {
                set.rows.clear();
            }
            self.before_quit.clear();
            self.pins = 0;
            self.rows.clear();
            self.active = None;
            Focus::Empty
        }
    }

    fn remove(&mut self, index: usize) -> Focus {
        if index >= self.rows.len() - self.pins {
            self.pins -= 1;
        }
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

fn catalog_row(id: DocumentId) -> Option<Row> {
    copy::ROWS.iter().find(|row| row.id == id).map(|row| Row {
        modified: false,
        ..*row
    })
}

impl View<'_> {
    /// Changes with the tabs of any space, their order and their state.
    pub fn revision(&self) -> Revision {
        Revision(self.collection.generation.clone())
    }

    pub fn space(&self) -> Space {
        self.collection.space
    }

    pub fn switch_space(&self, space: Space) -> Option<Decision> {
        (self.collection.pending_close.is_none() && space != self.space())
            .then(|| self.decision(Action::Space(space)))
    }

    /// Whether the window keeps this tab in every space.
    pub fn pinned(&self, id: DocumentId) -> bool {
        self.rows()[self.first_pin()..]
            .iter()
            .any(|row| row.id == id)
    }

    /// Where pins begin among the rows. It is the row count without any.
    pub fn first_pin(&self) -> usize {
        self.rows().len() - self.collection.pins
    }

    /// Pin an open tab to the window, or return a pin to this space.
    pub fn toggle_pin(&self, id: DocumentId) -> Option<Decision> {
        let index = self.available_position(id)?;
        Some(self.decision(if index < self.first_pin() {
            Action::Pin(index)
        } else {
            Action::Unpin(index)
        }))
    }

    /// What tells a recovered copy from another open tab of the same name. Every
    /// copy of a name has its own number.
    pub fn qualifier(&self, row: Row) -> Option<String> {
        let DocumentId::Recovered(id) = row.id else {
            return None;
        };
        self.rows()
            .iter()
            .any(|other| other.id != row.id && other.same_name(row))
            .then(|| copy::recovered(id.copy))
    }

    /// Every document that any space still holds.
    pub fn held(&self) -> HashSet<DocumentId> {
        let parked = self.collection.parked.iter().flat_map(|set| &set.rows);
        self.rows().iter().chain(parked).map(|row| row.id).collect()
    }

    /// A document that only another space has open.
    pub fn parked(&self, id: DocumentId) -> Option<Row> {
        self.collection.parked_row(id)
    }

    /// Every row that another space has open.
    pub(super) fn parked_rows(&self) -> impl Iterator<Item = Row> + '_ {
        let parked = &self.collection.parked;
        parked.iter().flat_map(|set| set.rows.iter().copied())
    }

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
        // Pins and this space's tabs keep their own order.
        let pinned = |index| index >= self.first_pin();
        if from == anchor || pinned(from) != pinned(anchor) {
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
        // Another space still has its edits, so only this tab goes.
        let action = if self.rows()[index].modified && self.parked(id).is_none() {
            Action::RequestDiscard(id)
        } else {
            Action::Close(index)
        };
        Some(self.decision(action))
    }

    pub fn quit_sample(&self) -> Option<Decision> {
        // An empty space can still have edits waiting in another one.
        let mut parked = self.collection.parked.iter();
        let any = !self.rows().is_empty() || parked.any(|set| !set.rows.is_empty());
        (self.collection.pending_close.is_none() && any).then(|| self.decision(Action::QuitSample))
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
        let remaining_modified =
            matches!(pending, PendingClose::Quit { .. }).then(|| self.collection.modified_total());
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

    fn ids(collection: &Collection) -> Vec<DocumentId> {
        collection.view().rows().iter().map(|row| row.id).collect()
    }

    fn enter(collection: &mut Collection, space: Space) {
        let switch = collection.view().switch_space(space).expect("other space");
        assert!(collection.activate(switch));
        assert_eq!(collection.view().space(), space);
    }

    #[test]
    fn each_space_returns_its_tabs_and_active_document() {
        let mut collection = Collection::new(Sample::Many);
        let everything = ids(&collection);
        let switch = collection
            .view()
            .switch(DocumentId::Checklist)
            .expect("fixture document");
        assert!(collection.activate(switch));

        enter(&mut collection, Space::Survey);
        assert_eq!(
            ids(&collection),
            [DocumentId::Survey, DocumentId::Inventory]
        );
        assert_eq!(collection.view().active(), Some(DocumentId::Survey));
        assert!(collection.view().switch_space(Space::Survey).is_none());
        // A file from elsewhere stays with the space that opened it.
        assert!(collection.open_sample(DocumentId::HarborNotes, true));

        enter(&mut collection, Space::None);
        assert_eq!(ids(&collection), everything);
        assert_eq!(collection.view().active(), Some(DocumentId::Checklist));
        enter(&mut collection, Space::Survey);
        assert_eq!(collection.view().active(), Some(DocumentId::HarborNotes));
    }

    #[test]
    fn a_pin_stays_last_in_every_space_and_unpins_into_the_current_one() {
        let mut collection = Collection::new(Sample::Many);
        let id = DocumentId::Survey;
        let pin = collection.view().toggle_pin(id).expect("fixture document");
        assert!(collection.activate(pin));
        let view = collection.view();
        assert_eq!(view.rows().last().map(|row| row.id), Some(id));
        assert!(view.pinned(id));
        assert!(view.move_earlier(id).is_none());
        assert!(view.move_later(DocumentId::Inventory).is_none());

        // No second tab remains in the spaces that had it open.
        enter(&mut collection, Space::Journal);
        assert_eq!(ids(&collection), [DocumentId::TideLog, id]);
        let close = collection
            .view()
            .close(DocumentId::TideLog)
            .expect("fixture document");
        assert!(collection.activate(close));
        assert_eq!(ids(&collection), [id]);
        assert_eq!(collection.view().first_pin(), 0);

        // New tabs go before a pin.
        assert!(matches!(
            collection.new_note(),
            Some(Focus::Row(DocumentId::Untitled(1)))
        ));
        assert_eq!(collection.view().first_pin(), 1);
        let unpin = collection.view().toggle_pin(id).expect("fixture document");
        assert!(collection.activate(unpin));
        assert!(!collection.view().pinned(id));
        enter(&mut collection, Space::None);
        assert!(!ids(&collection).contains(&id));

        // Closing a pin leaves the ordinary tabs alone.
        let id = DocumentId::TideLog;
        let pin = collection.view().toggle_pin(id).expect("fixture document");
        assert!(collection.activate(pin));
        let ordinary = collection.view().first_pin();
        let close = collection.view().close(id).expect("fixture document");
        assert!(collection.activate(close));
        assert_eq!(collection.view().first_pin(), ordinary);
        assert_eq!(collection.view().rows().len(), ordinary);
    }

    #[test]
    fn notes_keep_distinct_names_through_moves_closes_and_spaces() {
        let mut collection = Collection::new(Sample::Single);
        let note = |collection: &mut Collection| match collection.new_note() {
            Some(Focus::Row(id)) => id,
            _ => panic!("expected a note"),
        };
        let named = |id, name: &str| (id, name.to_owned());
        let names = |collection: &Collection| -> Vec<_> {
            let view = collection.view();
            let notes = view.rows().iter().filter(|row| row.id.temporary());
            notes.map(|row| (row.id, row.name())).collect()
        };
        let first = note(&mut collection);
        let second = note(&mut collection);
        assert_eq!(
            names(&collection),
            [named(first, "Untitled"), named(second, "Untitled 2")]
        );
        let rows = collection.view().rows().to_vec();
        assert!(rows[1].same_name(rows[1]));
        assert!(!rows[1].same_name(rows[2]));
        // A recovered draft without a file is Untitled too, as the first note is.
        let draft = Row {
            id: DocumentId::HarborNotes,
            ..rows[1]
        };
        for row in &rows[1..] {
            assert_eq!(row.same_name(draft), row.name() == draft.name());
        }
        for name in [copy::row_name, copy::close_label, copy::move_earlier_label] {
            assert_ne!(name(rows[1]), name(rows[2]));
        }

        let earlier = collection.view().move_earlier(second).expect("open note");
        assert!(collection.activate(earlier));
        assert_eq!(
            names(&collection),
            [named(second, "Untitled 2"), named(first, "Untitled")]
        );

        // A number is not used again, in this space or another.
        let close = collection.view().close(first).expect("open note");
        assert!(collection.activate(close));
        assert_eq!(names(&collection), [named(second, "Untitled 2")]);
        enter(&mut collection, Space::Journal);
        assert!(collection.view().held().contains(&second));
        assert!(!collection.view().held().contains(&first));
        let third = note(&mut collection);
        assert_eq!(names(&collection), [named(third, "Untitled 3")]);
        enter(&mut collection, Space::None);
        assert_eq!(names(&collection), [named(second, "Untitled 2")]);
    }

    #[test]
    fn closed_notes_leave_nothing_behind() {
        let mut collection = Collection::new(Sample::Single);
        let held = collection.view().held();
        for number in 1..=500 {
            let Some(Focus::Row(id)) = collection.new_note() else {
                panic!("expected a note");
            };
            assert_eq!(id, DocumentId::Untitled(number));
            let row = collection.view().rows()[1];
            // Only the id tells notes apart. Their names are not stored.
            assert_eq!(row.title, crate::en::UNTITLED_NAME);
            let close = collection.view().close(id).expect("open note");
            assert!(collection.activate(close));
            assert_eq!(collection.view().rows().len(), 1);
            assert_eq!(collection.view().held(), held);
        }
        assert!(collection.new_note().is_some());
        assert_eq!(collection.view().rows()[1].name(), "Untitled 501");
    }

    #[test]
    fn edits_follow_a_document_open_in_two_spaces() {
        let mut collection = Collection::new(Sample::Many);
        let id = DocumentId::HarborNotes;
        enter(&mut collection, Space::Survey);
        assert!(collection.open_sample(id, true));
        enter(&mut collection, Space::None);
        collection.update_harbor_modified("Edited Harbor");
        // The other space keeps the edits, so closing this tab loses nothing.
        let close = collection.view().close(id).expect("fixture document");
        assert!(collection.activate(close));
        assert!(collection.view().close_confirmation().is_none());
        assert!(collection.view().parked(id).is_some_and(|row| row.modified));
        assert!(collection.open_sample(id, true));
        assert!(
            collection
                .view()
                .rows()
                .last()
                .expect("fixture document")
                .modified
        );
        enter(&mut collection, Space::Survey);
        let close = collection
            .view()
            .close(DocumentId::Survey)
            .expect("fixture document");
        assert!(collection.activate(close));
        assert!(collection.view().rows().iter().any(|row| row.modified));
    }

    #[test]
    fn quit_reviews_edits_in_other_spaces_and_cancel_returns() {
        let mut collection = Collection::new(Sample::Many);
        enter(&mut collection, Space::Survey);
        let quit = collection.view().quit_sample().expect("fixture document");
        assert_eq!(
            collection.activate_with_focus(quit),
            Some(Focus::CancelClose)
        );
        assert_eq!(collection.view().space(), Space::None);
        let review = collection
            .view()
            .close_confirmation()
            .expect("fixture document");
        assert_eq!(review.row.id, DocumentId::IslandNotes);
        assert_eq!(review.remaining_modified, Some(2));
        assert!(collection.view().switch_space(Space::Journal).is_none());
        assert_eq!(
            collection.activate_with_focus(review.cancel),
            Some(Focus::Row(DocumentId::Survey))
        );
        assert_eq!(collection.view().space(), Space::Survey);

        let quit = collection.view().quit_sample().expect("fixture document");
        assert!(collection.activate(quit));
        for expected in [Focus::CancelClose, Focus::Empty] {
            let review = collection
                .view()
                .close_confirmation()
                .expect("fixture document");
            assert_eq!(
                collection.activate_with_focus(review.discard),
                Some(expected)
            );
        }
        for space in Space::ALL {
            if space != collection.view().space() {
                enter(&mut collection, space);
            }
            assert!(collection.view().rows().is_empty());
        }
    }

    #[test]
    fn quit_from_an_empty_space_reviews_the_others_and_cancel_returns_to_it() {
        let mut collection = Collection::new(Sample::Many);
        enter(&mut collection, Space::Survey);
        for id in ids(&collection) {
            let close = collection.view().close(id).expect("clean tab");
            assert!(collection.activate(close));
        }
        assert_eq!(collection.view().active(), None);
        let quit = collection.view().quit_sample().expect("edits elsewhere");
        assert_eq!(
            collection.activate_with_focus(quit),
            Some(Focus::CancelClose)
        );
        assert_eq!(collection.view().space(), Space::None);
        let review = collection.view().close_confirmation().expect("review");
        assert_eq!(review.row.id, DocumentId::IslandNotes);
        assert_eq!(review.remaining_modified, Some(2));
        assert_eq!(
            collection.activate_with_focus(review.cancel),
            Some(Focus::Empty)
        );
        assert_eq!(collection.view().space(), Space::Survey);
        assert!(collection.view().rows().is_empty());

        let quit = collection.view().quit_sample().expect("edits elsewhere");
        assert!(collection.activate(quit));
        for _ in 0..2 {
            let review = collection.view().close_confirmation().expect("review");
            assert!(collection.activate(review.discard));
        }
        assert!(collection.view().close_confirmation().is_none());
        assert!(collection.view().quit_sample().is_none());
    }

    #[test]
    fn cancelling_quit_returns_every_visited_space_to_its_own_tab() {
        let mut collection = Collection::new(Sample::Many);
        // Island Notes and Checklist hold edits. Neither is the active tab here.
        let switch = collection
            .view()
            .switch(DocumentId::Inventory)
            .expect("fixture document");
        assert!(collection.activate(switch));
        enter(&mut collection, Space::Journal);
        assert!(collection.open_sample(DocumentId::Checklist, false));
        assert_eq!(collection.view().active(), Some(DocumentId::TideLog));
        enter(&mut collection, Space::Survey);

        let quit = collection.view().quit_sample().expect("edits elsewhere");
        assert!(collection.activate(quit));
        // Discard one document on the way, so the review moves on.
        let review = collection.view().close_confirmation().expect("review");
        assert!(collection.activate(review.discard));
        let review = collection.view().close_confirmation().expect("review");
        assert_eq!(review.row.id, DocumentId::Checklist);
        assert!(collection.activate(review.cancel));
        assert_eq!(collection.view().space(), Space::Survey);
        assert_eq!(collection.view().active(), Some(DocumentId::Survey));
        enter(&mut collection, Space::None);
        assert_eq!(collection.view().active(), Some(DocumentId::Inventory));
        enter(&mut collection, Space::Journal);
        assert_eq!(collection.view().active(), Some(DocumentId::TideLog));
    }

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
