use super::{Action, Example, GallerySample, Sample, State, View, conflict, copy, en};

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
pub const EDITED_MESSAGE: &str = "The receipt still applies to the earlier revision.";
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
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
    receipt: Option<Receipt>,
    pub leave: Option<Leave>,
}

struct Receipt {
    location: Location,
    name: String,
    revision: u64,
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
            receipt: None,
            leave: None,
        }
    }

    pub fn target(&self) -> String {
        format!("{} / {}", self.location.path(), self.name)
    }

    pub fn ready_to_leave(&self) -> Option<Leave> {
        self.leave.filter(|_| {
            self.receipt
                .as_ref()
                .is_some_and(|receipt| receipt.revision == self.revision)
        })
    }

    pub fn target_is_occupied(&self) -> bool {
        self.location.is_occupied(&self.name)
            || self.receipt.as_ref().is_some_and(|receipt| {
                receipt.location == self.location && receipt.name.eq_ignore_ascii_case(&self.name)
            })
    }

    pub fn record_receipt(&mut self) {
        self.pending_revision = None;
        self.receipt = Some(Receipt {
            location: self.location,
            name: self.name.clone(),
            revision: self.revision,
        });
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
        if self.copy.location == Location::Original
            && matches!(
                self.sample,
                GallerySample::Existing(Sample::SaveFailed) | GallerySample::InterruptedLeave
            )
        {
            self.copy.failed_name.clone_from(&self.copy.name);
            State::SaveFailed
        } else if self.copy.target_is_occupied() {
            self.copy.pending_revision = Some(self.copy.revision);
            State::ConfirmCopyReplacement
        } else {
            self.record_copy()
        }
    }

    pub(super) fn record_copy(&mut self) -> State {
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
                view.add(generation, SaveAs, copy::RETRY, copy::RETRY_SAVE);
            }
            State::Missing | State::LeavePending(_) => {
                if state == State::Missing {
                    view.destination =
                        Some(format!("{} / {}", Location::Original.path(), copy::NAME));
                }
                view.add(generation, Cancel, en::CANCEL, copy::KEEP_EDITING);
                view.add(generation, SaveAs, SAVE_AS, SAVE_AS);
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
                view.destination = Some(self.copy.target());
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
