use super::{Action, Arc, Decision, DraftId, Example, RecoveryDraft, State, copy};

/// The selected draft and its exact synthetic text at acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoredCopy {
    pub draft: RecoveryDraft,
    pub text: &'static str,
}

pub(in crate::presentation::gallery) fn draft(id: DraftId) -> RecoveryDraft {
    copy::DRAFTS
        .into_iter()
        .chain([LIGHTHOUSE])
        .find(|draft| draft.id == id)
        .expect("recovery fixture")
}

impl Example {
    /// Accept a displayed restore choice once and retain the original draft.
    #[must_use]
    pub fn restore_copy(&mut self, decision: &Decision) -> Option<RestoredCopy> {
        let Action::RestoreCopy(id) = decision.action else {
            return None;
        };
        if !self.is_current(decision)
            || !matches!(self.state, Some(State::Recovery | State::Unreadable))
        {
            return None;
        }
        let draft = *self.drafts.iter().find(|draft| draft.id == id)?;
        self.state = Some(State::Restored(id));
        self.generation = Arc::new(());
        self.checkpoint_retried = false;
        Some(RestoredCopy {
            draft,
            text: revision(id, false),
        })
    }
}

pub(in crate::presentation::gallery) fn revision(id: DraftId, edited: bool) -> &'static str {
    macro_rules! text {
        ($body:literal) => {
            if edited {
                concat!($body, "\n\nCheck these notes against the next count.")
            } else {
                $body
            }
        };
    }
    match id {
        DraftId::Harbor => text!(
            "Harbor survey\n\nFifteen gulls gathered on the outer breakwater. Check the west steps at low tide."
        ),
        DraftId::Island => text!(
            "Island survey\n\nSix eiders sheltered in the west inlet. Ice covered the steps to the lookout."
        ),
        DraftId::Untitled => text!("Field reminders\n\nBring a spare battery and a dry bag."),
        DraftId::Lighthouse => {
            text!("Lighthouse walk\n\nThe path to North point was clear after sunrise.")
        }
    }
}

pub(super) const LIGHTHOUSE: RecoveryDraft = RecoveryDraft {
    id: DraftId::Lighthouse,
    name: "Lighthouse.md",
    origin: "North point",
    modified: "Modified December 7, 15:10",
};

pub(super) const UNREADABLE_TITLE: &str = "Draft unavailable";
pub(super) const PARTIAL_READ: &str =
    "Could not read Lighthouse.md. The draft is still in recovery.";
pub(super) const CHECKPOINT_FAILED: &str = "The sample checkpoint failed. You can retry it.";
pub(super) const CHECKPOINT_SUCCEEDED: &str = "Sample recovery checkpoint succeeded.";
pub(super) const MORE_ABOVE: &str = "Scroll to see more above";
pub(super) const MORE_BOTH_WAYS: &str = "Scroll to see more above and below";
pub(super) const RETRY_CHECKPOINT: &str = "Retry checkpoint";
pub(super) const DISCARDED_UNSAVED_WARNING: &str =
    "This is the only recovery copy. You can’t undo this.";
pub(super) const DISCARD_DRAFT: &str = "Discard draft";
