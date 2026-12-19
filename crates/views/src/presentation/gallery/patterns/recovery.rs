use super::{DraftId, RecoveryDraft};

pub(super) const LIGHTHOUSE: RecoveryDraft = RecoveryDraft {
    id: DraftId::Lighthouse,
    name: "Lighthouse.md",
    origin: "North point",
    modified: "Modified December 7, 15:10",
};

pub(super) const UNREADABLE_TITLE: &str = "Draft unavailable";
pub(super) const CHECKPOINT_FAILED: &str =
    "The sample checkpoint failed. The recovery list is still available.";
pub(super) const RETRY_CHECKPOINT: &str = "Retry checkpoint";
pub(super) const DISCARDED_UNSAVED_WARNING: &str =
    "This is the only recovery copy. You can’t undo this.";
pub(super) const DISCARD_DRAFT: &str = "Discard draft";
