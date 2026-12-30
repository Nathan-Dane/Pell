mod close_check;
pub(crate) use close_check::Checking;
pub use close_check::{CloseCheck, ClosePoll, CloseRefusal, CloseReply, CloseScope, CloseWork};
mod coordination;
pub(crate) use coordination::SystemOpens;
mod recheck;
pub use coordination::{OpenReply, OpenResult, OpenWork, WriteWork};
pub(crate) use recheck::Rechecks;
pub use recheck::{RecheckReply, RecheckWork};

use super::{
    Continuation, CreateReceipt, Decision, DeliveryOutcome, FileDelivery, FileError, FileJob,
    FileOutcome, FileReview, FileScope, FileSource, Picker, Transition,
};
use crate::presentation::{
    CloseAnswer, CloseRequest, Inspection, Presenter,
    files::{Opened, SaveRefusal},
};
use crate::window::{Screen, WindowSessions};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Open,
    Save,
    SaveAs,
}

#[derive(Default)]
pub enum FilePhase {
    #[default]
    Idle,
    Menu,
    Picking(FileKind),
    Working {
        kind: FileKind,
        path: PathBuf,
    },
    Failed {
        kind: FileKind,
        path: Option<PathBuf>,
        error: FileError,
    },
}

impl FilePhase {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Working { path, .. } => Some(path),
            Self::Failed { path, .. } => path.as_deref(),
            _ => None,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Working { .. })
    }
}

#[must_use]
pub enum PickerCompletion {
    Failed,
    Job(FileJob),
}

#[must_use]
pub enum FileCompletion {
    Activate(super::OpenId),
    Failed,
    Opened(Opened),
    Saved,
    Proceed(Continuation),
}

/// One child file operation and an independent pending leave decision.
#[derive(Default)]
pub struct FileLifecycle {
    generation: u64,
    phase: FilePhase,
    decision: Option<Decision>,
    review: Option<FileReview>,
    // A missing original or expired comparison requires a fresh name
    // through every picker in this attempt, even if the original returns.
    create_only: bool,
}

impl FileLifecycle {
    pub fn renewal_deadline(&self) -> Option<Instant> {
        self.decision()?.renewing.map(|(deadline, _)| deadline)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn phase(&self) -> &FilePhase {
        &self.phase
    }

    /// Transient failures and reviews own their feedback until dismissal.
    /// Only a matching write may add its recorded destination and history.
    pub fn save_feedback<'a>(
        &self,
        presenter: &'a Presenter,
        transient: Option<&str>,
    ) -> Option<&'a SaveRefusal> {
        if transient.is_some() {
            return None;
        }
        let refusal = presenter.save_refusal()?;
        match self.phase {
            FilePhase::Working { .. } | FilePhase::Picking(_) => None,
            FilePhase::Failed { .. } => {
                (refusal.latest.as_ref()?.id == self.generation).then_some(refusal)
            }
            FilePhase::Idle | FilePhase::Menu => Some(refusal),
        }
    }

    pub fn review(&self) -> Option<&FileReview> {
        if matches!(self.phase, FilePhase::Failed { .. }) {
            self.review.as_ref()
        } else {
            None
        }
    }

    pub fn decision(&self) -> Option<&Decision> {
        self.decision.as_ref()
    }

    pub fn set_decision(&mut self, decision: Decision) {
        self.decision = Some(decision);
    }

    pub fn take_decision(&mut self) -> Option<Decision> {
        self.decision.take()
    }

    /// Cancel retires only the decision. An admitted write can still report
    /// its own receipt, even if another tab has returned to the front.
    pub fn answer_locked(&self, answer: CloseAnswer) -> bool {
        self.cancel_only() && matches!(answer, CloseAnswer::Discard)
    }

    fn cancel_only(&self) -> bool {
        self.renewal_deadline().is_some()
            || matches!(
                self.phase,
                FilePhase::Picking(_) | FilePhase::Working { .. }
            )
    }

    pub fn answer_leave(
        &mut self,
        sessions: &mut WindowSessions,
        request: CloseRequest,
        answer: CloseAnswer,
    ) -> Option<Transition> {
        if self.answer_locked(answer) {
            return None;
        }
        if let Some((_, renewed)) = self.decision()?.renewing {
            if self.decision()?.request() != request || !sessions.renewing(renewed) {
                return None;
            }
            sessions.end_attempt(self);
            self.dismiss();
            return Some(Transition::Stay);
        }
        let transition = sessions.answer_decision(self.take_decision()?, request, answer);
        if matches!(transition, Transition::Stay) {
            sessions.end_attempt(self);
        }
        if !matches!(transition, Transition::Confirm(_)) {
            self.dismiss();
        }
        Some(transition)
    }

    fn retire_changed_review(&mut self, source: FileSource<'_>) {
        if self.review.as_ref().is_some_and(|r| {
            source.owns_session(&r.draft) && Some(r.draft.evidence()) != source.evidence()
        }) {
            self.review = None;
            self.create_only = true;
            if matches!(self.phase, FilePhase::Failed { .. }) {
                self.generation = next_generation();
                self.phase = FilePhase::Menu;
            }
        }
    }

    pub fn refresh_decision(&mut self, presenter: &mut Presenter) {
        if self.renewal_deadline().is_some() {
            return;
        }
        self.retire_changed_review(FileSource::Document(presenter));
        let Some(decision) = &mut self.decision else {
            return;
        };
        if let Some(request) = presenter.refresh_close(decision.request) {
            decision.request = request;
        } else {
            let late_result = presenter.newer_input(decision.request)
                && matches!(self.phase, FilePhase::Failed { .. });
            self.decision = None;
            if !late_result {
                self.dismiss();
            }
        }
    }

    pub fn scope(&self) -> FileScope {
        let decision = self.decision().map(Decision::request);
        match self.phase {
            FilePhase::Menu | FilePhase::Failed { .. } => {
                FileScope::Panel(self.generation, decision)
            }
            FilePhase::Working { .. } => FileScope::Busy,
            FilePhase::Idle | FilePhase::Picking(_) => {
                decision.map_or(FileScope::Background, FileScope::Confirmation)
            }
        }
    }

    pub fn open_menu(&mut self) {
        if !self.phase.is_busy() {
            self.generation = next_generation();
            self.review = None;
            self.phase = FilePhase::Menu;
        }
    }

    /// Retire the menu or native attempt while leaving any decision in place.
    pub fn dismiss(&mut self) {
        if !self.phase.is_busy() {
            if self.decision.is_none() {
                self.create_only = false;
            }
            self.review = None;
            self.phase = FilePhase::Idle;
        }
    }

    pub fn start_save(&mut self, source: FileSource<'_>) -> Result<FileJob, FileError> {
        if self.renewal_deadline().is_some()
            || !matches!(self.phase, FilePhase::Idle | FilePhase::Menu)
        {
            return Err(FileError::Stale);
        }
        let presenter = source
            .document()
            .filter(|p| p.can_save())
            .ok_or(FileError::Stale)?;
        let path = presenter.destination().ok_or(FileError::Stale)?.to_owned();
        let draft = match presenter.draft().map_err(FileError::capture) {
            Ok(draft) => draft,
            Err(FileError::Stale) => return Err(FileError::Stale),
            Err(error) => {
                self.generation = next_generation();
                self.phase = FilePhase::Failed {
                    kind: FileKind::Save,
                    path: Some(path),
                    error,
                };
                return Err(error);
            }
        };
        let version = draft.version().ok_or(FileError::Stale)?.clone();
        let job = FileJob::replace(next_generation(), FileKind::Save, draft, path, version);
        Ok(self.start_job(job, FileKind::Save))
    }

    pub fn confirm_replace(&mut self, source: FileSource<'_>) -> Option<FileJob> {
        if self.renewal_deadline().is_some() {
            return None;
        }
        self.retire_changed_review(source);
        if !self.review()?.can_replace_for(source) {
            return None;
        }
        let review = self.review.take()?;
        let job = FileJob::replace(
            next_generation(),
            FileKind::SaveAs,
            review.draft,
            review.path,
            review.expected?,
        );
        Some(self.start_job(job, FileKind::SaveAs))
    }

    fn start_job(&mut self, job: FileJob, kind: FileKind) -> FileJob {
        self.generation = job.id;
        self.review = None;
        self.phase = FilePhase::Working {
            kind,
            path: job.path().to_owned(),
        };
        job
    }

    pub fn start_picker(&mut self, kind: FileKind, source: FileSource<'_>) -> Option<Picker> {
        if self.renewal_deadline().is_some()
            || kind == FileKind::Save
            || !matches!(self.phase, FilePhase::Menu | FilePhase::Failed { .. })
            || (self.review.is_some() && kind != FileKind::SaveAs)
        {
            return None;
        }
        self.retire_changed_review(source);
        let generation = next_generation();
        let mut picker = Picker::start(generation, source, kind == FileKind::SaveAs)?;
        if kind == FileKind::SaveAs {
            self.create_only |= source
                .document()
                .is_some_and(Presenter::original_unavailable)
                || self
                    .review
                    .as_ref()
                    .is_some_and(|r| r.bound_conflict && r.is_missing());
            picker.create_only |= self.create_only;
        }
        self.generation = generation;
        self.phase = FilePhase::Picking(kind);
        Some(picker)
    }

    /// Whether the window still waits for this exact picker. A host checks it
    /// before a reply can change the phase, a panel or focus.
    pub fn awaits(&self, picker: &Picker) -> bool {
        picker.id == self.generation
            && matches!(self.phase, FilePhase::Picking(kind) if kind == picker.kind())
    }

    /// Resolve the current picker. Cancellation restores a review only if its
    /// prior baseline still belongs to the underlying session.
    pub fn picked<E>(
        &mut self,
        picker: Picker,
        source: FileSource<'_>,
        selected: Result<Option<PathBuf>, E>,
    ) -> Option<PickerCompletion> {
        if !self.awaits(&picker) {
            return None;
        }
        let kind = picker.kind();
        match picker.picked(self.generation, source, selected) {
            Some(Ok(job)) => Some(PickerCompletion::Job(self.start_job(job, kind))),
            Some(Err(error @ (FileError::Busy | FileError::Unavailable | FileError::Stale))) => {
                self.restore_review(source, Some((kind, error)));
                Some(PickerCompletion::Failed)
            }
            Some(Err(error)) => {
                self.review = None;
                self.phase = FilePhase::Failed {
                    kind,
                    path: None,
                    error,
                };
                Some(PickerCompletion::Failed)
            }
            None => {
                self.restore_review(source, None);
                None
            }
        }
    }

    fn restore_review(&mut self, source: FileSource<'_>, failure: Option<(FileKind, FileError)>) {
        self.generation = next_generation();
        self.phase = match &self.review {
            Some(review)
                if review.can_replace_for(source)
                    || (!review.can_replace()
                        && Some(review.draft.evidence()) == source.evidence()
                        && source.owns_session(&review.draft)) =>
            {
                FilePhase::Failed {
                    kind: review.kind,
                    path: Some(review.path.clone()),
                    error: failure.map_or_else(|| review.error(), |(_, error)| error),
                }
            }
            _ => {
                self.review = None;
                match failure {
                    Some((kind, error)) => FilePhase::Failed {
                        kind,
                        path: None,
                        error,
                    },
                    None => return self.dismiss(),
                }
            }
        };
    }

    /// Consume the matching delivery once, including a stale result for this
    /// attempt. Keep the decision available until an exact receipt completes it.
    pub fn deliver_document(
        &mut self,
        delivery: FileDelivery,
        presenter: &mut Presenter,
    ) -> Option<FileCompletion> {
        let result = self.finish(delivery, FileSource::Document(presenter))?;
        let completion = self.complete(result, Some(presenter));
        self.refresh_decision(presenter);
        Some(completion)
    }

    pub fn deliver_inspection(
        &mut self,
        delivery: FileDelivery,
        inspection: &Inspection,
    ) -> Option<FileCompletion> {
        let result = self.finish(delivery, FileSource::Inspection(inspection))?;
        Some(self.complete(result, None))
    }

    fn finish(
        &self,
        delivery: FileDelivery,
        source: FileSource<'_>,
    ) -> Option<Result<DeliveryOutcome, FileError>> {
        let FilePhase::Working { kind, ref path } = self.phase else {
            return None;
        };
        if delivery.kind() != kind {
            return None;
        }
        delivery.finish_for_lifecycle(self.generation, Some(path), source)
    }

    fn complete(
        &mut self,
        result: Result<DeliveryOutcome, FileError>,
        presenter: Option<&mut Presenter>,
    ) -> FileCompletion {
        let FilePhase::Working { kind, path } = std::mem::take(&mut self.phase) else {
            unreachable!("only accepted file work can deliver a result");
        };
        let completion = match result {
            Ok(DeliveryOutcome::Refused(attempt, expected, found_missing)) => {
                let error = attempt.error;
                if let Some(presenter) = presenter {
                    presenter.note_save_failure(attempt, expected, found_missing);
                }
                Err(error)
            }
            Ok(DeliveryOutcome::Activate(slot)) => Ok(FileCompletion::Activate(slot)),
            Ok(DeliveryOutcome::Finished(FileOutcome::Read(opened))) => {
                Ok(FileCompletion::Opened(opened))
            }
            Ok(DeliveryOutcome::Finished(FileOutcome::Written(receipt))) => {
                self.record(receipt, presenter)
            }
            Ok(DeliveryOutcome::Review(mut review)) => {
                let error = review.error();
                if let Some(conflict) = review.bound_conflict()
                    && let Some(presenter) = presenter
                {
                    presenter.note_disk_conflict(&mut review.draft, conflict);
                }
                drop(review.lease.take());
                self.review = Some(review);
                Err(error)
            }
            Err(error) => Err(error),
        };
        match completion {
            Ok(completion) => {
                self.dismiss();
                completion
            }
            Err(error) => {
                self.phase = FilePhase::Failed {
                    kind,
                    path: Some(path),
                    error,
                };
                FileCompletion::Failed
            }
        }
    }

    fn record(
        &mut self,
        receipt: CreateReceipt,
        presenter: Option<&mut Presenter>,
    ) -> Result<FileCompletion, FileError> {
        let presenter = presenter.ok_or(FileError::Stale)?;
        if let Some(decision) = self.decision.take() {
            let previous = decision.request();
            match decision.written(presenter, receipt) {
                Transition::Proceed(next) => return Ok(FileCompletion::Proceed(next)),
                Transition::Confirm(decision) => {
                    let renewed = previous != decision.request();
                    self.decision = Some(decision);
                    if renewed {
                        return Ok(FileCompletion::Saved);
                    }
                }
                // Keep the normal changed-document feedback, without a
                // question or staged replacement over the newer input.
                Transition::Stay => return Err(FileError::Stale),
            }
        } else if receipt.record(presenter) {
            return Ok(FileCompletion::Saved);
        }
        Err(FileError::Stale)
    }
}

impl WindowSessions {
    /// Start the active question after Ready or automatic advance. A
    /// replacement or a repeated close never gets a recovery choice.
    pub fn close_decision(&mut self) -> Transition {
        if !self.workspace.reviewing_close() || self.verification_deadline().is_some() {
            return Transition::Stay;
        }
        let Some(Screen::Example(p)) = self.workspace.active_mut() else {
            return Transition::Proceed(Continuation::Close);
        };
        let mut transition = Decision::start(p, Continuation::Close);
        if let Transition::Confirm(d) = &mut transition {
            self.offer_copy(d);
        }
        transition
    }

    fn offer_copy(&mut self, decision: &mut Decision) {
        let offered = self.eligible_copy(decision.request).is_some();
        if let Some(Screen::Example(p)) = self.workspace.active_mut() {
            p.set_close_offer(&mut decision.request, offered);
        }
    }

    /// This answer has no presenter-only equivalent. It requires the
    /// window's live checkpoint and can only proceed to verification.
    pub fn answer_close_anyway(&mut self, flow: &mut FileLifecycle, request: CloseRequest) -> bool {
        if flow.cancel_only()
            || flow
                .decision()
                .is_none_or(|d| d.request != request || d.is_replacement())
            || !request.offers_close_anyway()
        {
            return false;
        }
        let Some(copy) = self.eligible_copy(request) else {
            return false;
        };
        let Some((snapshot, evidence, _)) = self.active().and_then(Screen::close_state) else {
            return false;
        };
        if !self.workspace.accept_secured(snapshot, evidence, copy) {
            return false;
        }
        if let Some(Screen::Example(p)) = self.workspace.active_mut() {
            p.retire_close();
        }
        flow.decision = None;
        flow.dismiss();
        true
    }

    /// A failed or unsettled Save may introduce the first eligible reason.
    fn renew_after_save(&mut self, flow: &mut FileLifecycle, previous: CloseRequest, now: Instant) {
        let Some(d) = &mut flow.decision else { return };
        if d.is_replacement() || d.request == previous || !self.workspace.is_closing() {
            return;
        }
        if self.renew_checkpoint(d.request) {
            d.renewing = Some((now + close_check::CHECK_BUDGET, d.request));
            d.request = previous;
        } else {
            self.offer_copy(d);
        }
    }

    /// Poll on Keeper notifications and at the returned deadline. Cancel
    /// remains available against the displayed question throughout.
    pub fn poll_renewal(&mut self, flow: &mut FileLifecycle, now: Instant) -> Option<Instant> {
        if self.is_terminal() {
            return None;
        }
        let (deadline, request) = flow.decision()?.renewing?;
        if !self.renewing(request) {
            flow.decision = None;
            return None;
        }
        if !self.workspace.is_closing()
            || !matches!(self.active(), Some(Screen::Example(p))
            if p.pending_close() == Some(request) && !p.newer_input(request))
        {
            self.end_attempt(flow);
            self.close_notice = Some(crate::en::file::CLOSE_CHANGED);
            return None;
        }
        if self.poll_checkpoints(now >= deadline) {
            return Some(deadline);
        }
        self.end_renewal();
        let d = flow.decision.as_mut()?;
        d.renewing = None;
        d.request = request;
        self.refresh_file_decision(flow);
        if let Some(d) = &mut flow.decision {
            self.offer_copy(d)
        }
        None
    }

    /// Drop the entire leave attempt. An admitted write still belongs to
    /// its tab, as does a result that must be shown over newer input.
    pub fn end_attempt(&mut self, flow: &mut FileLifecycle) {
        if self.is_terminal() {
            return;
        }
        self.cancel_close();
        flow.decision = None;
        flow.create_only = false;
    }

    /// A recheck can end the question without authorizing the old intention.
    pub fn refresh_file_decision(&mut self, flow: &mut FileLifecycle) {
        if self.is_terminal() {
            return;
        }
        if let Some(Screen::Example(p)) = self.workspace.active_mut() {
            let deciding = flow.decision.is_some();
            flow.refresh_decision(p);
            if deciding && flow.decision.is_none() {
                self.end_attempt(flow);
            }
        }
    }

    pub fn parked_review(&self, owner: super::OpenId) -> Option<&FileLifecycle> {
        self.parked
            .get(&owner)
            .filter(|flow| flow.review().is_some())
    }

    pub fn recorded_save(&self, owner: super::OpenId) -> Option<&SaveRefusal> {
        if self.writer() == Some(owner) || self.holds_review(owner) {
            return None;
        }
        let (_, Screen::Example(p)) = self.items().find(|(id, _)| *id == owner)? else {
            return None;
        };
        p.save_refusal()
    }
}

fn next_generation() -> u64 {
    // Two hosts can act on the same path. Their callbacks still need distinct IDs.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("file generation exhausted")
}
