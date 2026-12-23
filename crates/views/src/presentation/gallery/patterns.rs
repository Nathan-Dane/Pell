use super::en::patterns as copy;
use crate::{en, presentation::field, tool::Tool};
use std::{borrow::Cow, collections::BTreeSet, sync::Arc};

mod conflict;
mod file_states;
pub(super) mod recovery;
pub use conflict::{COPY_NAME_BYTES, COPY_NAME_EMPTY, COPY_NAME_ERROR, COPY_NAME_LABEL};
pub use file_states::Leave;
use file_states::{CopyWorkflow, Location};
pub use recovery::RestoredCopy;

/// Alternate labels of the same control, for reserving space across retries.
pub const SAVE_LABELS: [&str; 2] = [copy::SAVE_COPY, copy::RETRY];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sample {
    Conflict,
    SaveFailed,
    Recovery,
    Empty,
    Unreadable,
}

impl Sample {
    pub const ALL: [Self; 5] = [
        Self::Conflict,
        Self::SaveFailed,
        Self::Recovery,
        Self::Empty,
        Self::Unreadable,
    ];

    pub fn label(self) -> &'static str {
        copy::launcher(self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GallerySample {
    Existing(Sample),
    Missing,
    InterruptedLeave,
}

impl GallerySample {
    const ALL: [Self; 7] = [
        Self::Existing(Sample::Conflict),
        Self::Existing(Sample::SaveFailed),
        Self::Existing(Sample::Recovery),
        Self::Existing(Sample::Empty),
        Self::Existing(Sample::Unreadable),
        Self::Missing,
        Self::InterruptedLeave,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Missing => file_states::MISSING_SAMPLE,
            Self::InterruptedLeave => file_states::LEAVE_SAMPLE,
            Self::Existing(sample) => sample.label(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DraftId {
    Harbor,
    Island,
    Untitled,
    Lighthouse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecoveryDraft {
    pub id: DraftId,
    pub name: &'static str,
    pub origin: &'static str,
    pub modified: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Conflict,
    SaveFailed,
    Comparison { save_failed: bool },
    StaleComparison,
    KeepOne,
    ConfirmUseDisk { from_comparison: bool },
    ConfirmReplaceDisk { from_comparison: bool },
    CopyName { from_comparison: bool },
    KeptBoth,
    KeptDisk,
    KeptEdits,
    Recovery,
    Empty,
    Unreadable,
    ConfirmDiscard(DraftId),
    Restored(DraftId),
    Missing,
    LeaveStart,
    LeavePending(Leave),
    ConfirmCopyReplacement,
    StaleCopy,
    SavingCopy,
    ReviewNewerEdits(Leave),
    SavedCopy,
    ModifiedAfterSave,
    LeaveCompleted(Leave),
}

impl State {
    pub fn is_comparison(self) -> bool {
        matches!(self, Self::Comparison { .. } | Self::StaleComparison)
    }
}

/// Stable control identity. Save a copy keeps its slot when its label changes to Retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Cancel,
    Compare,
    SaveAs,
    Back,
    KeepOne,
    UseDisk,
    ReplaceDisk,
    ConfirmUseDisk,
    ConfirmReplaceDisk,
    SaveCopy,
    Close,
    RestoreCopy(DraftId),
    RequestDiscard(DraftId),
    ConfirmDiscard(DraftId),
    RetryRead,
    RetryCheckpoint,
    Done,
    RequestLeave(Leave),
    AlternateLocation,
    ConfirmCopyReplacement,
    SimulateEdit,
    SimulateCheckpoint,
    SimulateDiskChange,
    RefreshComparison,
    ContinueLeave,
    ToggleStagedSaves,
    AdvanceEdit,
    FinishSave,
}

impl Action {
    /// Plain answers such as Cancel, Continue and Keep both have no icon. They
    /// would compete with the choice that loses work. Neither do sample controls.
    fn tool(self) -> Option<Tool> {
        match self {
            Self::Compare => Some(Tool::Compare),
            Self::SaveAs | Self::SaveCopy => Some(Tool::SaveCopy),
            Self::Back => Some(Tool::Back),
            Self::RestoreCopy(_) => Some(Tool::RestoreCopy),
            Self::RequestDiscard(_)
            | Self::ConfirmDiscard(_)
            | Self::UseDisk
            | Self::ConfirmUseDisk => Some(Tool::Discard),
            Self::ReplaceDisk | Self::ConfirmReplaceDisk | Self::ConfirmCopyReplacement => {
                Some(Tool::ReplaceFile)
            }
            Self::RetryRead | Self::RetryCheckpoint | Self::RefreshComparison => Some(Tool::Retry),
            Self::Cancel
            | Self::KeepOne
            | Self::Close
            | Self::Done
            | Self::RequestLeave(_)
            | Self::AlternateLocation
            | Self::SimulateEdit
            | Self::SimulateCheckpoint
            | Self::SimulateDiskChange
            | Self::ContinueLeave
            | Self::ToggleStagedSaves
            | Self::AdvanceEdit
            | Self::FinishSave => None,
        }
    }
}

/// Capture this from the displayed choice, including for keyboard activation.
#[derive(Clone, Debug)]
pub struct Decision {
    generation: Arc<()>,
    action: Action,
}

impl Decision {
    pub fn id(&self) -> Action {
        self.action
    }
}

pub struct Choice {
    pub label: &'static str,
    pub accessible_name: String,
    pub tool: Option<Tool>,
    pub decision: Decision,
}

pub struct View {
    pub state: State,
    pub title: &'static str,
    pub message: &'static str,
    pub error: Option<&'static str>,
    pub notice: Option<&'static str>,
    pub save_result: Option<String>,
    pub file_name: Option<&'static str>,
    pub versions: Cow<'static, [conflict::Version]>,
    pub proposed_copy_name: Option<String>,
    pub copy_name_label: &'static str,
    pub destination: Option<String>,
    pub pending_action: Option<&'static str>,
    pub drafts: Vec<RecoveryDraft>,
    /// Only available choices, in keyboard order.
    pub choices: Vec<Choice>,
    pub preferred_focus: Action,
}

impl View {
    pub fn simulation_group_label(&self) -> Option<&'static str> {
        (self.state == State::SavingCopy).then_some(copy::GALLERY_SIMULATION)
    }

    pub fn heading_summary(&self) -> &'static str {
        match self.state {
            State::Conflict => conflict::SUMMARY,
            State::SaveFailed => conflict::SAVE_FAILED_SUMMARY,
            _ => self.message,
        }
    }

    pub fn error_summary(&self) -> Option<&'static str> {
        self.error.map(|error| {
            if self.state == State::SaveFailed {
                conflict::READ_ONLY_FOLDER
            } else {
                error
            }
        })
    }

    pub fn keep_both_hint(&self) -> Option<&'static str> {
        matches!(self.state, State::Comparison { save_failed: false })
            .then_some(conflict::KEEP_BOTH)
    }

    pub fn scroll_hint(&self, above: bool, below: bool) -> Option<&'static str> {
        match (above, below) {
            (true, true) => Some(recovery::MORE_BOTH_WAYS),
            (true, false) => Some(recovery::MORE_ABOVE),
            (false, true) => Some(self.version_scroll_hint(false)),
            (false, false) => None,
        }
    }

    pub fn is_recovery_list(&self) -> bool {
        matches!(self.state, State::Recovery | State::Unreadable)
    }

    pub fn version_scroll_hint(&self, stacked_comparison: bool) -> &'static str {
        if stacked_comparison {
            conflict::SCROLL_FOR_EDITS
        } else {
            conflict::SCROLL_HINT
        }
    }

    pub fn comparison_resolution(&self) -> Option<(&'static str, &'static str)> {
        (matches!(self.state, State::Comparison { .. })
            && self
                .choices
                .iter()
                .any(|choice| choice.decision.id() == Action::UseDisk))
        .then_some((conflict::KEEP_ONE_TITLE, conflict::KEEP_ONE_MESSAGE))
    }

    fn add_loss_choices(&mut self, generation: &Arc<()>) {
        self.add(
            generation,
            Action::UseDisk,
            conflict::USE_DISK,
            conflict::USE_DISK,
        );
        self.add(
            generation,
            Action::ReplaceDisk,
            conflict::REPLACE_DISK,
            conflict::REPLACE_DISK,
        );
    }

    fn add(
        &mut self,
        generation: &Arc<()>,
        action: Action,
        label: &'static str,
        accessible_name: impl Into<String>,
    ) {
        self.add_tool(generation, action, action.tool(), label, accessible_name);
    }

    /// Add a choice whose words, in this state, name another tool than usual.
    fn add_tool(
        &mut self,
        generation: &Arc<()>,
        action: Action,
        tool: Option<Tool>,
        label: &'static str,
        accessible_name: impl Into<String>,
    ) {
        self.choices.push(Choice {
            label,
            accessible_name: accessible_name.into(),
            tool,
            decision: Decision {
                generation: generation.clone(),
                action,
            },
        });
    }
}

pub struct Example {
    sample: GallerySample,
    state: Option<State>,
    drafts: Vec<&'static recovery::DraftSnapshot>,
    read_failed: bool,
    checkpoint_failed: bool,
    checkpoint_retried: bool,
    conflict_checkpoint_saved: bool,
    disk_changed_again: bool,
    copy: CopyWorkflow,
    staged_saves: bool,
    // Keep occupied paths across pending actions within one launcher run.
    saved_destinations: BTreeSet<(Location, String)>,
    generation: Arc<()>,
}

impl Example {
    pub const LAUNCHER_COUNT: usize = GallerySample::ALL.len();

    pub fn launchers() -> [Self; Self::LAUNCHER_COUNT] {
        GallerySample::ALL.map(Self::for_gallery_sample)
    }

    pub fn launcher_label(&self) -> &'static str {
        self.sample.label()
    }

    pub fn new(sample: Sample) -> Self {
        Self::for_gallery_sample(GallerySample::Existing(sample))
    }

    fn for_gallery_sample(sample: GallerySample) -> Self {
        use GallerySample::Existing;
        let drafts = match sample {
            Existing(Sample::Recovery | Sample::Unreadable) => recovery::DRAFTS.to_vec(),
            _ => Vec::new(),
        };
        let mut example = Self {
            sample,
            state: None,
            drafts,
            read_failed: sample == Existing(Sample::Unreadable),
            checkpoint_failed: sample == Existing(Sample::Recovery),
            checkpoint_retried: false,
            conflict_checkpoint_saved: false,
            disk_changed_again: false,
            copy: CopyWorkflow::new(State::SaveFailed),
            staged_saves: false,
            saved_destinations: BTreeSet::new(),
            generation: Arc::new(()),
        };
        example.state = Some(example.initial());
        example
    }

    fn initial(&self) -> State {
        use GallerySample::Existing;
        match self.sample {
            Existing(Sample::Conflict) => State::Conflict,
            Existing(Sample::SaveFailed) => State::SaveFailed,
            GallerySample::Missing => State::Missing,
            GallerySample::InterruptedLeave => State::LeaveStart,
            Existing(Sample::Unreadable) if self.read_failed => State::Unreadable,
            Existing(Sample::Recovery | Sample::Unreadable) if !self.drafts.is_empty() => {
                State::Recovery
            }
            Existing(Sample::Recovery | Sample::Unreadable | Sample::Empty) => State::Empty,
        }
    }

    pub fn reopen(&mut self) {
        self.checkpoint_retried = false;
        self.conflict_checkpoint_saved = false;
        self.disk_changed_again = false;
        self.copy = CopyWorkflow::new(State::SaveFailed);
        self.staged_saves = false;
        self.saved_destinations.clear();
        self.generation = Arc::new(());
        self.state = Some(self.initial());
    }

    /// None means the example was dismissed. Repainting preserves pending decisions.
    pub fn view(&self) -> Option<View> {
        self.view_with_comparison_space(false)
    }

    /// A roomy comparison presents the loss choices directly below the versions.
    pub fn view_with_comparison_space(&self, roomy: bool) -> Option<View> {
        use Action::*;
        let state = self.state?;
        let (title, message, preferred_focus) = match state {
            State::Conflict => (conflict::TITLE, copy::UNSAVED, Cancel),
            State::SaveFailed => (conflict::SAVE_FAILED_TITLE, copy::UNSAVED, SaveAs),
            State::Comparison { .. } => (conflict::COMPARE_TITLE, conflict::COMPARE_SUMMARY, Back),
            State::StaleComparison => (conflict::STALE_TITLE, conflict::STALE_SUMMARY, Back),
            State::KeepOne => (conflict::KEEP_ONE_TITLE, conflict::KEEP_ONE_MESSAGE, Back),
            State::ConfirmUseDisk { .. } => {
                (conflict::DISCARD_TITLE, conflict::DISCARD_MESSAGE, Back)
            }
            State::ConfirmReplaceDisk { .. } => {
                (conflict::REPLACE_TITLE, conflict::REPLACE_MESSAGE, Back)
            }
            State::CopyName { .. } if self.uses_save_as() => (
                file_states::SAVE_AS_TITLE,
                file_states::SAVE_AS_MESSAGE,
                Back,
            ),
            State::CopyName { .. } => (conflict::COPY_TITLE, conflict::COPY_MESSAGE, Back),
            State::KeptBoth => (conflict::COPIED, conflict::COPIED_MESSAGE, Done),
            State::KeptDisk => (conflict::OPENED_DISK, conflict::OPENED_DISK_MESSAGE, Done),
            State::KeptEdits => (
                conflict::REPLACED_DISK,
                conflict::REPLACED_DISK_MESSAGE,
                Done,
            ),
            State::Recovery | State::Unreadable => (copy::RECOVERY, copy::DRAFTS_NOTICE, Close),
            State::Empty => (copy::RECOVERY, copy::EMPTY, Done),
            State::ConfirmDiscard(_) => (copy::DISCARD_TITLE, copy::DISCARD_WARNING, Cancel),
            State::Restored(_) => (copy::RESTORED, copy::COPY_NOTICE, Done),
            State::Missing => (
                file_states::MISSING_TITLE,
                file_states::MISSING_MESSAGE,
                Cancel,
            ),
            State::LeaveStart => (file_states::LEAVE_TITLE, file_states::LEAVE_MESSAGE, Cancel),
            State::LeavePending(_) => (
                file_states::LEAVE_PENDING_TITLE,
                file_states::LEAVE_PENDING_MESSAGE,
                Cancel,
            ),
            State::SavingCopy => (copy::SAVING_COPY, "", Cancel),
            State::ReviewNewerEdits(_) => (file_states::LEAVE_PENDING_TITLE, "", Cancel),
            State::ConfirmCopyReplacement => (
                file_states::OCCUPIED_TITLE,
                file_states::OCCUPIED_MESSAGE,
                Back,
            ),
            State::StaleCopy => (
                file_states::STALE_TITLE,
                conflict::SAVE_FAILED_SUMMARY,
                Back,
            ),
            State::SavedCopy => (
                file_states::SAVED_TITLE,
                file_states::SAVED_MESSAGE,
                self.receipt_exit(),
            ),
            State::ModifiedAfterSave => (
                file_states::EDITED_TITLE,
                file_states::EDITED_MESSAGE,
                self.receipt_exit(),
            ),
            State::LeaveCompleted(leave) => (file_states::SAVED_TITLE, leave.completed(), Done),
        };
        let mut view = View {
            state,
            title,
            message,
            preferred_focus,
            error: None,
            save_result: None,
            notice: self
                .checkpoint_retried
                .then_some(recovery::CHECKPOINT_SUCCEEDED),
            file_name: None,
            versions: Cow::Borrowed(&[]),
            proposed_copy_name: None,
            copy_name_label: if self.uses_save_as() {
                file_states::FILE_NAME_LABEL
            } else {
                COPY_NAME_LABEL
            },
            destination: None,
            pending_action: self.copy.pending_action(state),
            drafts: Vec::new(),
            choices: Vec::new(),
        };
        let generation = &self.generation;
        if matches!(
            state,
            State::Conflict
                | State::Comparison { .. }
                | State::StaleComparison
                | State::KeepOne
                | State::ConfirmUseDisk { .. }
                | State::ConfirmReplaceDisk { .. }
                | State::Missing
                | State::LeavePending(_)
                | State::ReviewNewerEdits(_)
        ) {
            view.file_name = Some(copy::NAME);
        }
        if self.conflict_checkpoint_saved
            && matches!(
                state,
                State::Conflict
                    | State::Comparison { .. }
                    | State::StaleComparison
                    | State::KeepOne
                    | State::ConfirmReplaceDisk { .. }
                    | State::CopyName { .. }
            )
        {
            view.notice = Some(conflict::CHECKPOINT_SUCCEEDED);
        }
        match state {
            State::Conflict => {
                view.add(generation, Cancel, en::CANCEL, copy::KEEP_EDITING);
                view.add(generation, Compare, copy::COMPARE, copy::COMPARE);
                view.add(generation, SaveAs, copy::SAVE_COPY, copy::SAVE_COPY);
                if !self.conflict_checkpoint_saved {
                    let label = conflict::SIMULATE_CHECKPOINT;
                    view.add(generation, SimulateCheckpoint, label, label);
                }
            }
            State::SaveFailed
            | State::Missing
            | State::LeaveStart
            | State::LeavePending(_)
            | State::ConfirmCopyReplacement
            | State::StaleCopy
            | State::SavingCopy
            | State::ReviewNewerEdits(_)
            | State::SavedCopy
            | State::ModifiedAfterSave
            | State::LeaveCompleted(_) => self.project_file_state(&mut view),
            State::Comparison { save_failed } => {
                view.versions = Cow::Borrowed(if self.disk_changed_again {
                    &conflict::UPDATED_VERSIONS
                } else {
                    &conflict::VERSIONS
                });
                view.add(generation, Back, copy::BACK, copy::BACK);
                if !save_failed && roomy {
                    view.add_loss_choices(generation);
                } else if !save_failed {
                    view.add(
                        generation,
                        KeepOne,
                        conflict::KEEP_ONE,
                        conflict::KEEP_ONE_TITLE,
                    );
                }
                view.add(generation, SaveAs, copy::SAVE_COPY, copy::SAVE_COPY);
                if !save_failed && !self.disk_changed_again {
                    let label = conflict::SIMULATE_DISK_CHANGE;
                    view.add(generation, SimulateDiskChange, label, label);
                }
            }
            State::StaleComparison => {
                view.versions = Cow::Borrowed(&conflict::STALE_VERSIONS);
                view.add(generation, Back, copy::BACK, copy::BACK);
                view.add(
                    generation,
                    RefreshComparison,
                    conflict::REFRESH,
                    conflict::REFRESH,
                );
            }
            State::KeepOne => {
                view.add(generation, Back, copy::BACK, copy::BACK);
                view.add_loss_choices(generation);
            }
            State::ConfirmUseDisk { .. } | State::ConfirmReplaceDisk { .. } => {
                let (action, label) = if matches!(state, State::ConfirmUseDisk { .. }) {
                    (ConfirmUseDisk, conflict::DISCARD_EDITS)
                } else {
                    (ConfirmReplaceDisk, conflict::REPLACE_FILE)
                };
                view.add(generation, Back, copy::BACK, copy::BACK);
                view.add(generation, action, label, label);
            }
            State::CopyName { .. } => {
                view.proposed_copy_name = Some(self.copy.name.clone());
                if self.sample != GallerySample::Existing(Sample::Conflict) {
                    view.destination = Some(self.copy.location.path().to_owned());
                }
                view.add(generation, Back, copy::BACK, copy::BACK);
                let (tool, save) = if self.uses_save_as() {
                    (Tool::Save, file_states::SAVE)
                } else {
                    (Tool::SaveCopy, conflict::SAVE)
                };
                view.add_tool(generation, SaveCopy, Some(tool), save, save);
            }
            State::KeptBoth | State::KeptDisk | State::KeptEdits => {
                let disk = if self.disk_changed_again {
                    &conflict::UPDATED_OPENED_DISK_VERSIONS
                } else {
                    &conflict::OPENED_DISK_VERSIONS
                };
                view.versions = match state {
                    State::KeptBoth => {
                        Cow::Owned(conflict::saved_copy_versions(&self.copy.name, &disk[0]))
                    }
                    State::KeptDisk => Cow::Borrowed(disk),
                    _ => Cow::Borrowed(&conflict::REPLACED_DISK_VERSIONS),
                };
                if self.sample == GallerySample::Existing(Sample::SaveFailed)
                    && state == State::KeptBoth
                {
                    view.destination = Some(self.copy.target());
                }
                view.add(generation, Done, copy::DONE, copy::DONE);
            }
            State::Recovery | State::Unreadable | State::Empty => {
                if state == State::Empty {
                    view.add(generation, Done, copy::DONE, copy::DONE);
                } else {
                    view.add(generation, Close, copy::CLOSE, copy::CLOSE);
                }
                if state == State::Unreadable {
                    view.error = Some(recovery::PARTIAL_READ);
                    if self.drafts.is_empty() {
                        view.error = Some(copy::UNREADABLE);
                        view.title = recovery::UNREADABLE_TITLE;
                        view.message = copy::NONE_READABLE;
                    }
                    view.add(generation, RetryRead, copy::RETRY, copy::RETRY_READ);
                } else if self.checkpoint_failed {
                    view.error = Some(recovery::CHECKPOINT_FAILED);
                    view.add(
                        generation,
                        RetryCheckpoint,
                        recovery::RETRY_CHECKPOINT,
                        recovery::RETRY_CHECKPOINT,
                    );
                }
                for snapshot in &self.drafts {
                    let draft = snapshot.payload.draft;
                    view.drafts.push(draft);
                    view.add(
                        generation,
                        RestoreCopy(draft.id),
                        copy::RESTORE,
                        copy::draft_action(copy::RESTORE, draft),
                    );
                    view.add(
                        generation,
                        RequestDiscard(draft.id),
                        copy::DISCARD,
                        copy::draft_action(copy::DISCARD, draft),
                    );
                }
            }
            State::ConfirmDiscard(id) | State::Restored(id) => {
                let draft = self
                    .drafts
                    .iter()
                    .map(|snapshot| snapshot.payload.draft)
                    .find(|draft| draft.id == id)
                    .expect("displayed draft");
                view.drafts.push(draft);
                if state == State::ConfirmDiscard(id) {
                    if id == DraftId::Untitled {
                        view.message = recovery::DISCARDED_UNSAVED_WARNING;
                    }
                    view.add(generation, Cancel, en::CANCEL, en::CANCEL);
                    view.add(
                        generation,
                        ConfirmDiscard(id),
                        recovery::DISCARD_DRAFT,
                        copy::draft_action(recovery::DISCARD_DRAFT, draft),
                    );
                } else {
                    view.add(generation, Done, copy::DONE, copy::DONE);
                }
            }
        }
        Some(view)
    }

    pub fn is_current(&self, decision: &Decision) -> bool {
        Arc::ptr_eq(&self.generation, &decision.generation)
    }

    /// Only this generation's projected choices can be returned. Even an identical
    /// retry error consumes the old decision and all its siblings.
    #[must_use]
    pub fn activate(&mut self, decision: &Decision) -> bool {
        if matches!(decision.action, Action::RestoreCopy(_)) {
            return self.restore_copy(decision).is_some();
        }
        if decision.action == Action::SaveCopy || !self.is_current(decision) {
            return false;
        }
        self.generation = Arc::new(());
        self.checkpoint_retried = decision.action == Action::RetryCheckpoint;
        let current = self.state.expect("current decision has a visible state");
        self.state = match decision.action {
            Action::Cancel if matches!(current, State::ConfirmDiscard(_)) => Some(self.initial()),
            Action::Cancel
                if matches!(current, State::LeavePending(_) | State::ReviewNewerEdits(_)) =>
            {
                self.copy.leave = None;
                Some(State::LeaveStart)
            }
            Action::Cancel if current == State::SavingCopy => {
                self.copy.flight = None;
                self.copy.leave.map(State::LeavePending)
            }
            Action::Cancel | Action::Close | Action::Done => None,
            Action::Compare => Some(State::Comparison {
                save_failed: current == State::SaveFailed,
            }),
            Action::SimulateCheckpoint => {
                self.conflict_checkpoint_saved = true;
                Some(current)
            }
            Action::SimulateDiskChange => {
                self.disk_changed_again = true;
                Some(State::StaleComparison)
            }
            Action::RefreshComparison => Some(State::Comparison { save_failed: false }),
            Action::Back => Some(match current {
                State::ConfirmUseDisk {
                    from_comparison: false,
                }
                | State::ConfirmReplaceDisk {
                    from_comparison: false,
                } => State::KeepOne,
                State::KeepOne
                | State::ConfirmUseDisk {
                    from_comparison: true,
                }
                | State::ConfirmReplaceDisk {
                    from_comparison: true,
                } => State::Comparison { save_failed: false },
                State::Comparison { save_failed: true } => State::SaveFailed,
                State::CopyName { .. } => {
                    if self.copy.origin == State::SaveFailed {
                        self.copy.location = Location::Original;
                        self.copy.name.clone_from(&self.copy.failed_name);
                    }
                    self.copy.origin
                }
                State::ConfirmCopyReplacement | State::StaleCopy => {
                    self.copy.pending_revision = None;
                    file_states::naming(self.copy.origin)
                }
                State::SaveFailed | State::SavedCopy | State::ModifiedAfterSave
                    if let Some(leave) = self.copy.leave =>
                {
                    State::LeavePending(leave)
                }
                _ => self.initial(),
            }),
            Action::SaveAs => Some(if current == State::SaveFailed {
                self.attempt_copy()
            } else {
                self.copy.origin = current;
                file_states::naming(current)
            }),
            Action::AlternateLocation => {
                self.copy.location = Location::Alternate;
                self.copy.origin = current;
                Some(file_states::naming(current))
            }
            Action::RequestLeave(leave) => {
                let revision = self.copy.revision;
                self.copy = CopyWorkflow::new(current);
                if self.staged_saves {
                    self.copy.revision = revision;
                }
                self.copy.leave = Some(leave);
                Some(State::LeavePending(leave))
            }
            Action::ConfirmCopyReplacement => {
                Some(if self.copy.pending_revision == Some(self.copy.revision) {
                    self.write_copy()
                } else {
                    State::StaleCopy
                })
            }
            Action::SimulateEdit => {
                self.copy.revision += 1;
                Some(if current == State::SavedCopy {
                    State::ModifiedAfterSave
                } else {
                    current
                })
            }
            Action::ContinueLeave => self.copy.ready_to_leave().map(State::LeaveCompleted),
            Action::ToggleStagedSaves => {
                self.staged_saves = !self.staged_saves;
                Some(current)
            }
            Action::AdvanceEdit => {
                self.copy.revision += 1;
                Some(current)
            }
            Action::FinishSave => Some(self.finish_copy()),
            Action::KeepOne => Some(State::KeepOne),
            Action::UseDisk => Some(State::ConfirmUseDisk {
                from_comparison: matches!(self.state, Some(State::Comparison { .. })),
            }),
            Action::ReplaceDisk => Some(State::ConfirmReplaceDisk {
                from_comparison: matches!(self.state, Some(State::Comparison { .. })),
            }),
            Action::ConfirmUseDisk => Some(State::KeptDisk),
            Action::ConfirmReplaceDisk => Some(State::KeptEdits),
            Action::SaveCopy => unreachable!("copy requires a filename"),
            Action::RetryRead => {
                self.read_failed = false;
                self.drafts.push(recovery::LIGHTHOUSE);
                Some(self.initial())
            }
            Action::RetryCheckpoint => {
                self.checkpoint_failed = false;
                Some(self.initial())
            }
            Action::RestoreCopy(_) => unreachable!("restore returns a draft payload"),
            Action::RequestDiscard(id) => Some(State::ConfirmDiscard(id)),
            Action::ConfirmDiscard(id) => {
                self.drafts.retain(|draft| draft.payload.draft.id != id);
                Some(self.initial())
            }
        };
        true
    }

    /// Simulate saving the current edits under the submitted single filename.
    #[must_use]
    pub fn submit_copy(&mut self, decision: &Decision, name: &str) -> bool {
        if decision.action != Action::SaveCopy
            || !self.is_current(decision)
            || !matches!(self.state, Some(State::CopyName { .. }))
            || field::validate(name, COPY_NAME_BYTES).is_err()
            || matches!(name.trim(), "" | "." | "..")
            || name.contains(['/', '\\'])
            || name.trim().eq_ignore_ascii_case(copy::NAME)
        {
            return false;
        }
        self.copy.name = name.to_owned();
        self.generation = Arc::new(());
        self.state = Some(self.attempt_copy());
        true
    }
}
