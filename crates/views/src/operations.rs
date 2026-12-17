//! A leave decision owns its destination until the presenter permits leaving.
use crate::presentation::{
    CloseAnswer, CloseRequest, Presenter,
    files::{Draft, Opened},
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
    pub fn at_launch(presenter: &mut Presenter) -> Option<Self> {
        let request = presenter.pending_close()?;
        // Only the original decision owns the staged document. A presenter
        // launched without it must keep its current document.
        if request.is_open() {
            let _ = presenter.answer_open(&request, CloseAnswer::Cancel);
            return None;
        }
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
            Continuation::New => presenter.request_new(),
            Continuation::Open(_) => presenter.request_open(),
        };
        match request {
            Some(request) => Transition::Confirm(Self { request, next }),
            None => Transition::Proceed(next),
        }
    }

    pub fn request(&self) -> CloseRequest {
        self.request
    }

    pub fn is_replacement(&self) -> bool {
        !matches!(self.next, Continuation::Close)
    }

    pub fn warning(&self) -> &'static str {
        self.request.warning()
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
            Continuation::New => presenter.answer_new(&request, answer),
            Continuation::Open(_) => presenter.answer_open(&request, answer),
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
