//! A leave decision owns its destination until the presenter permits leaving.
use crate::presentation::{
    CloseAnswer, CloseRequest, Presenter,
    files::{Draft, Opened, labels},
};
use std::path::PathBuf;

pub enum Continuation {
    Close,
    New,
    Open(Opened),
}

pub struct Decision {
    request: CloseRequest,
    next: Continuation,
}

#[must_use]
pub enum Transition {
    Proceed(Continuation),
    Confirm(Decision),
    Stay,
}

impl Decision {
    /// A presenter supplied at launch can already be awaiting Close or New.
    pub fn pending(presenter: &Presenter) -> Option<Self> {
        let request = presenter.pending_close()?;
        let next = if request.is_new() {
            Continuation::New
        } else {
            Continuation::Close
        };
        Some(Self { request, next })
    }

    pub fn start(presenter: &mut Presenter, next: Continuation) -> Transition {
        // A repeated Close must leave the existing decision (including Open) intact.
        if presenter.pending_close().is_some() {
            return Transition::Stay;
        }
        let request = match next {
            Continuation::Close => presenter.request_close(),
            Continuation::New | Continuation::Open(_) => presenter.request_new(),
        };
        match request {
            Some(request) => Transition::Confirm(Self { request, next }),
            None => Transition::Proceed(next),
        }
    }

    pub fn request(&self) -> CloseRequest {
        self.request
    }

    pub fn warning(&self) -> &'static str {
        match self.next {
            Continuation::Open(_) => labels::REPLACE,
            _ => self.request.warning(),
        }
    }

    pub fn answer(
        self,
        presenter: &mut Presenter,
        request: CloseRequest,
        answer: CloseAnswer,
    ) -> Transition {
        if request != self.request || presenter.pending_close() != Some(request) {
            return Transition::Confirm(self);
        }
        let leave = match self.next {
            Continuation::Close => presenter.answer_close(&request, answer),
            Continuation::New | Continuation::Open(_) => presenter.answer_new(&request, answer),
        };
        if leave {
            Transition::Proceed(self.next)
        } else {
            Transition::Stay
        }
    }

    /// Check the binding before saved clears the presenter's pending request.
    pub fn saved(self, presenter: &mut Presenter, draft: Draft, path: PathBuf) -> Transition {
        if presenter.pending_close() == Some(self.request) && presenter.saved(draft, path) {
            Transition::Proceed(self.next)
        } else {
            Transition::Confirm(self)
        }
    }
}
