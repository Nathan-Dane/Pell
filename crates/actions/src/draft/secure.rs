use super::*;

/// A single queue entry, even when Cancel and a new attempt name identical text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SecureRequest {
    pub(super) attempt: u64,
    open: OpenId,
    pub(super) snapshot: Snapshot,
    pub(super) generation: u64,
    pub(super) number: u64,
    pub(super) epoch: u64,
}

/// Evidence for this attempt only. Verify the whole set again before commit,
/// then compare each answer with the live session in the committing update.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Secured {
    pub(super) request: SecureRequest,
    pub(super) draft: DraftIdentity,
}

impl Capture {
    pub(super) fn cancel(&mut self) {
        if self.request.is_some()
            && let Some(link) = &self.link
        {
            link.authorize(None);
        }
        self.request = None;
        self.secured = None;
    }

    pub(super) fn paused(&self) -> bool {
        self.link.as_ref().is_some_and(keeper::Link::paused)
    }
}

impl Session {
    /// Queue behind any older work. Busy means retry after a reply or slot
    /// release. The worker checks the setting even if previously paused.
    pub fn secure(
        &mut self,
        attempt: u64,
        open: OpenId,
        snapshot: Snapshot,
    ) -> Result<SecureRequest, Rejection> {
        if self.snapshot() != snapshot {
            return Err(Rejection::Stale);
        }
        let capture = self.draft.as_mut().ok_or(Rejection::Stale)?;
        capture.poll();
        if capture.request.is_some() {
            return Err(Rejection::Busy);
        }
        let link = capture.link.as_ref().ok_or(Rejection::Stale)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let request = SecureRequest {
            attempt,
            open,
            snapshot,
            generation: capture.generation,
            number: NEXT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .expect("secure identifiers exhausted"),
            epoch: link.epoch(),
        };
        let text = self.document.capture_checkpoint()?;
        if !capture.send(Message {
            generation: capture.generation,
            revision: snapshot.revision,
            change: Change::Checkpoint { text },
            epoch: request.epoch,
            secure: Some(request),
        }) {
            return Err(Rejection::Busy);
        }
        capture
            .link
            .as_ref()
            .expect("attached")
            .authorize(Some(request));
        capture.request = Some(request);
        capture.alignment = Alignment::Aligned;
        capture.checkpoint = Some(snapshot.revision);
        Ok(request)
    }

    pub fn cancel_secure(&mut self, request: SecureRequest) {
        if let Some(capture) = self.draft.as_mut()
            && capture.request == Some(request)
        {
            capture.cancel();
        }
    }

    /// None is pending. A superseded or failed request has no authority.
    pub fn secured(&mut self, request: SecureRequest) -> Result<Option<Secured>, Rejection> {
        let capture = self.draft.as_mut().ok_or(Rejection::Stale)?;
        capture.poll();
        if capture.request != Some(request) {
            return Err(Rejection::Stale);
        }
        Ok(capture.secured)
    }

    pub fn still_secured(&mut self, attempt: u64, open: OpenId, answer: Secured) -> bool {
        let request = answer.request;
        request.attempt == attempt
            && request.open == open
            && self.snapshot() == request.snapshot
            && self.secured(request) == Ok(Some(answer))
    }
}
