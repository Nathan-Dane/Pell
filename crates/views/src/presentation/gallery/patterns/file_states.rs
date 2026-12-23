use super::{Action, Example, GallerySample, Sample, State, View, conflict, copy, en};
use crate::tool::Tool;

pub const MISSING_SAMPLE: &str = "Missing disk file";
pub const LEAVE_SAMPLE: &str = "Interrupted leave";
pub const MISSING_TITLE: &str = "This file is missing";
pub const MISSING_MESSAGE: &str =
    "The file is no longer on disk. Your unsaved edits are still here.";
pub const SAVE_AS: &str = "Save As…";
pub const SAVE_AS_TITLE: &str = "Save As";
pub const SAVE_AS_MESSAGE: &str = "Choose a name to save your edits.";
pub const FILE_NAME_LABEL: &str = "Filename";
pub const SAVE: &str = "Save";
pub const ALTERNATE: &str = "Choose another location…";
pub const OCCUPIED_TITLE: &str = "Replace this file?";
pub const OCCUPIED_MESSAGE: &str =
    "A file already exists at this destination. Replacing it will remove its contents.";
pub const SIMULATE_EDIT: &str = "Simulate a newer edit";
pub const EDITED_TITLE: &str = "Newer edits are unsaved";
pub const EDITED_MESSAGE: &str = "Only the earlier edits were saved.";
pub const STALE_TITLE: &str = "Save request expired";
pub const NEWER_EDITS: &str = "The document changed. Review the destination again before saving.";
pub const SAVED_TITLE: &str = "Edits saved";
pub const SAVED_MESSAGE: &str = "Your edits were saved to the sample destination.";
pub const LEAVE_TITLE: &str = "Interrupt a pending action";
pub const LEAVE_MESSAGE: &str = "Choose what to do with the modified sample document.";
pub const LEAVE_PENDING_TITLE: &str = "Save your edits first?";
pub const LEAVE_PENDING_MESSAGE: &str =
    "The requested action will wait until the current edits are saved.";
pub const CONTINUE: &str = "Continue";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Leave {
    New,
    Open,
    Close,
}

impl Leave {
    pub(super) const ALL: [Self; 3] = [Self::New, Self::Open, Self::Close];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::New => "New note",
            Self::Open => "Open Tide log.md",
            Self::Close => "Close note",
        }
    }

    pub(super) fn completed(self) -> &'static str {
        match self {
            Self::New => "New sample note opened.",
            Self::Open => "Tide log.md opened in the sample.",
            Self::Close => "Sample note closed.",
        }
    }

    fn pending(self) -> &'static str {
        match self {
            Self::New => "After saving · New note",
            Self::Open => "After saving · Open Tide log.md",
            Self::Close => "After saving · Close note",
        }
    }

    fn paused(self) -> &'static str {
        match self {
            Self::New => "Opening a new note is paused",
            Self::Open => "Opening Tide log.md is paused",
            Self::Close => "Closing the note is paused",
        }
    }

    fn next(self) -> &'static str {
        match self {
            Self::New => "Next · New note",
            Self::Open => "Next · Open Tide log.md",
            Self::Close => "Next · Close note",
        }
    }

    fn next_during_save(self, newer_edits: bool) -> &'static str {
        match (self, newer_edits) {
            (Self::New, false) => "Next · New",
            (Self::Open, false) => "Next · Open",
            (Self::Close, false) => "Next · Close",
            (Self::New, true) => "Newer edits pending · New paused",
            (Self::Open, true) => "Newer edits pending · Open paused",
            (Self::Close, true) => "Newer edits pending · Close paused",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Location {
    Original,
    Alternate,
}

impl Location {
    pub fn path(self) -> &'static str {
        match self {
            Self::Original => "Survey / Field notes",
            Self::Alternate => "Survey / Exports",
        }
    }

    pub fn is_occupied(self, name: &str) -> bool {
        self == Self::Alternate && name.eq_ignore_ascii_case(conflict::COPY_NAME)
    }
}

pub(super) struct CopyWorkflow {
    pub origin: State,
    pub location: Location,
    pub name: String,
    pub failed_name: String,
    pub revision: u64,
    pub pending_revision: Option<u64>,
    saved_revision: Option<u64>,
    pub leave: Option<Leave>,
    pub flight: Option<CopyFlight>,
    staged_receipt: Option<(Location, String)>,
}

pub(super) struct CopyFlight {
    location: Location,
    name: String,
    revision: u64,
    leave: Leave,
}

impl CopyWorkflow {
    pub fn new(origin: State) -> Self {
        Self {
            origin,
            location: Location::Original,
            name: conflict::COPY_NAME.to_owned(),
            failed_name: conflict::COPY_NAME.to_owned(),
            revision: 1,
            pending_revision: None,
            saved_revision: None,
            leave: None,
            flight: None,
            staged_receipt: None,
        }
    }

    pub fn target(&self) -> String {
        format!("{} / {}", self.location.path(), self.name)
    }

    pub fn ready_to_leave(&self) -> Option<Leave> {
        self.leave
            .filter(|_| self.saved_revision == Some(self.revision))
    }

    pub fn pending_action(&self, state: State) -> Option<&'static str> {
        let leave = self.leave?;
        match state {
            State::LeaveStart | State::LeaveCompleted(_) => None,
            State::SavedCopy => Some(leave.next()),
            State::SavingCopy => {
                let flight = self.flight.as_ref().expect("displayed save attempt");
                Some(
                    flight
                        .leave
                        .next_during_save(self.revision != flight.revision),
                )
            }
            State::StaleCopy | State::ModifiedAfterSave | State::ReviewNewerEdits(_) => {
                Some(leave.paused())
            }
            State::ConfirmCopyReplacement if self.pending_revision != Some(self.revision) => {
                Some(leave.paused())
            }
            _ => Some(leave.pending()),
        }
    }

    fn target_key(&self) -> (Location, String) {
        (self.location, self.name.to_ascii_lowercase())
    }

    fn record_receipt(&mut self) {
        self.pending_revision = None;
        self.saved_revision = Some(self.revision);
    }
}

pub(super) fn naming(origin: State) -> State {
    State::CopyName {
        from_comparison: matches!(origin, State::Comparison { .. }),
    }
}

impl Example {
    pub(super) fn uses_save_as(&self) -> bool {
        matches!(
            self.sample,
            GallerySample::Missing | GallerySample::InterruptedLeave
        )
    }

    pub(super) fn receipt_exit(&self) -> Action {
        if self.copy.leave.is_some() {
            Action::Back
        } else {
            Action::Done
        }
    }

    pub(super) fn attempt_copy(&mut self) -> State {
        self.copy.saved_revision = None;
        if self.copy_will_fail() {
            self.write_copy()
        } else if self.copy.location.is_occupied(&self.copy.name)
            || self.saved_destinations.contains(&self.copy.target_key())
        {
            self.copy.pending_revision = Some(self.copy.revision);
            State::ConfirmCopyReplacement
        } else {
            self.write_copy()
        }
    }

    fn copy_will_fail(&self) -> bool {
        self.copy.location == Location::Original
            && matches!(
                self.sample,
                GallerySample::Existing(Sample::SaveFailed) | GallerySample::InterruptedLeave
            )
    }

    pub(super) fn write_copy(&mut self) -> State {
        if self.staged_saves {
            self.copy.pending_revision = None;
            self.copy.flight = Some(CopyFlight {
                location: self.copy.location,
                name: self.copy.name.clone(),
                revision: self.copy.revision,
                leave: self.copy.leave.expect("staged leave"),
            });
            State::SavingCopy
        } else if self.copy_will_fail() {
            self.copy.failed_name.clone_from(&self.copy.name);
            State::SaveFailed
        } else {
            self.record_copy()
        }
    }

    pub(super) fn finish_copy(&mut self) -> State {
        let flight = self.copy.flight.take().expect("displayed save attempt");
        if flight.location == Location::Original {
            self.copy.failed_name = flight.name;
            return State::SaveFailed;
        }
        self.saved_destinations
            .insert((flight.location, flight.name.to_ascii_lowercase()));
        self.copy.saved_revision = Some(flight.revision);
        self.copy.staged_receipt = Some((flight.location, flight.name));
        if self.copy.revision == flight.revision {
            State::LeaveCompleted(flight.leave)
        } else {
            State::ReviewNewerEdits(flight.leave)
        }
    }

    fn record_copy(&mut self) -> State {
        self.saved_destinations.insert(self.copy.target_key());
        self.copy.record_receipt();
        if self.uses_save_as() {
            State::SavedCopy
        } else {
            State::KeptBoth
        }
    }

    pub(super) fn project_file_state(&self, view: &mut View) {
        use Action::*;
        let state = view.state;
        let generation = &self.generation;
        match state {
            State::SaveFailed => {
                if self.copy.leave.is_some() {
                    view.add(generation, Back, copy::BACK, copy::BACK);
                } else {
                    view.add(generation, Cancel, en::CANCEL, copy::KEEP_EDITING);
                    view.add(generation, Compare, copy::COMPARE, copy::COMPARE);
                }
                view.destination = Some(self.copy.target());
                view.error = Some(copy::SAVE_FAILED);
                view.add(generation, AlternateLocation, ALTERNATE, ALTERNATE);
                let retry = Some(Tool::Retry);
                view.add_tool(generation, SaveAs, retry, copy::RETRY, copy::RETRY_SAVE);
            }
            State::Missing | State::LeavePending(_) | State::ReviewNewerEdits(_) => {
                if state == State::Missing {
                    view.destination =
                        Some(format!("{} / {}", Location::Original.path(), copy::NAME));
                }
                if matches!(state, State::ReviewNewerEdits(_)) {
                    let (_, name) = self
                        .copy
                        .staged_receipt
                        .as_ref()
                        .expect("displayed receipt");
                    view.save_result = Some(copy::copy_saved_with_newer_edits(name));
                }
                view.add(generation, Cancel, en::CANCEL, copy::KEEP_EDITING);
                view.add_tool(generation, SaveAs, Some(Tool::SaveAs), SAVE_AS, SAVE_AS);
            }
            State::LeaveStart => {
                view.add(generation, Cancel, en::CANCEL, en::CANCEL);
                for leave in Leave::ALL {
                    view.add(
                        generation,
                        RequestLeave(leave),
                        leave.label(),
                        leave.label(),
                    );
                }
                let label = if self.staged_saves {
                    copy::IMMEDIATE_SAVES
                } else {
                    copy::STAGE_SAVES
                };
                view.add(generation, ToggleStagedSaves, label, label);
            }
            State::SavingCopy => {
                let flight = self.copy.flight.as_ref().expect("displayed save attempt");
                view.destination = Some(format!("{} / {}", flight.location.path(), flight.name));
                view.add(generation, Cancel, en::CANCEL, en::CANCEL);
                view.add(
                    generation,
                    AdvanceEdit,
                    copy::ADVANCE_EDIT,
                    copy::ADVANCE_EDIT,
                );
                view.add(generation, FinishSave, copy::FINISH_SAVE, copy::FINISH_SAVE);
            }
            State::ConfirmCopyReplacement | State::StaleCopy => {
                view.destination = Some(self.copy.target());
                view.add(generation, Back, copy::BACK, copy::BACK);
                if state == State::StaleCopy {
                    view.error = Some(NEWER_EDITS);
                } else {
                    if self.copy.pending_revision == Some(self.copy.revision) {
                        view.add(generation, SimulateEdit, SIMULATE_EDIT, SIMULATE_EDIT);
                    }
                    view.add(
                        generation,
                        ConfirmCopyReplacement,
                        conflict::REPLACE_FILE,
                        format!("{} · {}", conflict::REPLACE_FILE, self.copy.target()),
                    );
                }
            }
            State::SavedCopy | State::ModifiedAfterSave | State::LeaveCompleted(_) => {
                if self.staged_saves && matches!(state, State::LeaveCompleted(_)) {
                    let (location, name) = self
                        .copy
                        .staged_receipt
                        .as_ref()
                        .expect("displayed receipt");
                    view.destination = Some(format!("{} / {name}", location.path()));
                    view.save_result = Some(copy::copy_saved(name));
                } else {
                    view.destination = Some(self.copy.target());
                }
                if view.preferred_focus == Back {
                    view.add(generation, Back, copy::BACK, copy::BACK);
                } else {
                    view.add(generation, Done, copy::DONE, copy::DONE);
                }
                if state == State::SavedCopy {
                    view.add(generation, SimulateEdit, SIMULATE_EDIT, SIMULATE_EDIT);
                    if self.copy.ready_to_leave().is_some() {
                        view.add(generation, ContinueLeave, CONTINUE, CONTINUE);
                    }
                }
            }
            _ => unreachable!("file workflow presentation"),
        }
    }
}
