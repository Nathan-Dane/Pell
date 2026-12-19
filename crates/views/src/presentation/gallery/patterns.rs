use super::en::patterns as copy;
use crate::{en, presentation::field};
use std::{borrow::Cow, sync::Arc};

mod conflict;
mod recovery;
pub use conflict::{COPY_NAME_BYTES, COPY_NAME_EMPTY, COPY_NAME_ERROR, COPY_NAME_LABEL};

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
    pub decision: Decision,
}

pub struct View {
    pub state: State,
    pub title: &'static str,
    pub message: &'static str,
    pub error: Option<&'static str>,
    pub notice: Option<&'static str>,
    pub file_name: Option<&'static str>,
    pub versions: Cow<'static, [conflict::Version]>,
    pub proposed_copy_name: Option<&'static str>,
    pub drafts: Vec<RecoveryDraft>,
    /// Only available choices, in keyboard order.
    pub choices: Vec<Choice>,
    pub preferred_focus: Action,
}

impl View {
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
        self.choices.push(Choice {
            label,
            accessible_name: accessible_name.into(),
            decision: Decision {
                generation: generation.clone(),
                action,
            },
        });
    }
}

pub struct Example {
    sample: Sample,
    state: Option<State>,
    drafts: Vec<RecoveryDraft>,
    read_failed: bool,
    checkpoint_failed: bool,
    checkpoint_retried: bool,
    saved_copy_name: Option<String>,
    generation: Arc<()>,
}

impl Example {
    pub fn new(sample: Sample) -> Self {
        let drafts = match sample {
            Sample::Recovery | Sample::Unreadable => copy::DRAFTS.to_vec(),
            _ => Vec::new(),
        };
        let mut example = Self {
            sample,
            state: None,
            drafts,
            read_failed: sample == Sample::Unreadable,
            checkpoint_failed: sample == Sample::Recovery,
            checkpoint_retried: false,
            saved_copy_name: None,
            generation: Arc::new(()),
        };
        example.state = Some(example.initial());
        example
    }

    fn initial(&self) -> State {
        match self.sample {
            Sample::Conflict => State::Conflict,
            Sample::SaveFailed => State::SaveFailed,
            Sample::Unreadable if self.read_failed => State::Unreadable,
            Sample::Recovery | Sample::Unreadable if !self.drafts.is_empty() => State::Recovery,
            Sample::Recovery | Sample::Unreadable | Sample::Empty => State::Empty,
        }
    }

    pub fn reopen(&mut self) {
        self.checkpoint_retried = false;
        self.saved_copy_name = None;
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
            State::KeepOne => (conflict::KEEP_ONE_TITLE, conflict::KEEP_ONE_MESSAGE, Back),
            State::ConfirmUseDisk { .. } => {
                (conflict::DISCARD_TITLE, conflict::DISCARD_MESSAGE, Back)
            }
            State::ConfirmReplaceDisk { .. } => {
                (conflict::REPLACE_TITLE, conflict::REPLACE_MESSAGE, Back)
            }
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
        };
        let mut view = View {
            state,
            title,
            message,
            preferred_focus,
            error: None,
            notice: self
                .checkpoint_retried
                .then_some(recovery::CHECKPOINT_SUCCEEDED),
            file_name: None,
            versions: Cow::Borrowed(&[]),
            proposed_copy_name: None,
            drafts: Vec::new(),
            choices: Vec::new(),
        };
        let generation = &self.generation;
        if matches!(
            state,
            State::Conflict
                | State::SaveFailed
                | State::Comparison { .. }
                | State::KeepOne
                | State::ConfirmUseDisk { .. }
                | State::ConfirmReplaceDisk { .. }
        ) {
            view.file_name = Some(copy::NAME);
        }
        match state {
            State::Conflict | State::SaveFailed => {
                view.add(generation, Cancel, en::CANCEL, copy::KEEP_EDITING);
                view.add(generation, Compare, copy::COMPARE, copy::COMPARE);
                if state == State::SaveFailed {
                    view.error = Some(copy::SAVE_FAILED);
                    view.add(generation, SaveAs, copy::RETRY, copy::RETRY_SAVE);
                } else {
                    view.add(generation, SaveAs, copy::SAVE_COPY, copy::SAVE_COPY);
                }
            }
            State::Comparison { save_failed } => {
                view.versions = Cow::Borrowed(&conflict::VERSIONS);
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
                view.proposed_copy_name = Some(conflict::COPY_NAME);
                view.add(generation, Back, copy::BACK, copy::BACK);
                view.add(generation, SaveCopy, conflict::SAVE, conflict::SAVE);
            }
            State::KeptBoth | State::KeptDisk | State::KeptEdits => {
                view.versions = match state {
                    State::KeptBoth => Cow::Owned(conflict::saved_copy_versions(
                        self.saved_copy_name
                            .as_deref()
                            .expect("submitted copy name"),
                    )),
                    State::KeptDisk => Cow::Borrowed(&conflict::OPENED_DISK_VERSIONS),
                    _ => Cow::Borrowed(&conflict::REPLACED_DISK_VERSIONS),
                };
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
                for &draft in &self.drafts {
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
                let draft = *self
                    .drafts
                    .iter()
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
        if decision.action == Action::SaveCopy || !self.is_current(decision) {
            return false;
        }
        self.generation = Arc::new(());
        self.checkpoint_retried = decision.action == Action::RetryCheckpoint;
        self.state = match decision.action {
            Action::Cancel if matches!(self.state, Some(State::ConfirmDiscard(_))) => {
                Some(self.initial())
            }
            Action::Cancel | Action::Close | Action::Done => None,
            Action::Compare => Some(State::Comparison {
                save_failed: self.state == Some(State::SaveFailed),
            }),
            Action::Back => Some(match self.state {
                Some(
                    State::ConfirmUseDisk {
                        from_comparison: false,
                    }
                    | State::ConfirmReplaceDisk {
                        from_comparison: false,
                    },
                ) => State::KeepOne,
                Some(
                    State::KeepOne
                    | State::ConfirmUseDisk {
                        from_comparison: true,
                    }
                    | State::ConfirmReplaceDisk {
                        from_comparison: true,
                    }
                    | State::CopyName {
                        from_comparison: true,
                    },
                ) => State::Comparison { save_failed: false },
                _ => self.initial(),
            }),
            Action::SaveAs => Some(if self.sample == Sample::SaveFailed {
                State::SaveFailed
            } else {
                State::CopyName {
                    from_comparison: matches!(self.state, Some(State::Comparison { .. })),
                }
            }),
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
            Action::RestoreCopy(id) => Some(State::Restored(id)),
            Action::RequestDiscard(id) => Some(State::ConfirmDiscard(id)),
            Action::ConfirmDiscard(id) => {
                self.drafts.retain(|draft| draft.id != id);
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
        self.saved_copy_name = Some(name.to_owned());
        self.generation = Arc::new(());
        self.state = Some(State::KeptBoth);
        true
    }
}
