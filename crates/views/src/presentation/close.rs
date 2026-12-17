use super::{Model, Presenter, SAMPLE, Snapshot, en};
use std::sync::atomic::{AtomicU64, Ordering};

/// Keep the request from the displayed confirmation, including across redraws.
/// A new request at the same snapshot has a different identity.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct CloseRequest {
    snapshot: Snapshot,
    id: u64,
}

#[derive(Clone, Copy)]
pub enum CloseAnswer {
    Cancel,
    Discard,
}

impl CloseRequest {
    fn new(snapshot: Snapshot) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("close request identifiers exhausted");
        Self { snapshot, id }
    }

    /// Stable across redraws and repeated close attempts. Unlike a pointer,
    /// this cannot be reused after a cancelled request is dropped.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub const TITLE: &str = en::DISCARD_CHANGES;
    pub const WARNING: &str = en::CLOSE_WARNING;
    pub const CANCEL: &str = en::CANCEL;
    pub const DISCARD: &str = en::DISCARD;
}

impl Presenter {
    pub fn is_editable(&self) -> bool {
        matches!(self.0, Model::Sample(_))
    }

    pub fn pending_close(&self) -> Option<CloseRequest> {
        match &self.0 {
            Model::Sample(sample) => sample.close,
            Model::Gallery(_) => None,
        }
    }

    /// Only a clean document can close immediately. Compare committed bytes
    /// here, outside the input path, independently of undo depth or preedit.
    #[must_use = "a pending confirmation must keep the window open"]
    pub fn request_close(&mut self) -> Option<CloseRequest> {
        let Model::Sample(sample) = &mut self.0 else {
            return None;
        };
        let snapshot = sample.session.snapshot();
        if let Some(request) = sample.close
            && request.snapshot == snapshot
        {
            return Some(request);
        }
        sample.close = (sample.text() != SAMPLE).then(|| CloseRequest::new(snapshot));
        sample.close
    }

    /// Consume only this request. A late reply cannot dismiss a newer prompt.
    #[must_use]
    pub fn answer_close(&mut self, request: &CloseRequest, answer: CloseAnswer) -> bool {
        let Model::Sample(sample) = &mut self.0 else {
            return false;
        };
        if sample.close != Some(*request) {
            return false;
        }
        sample.close = None;
        matches!(answer, CloseAnswer::Discard) && request.snapshot == sample.session.snapshot()
    }
}
