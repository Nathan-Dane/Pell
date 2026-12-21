use super::{Action, Arc, Decision, DraftId, Example, RecoveryDraft, State, copy};

/// The selected draft and its exact synthetic text at acceptance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoredCopy {
    pub draft: RecoveryDraft,
    pub text: &'static str,
}

/// Both projected revisions belong to the same immutable draft fixture.
#[derive(Debug)]
pub(in crate::presentation::gallery) struct DraftSnapshot {
    pub payload: RestoredCopy,
    pub edited_text: &'static str,
}

impl Example {
    /// Accept a displayed restore choice once and retain the original draft.
    #[must_use]
    pub fn restore_copy(&mut self, decision: &Decision) -> Option<RestoredCopy> {
        self.accept_restore(decision).map(|draft| draft.payload)
    }

    pub(in crate::presentation::gallery) fn accept_restore(
        &mut self,
        decision: &Decision,
    ) -> Option<&'static DraftSnapshot> {
        let Action::RestoreCopy(id) = decision.action else {
            return None;
        };
        if !self.is_current(decision)
            || !matches!(self.state, Some(State::Recovery | State::Unreadable))
        {
            return None;
        }
        let draft = *self
            .drafts
            .iter()
            .find(|draft| draft.payload.draft.id == id)?;
        self.state = Some(State::Restored(id));
        self.generation = Arc::new(());
        self.checkpoint_retried = false;
        Some(draft)
    }
}

macro_rules! snapshot {
    ($draft:expr, $body:literal) => {
        &DraftSnapshot {
            payload: RestoredCopy {
                draft: $draft,
                text: $body,
            },
            edited_text: concat!($body, "\n\nCheck these notes against the next count."),
        }
    };
}

pub(super) const DRAFTS: [&DraftSnapshot; 3] = [
    snapshot!(
        copy::DRAFTS[0],
        "Harbor survey\n\nFifteen gulls gathered on the outer breakwater. Check the west steps at low tide."
    ),
    snapshot!(
        copy::DRAFTS[1],
        "Island survey\n\nSix eiders sheltered in the west inlet. Ice covered the steps to the lookout."
    ),
    snapshot!(
        copy::DRAFTS[2],
        "Field reminders\n\nBring a spare battery and a dry bag."
    ),
];

pub(super) const LIGHTHOUSE: &DraftSnapshot = snapshot!(
    RecoveryDraft {
        id: DraftId::Lighthouse,
        name: "Lighthouse.md",
        origin: "North point",
        modified: "Modified December 7, 15:10",
    },
    "Lighthouse walk\n\nThe path to North point was clear after sunrise."
);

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::gallery::{
        documents::{Collection, Focus, Sample},
        find::Finder,
        patterns::Sample as RecoverySample,
    };

    #[test]
    fn restored_tab_uses_the_captured_snapshot_for_metadata_edit_and_undo() {
        const CAPTURED: &DraftSnapshot = snapshot!(
            RecoveryDraft {
                id: DraftId::Island,
                name: "Island revision.md",
                origin: "West lookout",
                modified: "Modified December 9, 18:02",
            },
            "Captured island revision\r\n\r\nEiders at the west lookout.\r\n"
        );
        let mut recovery = Example::new(RecoverySample::Recovery);
        recovery.drafts[1] = CAPTURED;
        let decision = recovery
            .view()
            .expect("recovery list")
            .choices
            .into_iter()
            .find(|choice| choice.decision.id() == Action::RestoreCopy(DraftId::Island))
            .expect("Island restore choice")
            .decision;
        let mut documents = Collection::new(Sample::Many);
        let Focus::Row(id) = documents
            .restore_copy(&mut recovery, &decision)
            .expect("restore accepted")
        else {
            panic!("restore focuses the new tab");
        };
        recovery.drafts[1] = DRAFTS[1];
        recovery.reopen();

        let view = documents.view();
        let row = *view.rows().iter().find(|row| row.id == id).expect("copy");
        assert_eq!(row.recovery(), Some(CAPTURED.payload.draft));
        assert_eq!(row.body(), CAPTURED.payload.text);
        assert!(row.details().contains(CAPTURED.payload.draft.modified));

        let mut finder = Finder::new(row.find_document());
        finder.bind_row_reading(row, None);
        let edit = finder.view().revision_target().expect("copy edit target");
        finder.simulate_edit(&edit).expect("edit captured payload");
        let edited = finder.view().reading_state();
        assert_eq!(edited.text(), CAPTURED.edited_text);
        finder.bind_row_reading(row, Some(edited));
        assert_eq!(finder.view().text(), CAPTURED.edited_text);
        let undo = finder.view().undo_target().expect("copy undo target");
        finder.undo_edit(&undo).expect("undo to captured payload");
        assert_eq!(finder.view().text(), CAPTURED.payload.text);
    }
}
