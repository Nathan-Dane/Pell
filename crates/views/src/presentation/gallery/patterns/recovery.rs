use super::{DraftId, RecoveryDraft};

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
