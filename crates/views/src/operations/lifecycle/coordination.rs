//! One window can load several files. Picker and system reads share admission.
//! Save and close decisions still use the original lifecycle.
use super::{
    FileCompletion, FileDelivery, FileError, FileJob, FileKind, FileLifecycle, FilePhase, Opened,
};
use crate::operations::{
    Decision, Files, JobOperation, OpenId, OpenTarget, ReadOutcome, ReadSource, Transition, read,
};
use crate::presentation::{CloseAnswer, CloseRequest};

use crate::window::{Screen, WindowSessions};
use std::{collections::VecDeque, path::PathBuf};

use crate::presentation::sidebar::Target;
use pell_actions::{
    browse::{BrowseError, ListedFile, PinnedFile},
    command::{Access, Definition},
};

type Targets = Vec<(OpenId, OpenTarget)>;

#[must_use]
pub struct WriteWork {
    job: FileJob,
    owner: OpenId,
    targets: Targets,
}

impl WriteWork {
    pub fn execute(self, files: Files) -> FileDelivery {
        self.job.execute_with_tabs(files, self.owner, &self.targets)
    }
}

struct ListedRequest {
    target: Target,
    file: ListedFile,
    pin: Option<PinnedFile>,
}

impl ListedRequest {
    fn read(
        &mut self,
        files: Files,
        targets: &Targets,
        loaded: Option<Opened>,
    ) -> Result<ReadOutcome, FileError> {
        if self.pin.is_none() {
            self.pin = Some(self.file.open().map_err(|error| match error {
                BrowseError::Missing | BrowseError::NotFolder | BrowseError::Replaced => {
                    FileError::Gone
                }
                BrowseError::Unsupported => FileError::UnsupportedFile,
                _ => FileError::Read,
            })?);
        }
        let pin = self.pin.as_ref().expect("activated file");
        if let Some(id) =
            OpenTarget::listed_owner(pin, targets).map_err(crate::operations::owner_error)?
        {
            return Ok(ReadOutcome::Activate(id, loaded));
        }
        let item = match loaded {
            Some(item) => item,
            None => files
                .open_pinned(pin)
                .map_err(crate::operations::read_error)?,
        };
        Ok(ReadOutcome::Opened(item))
    }
}

struct Request {
    listed: Option<Box<ListedRequest>>,
    id: u64,
    path: std::path::PathBuf,
    source: ReadSource,
    foreground: bool,
}

impl Request {
    fn system(path: PathBuf, foreground: bool) -> Self {
        Self {
            listed: None,
            id: super::next_generation(),
            path,
            source: ReadSource::System,
            foreground,
        }
    }
}

#[must_use]
pub struct OpenWork {
    request: Request,
    targets: Targets,
    loaded: Option<Opened>,
}

#[must_use]
pub struct OpenReply {
    request: Request,
    outcome: Result<ReadOutcome, FileError>,
    targets: Targets,
}

impl OpenReply {
    /// A successful read still needs ownership validation in finish_open.
    pub fn succeeded(&self) -> bool {
        self.outcome.is_ok()
    }

    pub fn path(&self) -> &std::path::Path {
        &self.request.path
    }

    pub fn generation(&self) -> u64 {
        self.request.id
    }
}

/// The flag permits foreground delivery. A native modal can still veto it.
#[must_use]
pub enum OpenResult {
    Retry(OpenWork),
    Ignore,
    Failed(std::path::PathBuf, FileError),
    Opened(Opened, bool),
    Activate(OpenId, bool),
}

impl WindowSessions {
    fn targets(&self) -> Targets {
        self.items()
            .filter_map(|(id, screen)| Some((id, screen.details()?.open_target()?)))
            .collect()
    }

    /// Check the exact attempt and draft before sending any bytes to storage.
    pub fn start_write(
        &mut self,
        flow: &mut FileLifecycle,
        job: FileJob,
    ) -> Result<WriteWork, FileError> {
        if self.is_terminal() {
            return Err(FileError::Stale);
        }
        let JobOperation::Write(write) = &job.operation else {
            return Err(FileError::Stale);
        };
        if !flow.working_on(&job, write.kind) {
            return Err(FileError::Stale);
        }
        let Some(owner) = self.active_id() else {
            return Err(flow.refuse(FileError::Stale));
        };
        let source = self.file_source();
        if !source.accepts(&write.draft)
            || (write.kind == FileKind::SaveAs
                && write.replace.is_some()
                && (source.create_only() || source.evidence() != Some(write.draft.evidence())))
        {
            return Err(flow.refuse(FileError::Stale));
        }
        if self.holds_review(owner) || !self.workspace.reserve_write(job.id) {
            return Err(flow.refuse(FileError::Busy));
        }
        self.cancel_close_check();
        self.abort_close_wait();
        self.rechecks.retire(owner);
        Ok(WriteWork {
            job,
            owner,
            targets: self.targets(),
        })
    }

    pub fn deliver_write(
        &mut self,
        flow: &mut FileLifecycle,
        delivery: FileDelivery,
    ) -> Option<(OpenId, FileCompletion)> {
        if self.is_terminal() {
            return None;
        }
        if flow.generation != delivery.id || delivery.kind() == FileKind::Open {
            return None;
        }
        let active = self.active_id();
        let owner = self.workspace.settle_write(delivery.id)?;
        let Some((_, Screen::Example(presenter))) =
            self.workspace.iter_mut().find(|(id, _)| *id == owner)
        else {
            // The original decision and its write belong to a retired session.
            // Neither may keep the replacement busy or mark it clean.
            *flow = FileLifecycle::default();
            return None;
        };
        let previous = flow.decision().map(Decision::request);
        let copying_conflict = delivery.kind() == FileKind::SaveAs
            && (presenter.original_conflict() || delivery.found_missing_original());
        let previous_name = (delivery.kind() == FileKind::SaveAs).then(|| {
            presenter
                .destination()
                .and_then(std::path::Path::file_name)
                .map(ToOwned::to_owned)
        });
        let result = flow.deliver_document(delivery, presenter)?;
        let renamed = previous_name.is_some_and(|old| {
            presenter.held_file().is_some_and(|(path, version)| {
                version.is_settled() && old.as_deref() != path.file_name()
            })
        });
        if matches!(
            result,
            FileCompletion::Proceed(crate::operations::Continuation::Close)
        ) && let Some((snapshot, evidence, _)) = presenter.close_state()
        {
            self.workspace.accept_close(snapshot, evidence, false);
        }
        // Keep the walk's protection through the receipt, even when a
        // failed save below ends the attempt.
        self.refresh_written_draft(owner, renamed);
        if previous.is_some()
            && flow.decision().is_none()
            && matches!(result, FileCompletion::Failed)
        {
            self.end_attempt(flow);
        }
        if let Some(previous) = previous
            && Some(owner) == active
        {
            if copying_conflict && matches!(result, FileCompletion::Saved) {
                self.withhold_copies(std::iter::once(owner));
            }
            self.renew_after_save(flow, previous, std::time::Instant::now());
        }
        if Some(owner) != active && matches!(result, FileCompletion::Failed) {
            self.parked.insert(owner, std::mem::take(flow));
        }
        Some((owner, result))
    }

    /// The early worker has its own channel, but precedes all queued
    /// deliveries even after New or a picker replaces the loading shell.
    pub fn start_launch(
        &mut self,
        flow: &mut FileLifecycle,
        job: FileJob,
    ) -> Result<OpenWork, FileError> {
        let work = self.start_open(flow, job)?;
        self.system.first = Some((work.request.id, work.request.path.clone()));
        Ok(work)
    }

    pub fn start_open(
        &mut self,
        flow: &mut FileLifecycle,
        job: FileJob,
    ) -> Result<OpenWork, FileError> {
        if self.is_terminal() {
            return Err(FileError::Stale);
        }
        if !flow.working_on(&job, FileKind::Open) || flow.decision.is_some() {
            return Err(FileError::Stale);
        }
        let JobOperation::Read(source) = job.operation else {
            return Err(FileError::Stale);
        };
        if !source.matches(self.file_source()) {
            return Err(flow.refuse(FileError::Stale));
        }
        self.system.yield_focus();
        let request = Request {
            listed: None,
            id: job.id,
            foreground: true,
            path: job.path,
            source,
        };
        let work = self
            .reserve_read(request)
            .map_err(|_| flow.refuse(FileError::Busy))?;
        flow.phase = FilePhase::Idle;
        flow.create_only = false;
        Ok(work)
    }

    pub const OPEN_LISTED: Definition = pell_actions::command::OPEN_LISTED;
    pub const REFRESH_FILES: Definition = Definition {
        id: "files.refresh",
        access: &[Access::View],
        purpose: "Refresh the displayed folder listings.",
    };

    fn focus_origin(&self) -> Option<ReadSource> {
        match self.file_source() {
            super::FileSource::Document(p) => p.draft_target().map(ReadSource::Document),
            super::FileSource::Inspection(i) => Some(ReadSource::Page(i.page_id())),
            super::FileSource::Empty => Some(ReadSource::Empty),
        }
    }

    pub fn start_listed_open(
        &mut self,
        target: &Target,
        focus: bool,
    ) -> Result<OpenWork, FileError> {
        if self.is_terminal() {
            return Err(FileError::Stale);
        }
        let file = self
            .browser()
            .resolve_file(target)
            .ok_or(FileError::Stale)?;
        let source = if focus {
            self.focus_origin().ok_or(FileError::Unavailable)?
        } else {
            ReadSource::Empty
        };
        let request = Request {
            id: super::next_generation(),
            path: file.label(),
            source,
            listed: Some(Box::new(ListedRequest {
                target: *target,
                file,
                pin: None,
            })),
            foreground: focus,
        };
        if focus {
            self.system.yield_focus();
        }
        self.reserve_read(request).map_err(|_| FileError::Busy)
    }

    fn reserve_read(&mut self, request: Request) -> Result<OpenWork, Request> {
        if self.is_terminal() {
            return Err(request);
        }
        self.abort_close_wait();
        if !self.workspace.reserve_read(request.id, request.foreground) {
            return Err(request);
        }
        self.cancel_close_check();
        Ok(OpenWork {
            request,
            targets: self.targets(),
            loaded: None,
        })
    }

    /// The worker stopped without a reply, including a failed thread start.
    pub fn fail_open(&mut self, generation: u64, path: std::path::PathBuf) -> OpenResult {
        self.system.retire_open(generation);
        let result = match self.workspace.resolve_open(generation, false) {
            Some(_) => OpenResult::Failed(path, FileError::Read),
            None => OpenResult::Ignore,
        };
        self.route_listed(generation, result)
    }

    pub fn finish_open(&mut self, reply: OpenReply) -> OpenResult {
        let id = reply.generation();
        let result = self.resolve_open(reply);
        self.route_listed(id, result)
    }

    fn resolve_open(&mut self, reply: OpenReply) -> OpenResult {
        let targets = self.targets();
        let OpenReply {
            request,
            outcome,
            targets: checked,
        } = reply;
        let id = request.id;
        let recheck = outcome.is_ok() && !same_targets(&checked, &targets);
        let grant = self.workspace.resolve_open(id, recheck);
        let mut request = request;
        let mut eligible = true;
        if (grant.is_none() || !recheck)
            && let Some(listed) = request.listed.take()
        {
            let current = self.browser().current_location(listed.target);
            eligible = current && self.browser().resolve_file(&listed.target).is_some();
            if let Some(pin) = listed.pin {
                self.browser_mut().release(pin);
            }
            if current
                && grant.is_some()
                && matches!(outcome, Err(FileError::Gone | FileError::UnsupportedFile))
            {
                self.browser_mut().refresh();
            }
        }
        let Some(focus) = grant else {
            return OpenResult::Ignore;
        };
        // A competing read may have installed the very same object. Recheck
        // aliases off-thread, carrying the loaded session through the retry.
        if recheck {
            let loaded = match outcome {
                Ok(ReadOutcome::Opened(item)) => Some(item),
                Ok(ReadOutcome::Activate(_, loaded)) => loaded,
                _ => None,
            };
            return OpenResult::Retry(OpenWork {
                request,
                targets,
                loaded,
            });
        }
        self.system.settle_first(id);
        let current = self.file_source();
        let focus =
            focus
                && request.foreground
                && eligible
                && match request.source {
                    ReadSource::System => {
                        matches!(current, super::FileSource::Empty)
                            || self.system.focus.as_ref().is_some_and(|(key, origin)| {
                                *key == id && origin.unchanged(current)
                            })
                    }
                    source => source.unchanged(current),
                };
        match outcome {
            Ok(ReadOutcome::Opened(opened)) => OpenResult::Opened(opened, focus),
            Ok(ReadOutcome::Activate(target, loaded)) => {
                if let Some(item) = loaded {
                    self.browser_mut().release(item);
                }
                OpenResult::Activate(target, focus)
            }
            Err(error) => OpenResult::Failed(request.path, error),
        }
    }
}

fn same_targets(before: &[(OpenId, OpenTarget)], now: &[(OpenId, OpenTarget)]) -> bool {
    before.len() == now.len()
        && before
            .iter()
            .zip(now)
            .all(|((a, x), (b, y))| a == b && x.same_binding(y))
}

impl OpenWork {
    pub fn generation(&self) -> u64 {
        self.request.id
    }

    /// Run on the file worker, including every retry.
    pub fn execute(self, files: Files) -> OpenReply {
        let Self {
            request,
            targets,
            loaded,
        } = self;
        let mut request = request;
        let outcome = match &mut request.listed {
            Some(listed) => listed.read(files, &targets, loaded),
            None => read(files, &request.path, &targets, loaded),
        };
        OpenReply {
            request,
            outcome,
            targets,
        }
    }
}

impl FileLifecycle {
    /// A supplied path goes through the same checks as a picker selection.
    pub fn open_path(
        &mut self,
        source: super::FileSource<'_>,
        path: std::path::PathBuf,
    ) -> Option<FileJob> {
        let picker = self.start_picker(FileKind::Open, source)?;
        match self.picked(picker, source, Ok::<_, ()>(Some(path)))? {
            super::PickerCompletion::Job(job) => Some(job),
            _ => None,
        }
    }

    fn working_on(&self, job: &FileJob, expected: FileKind) -> bool {
        self.generation == job.id
            && matches!(&self.phase, FilePhase::Working { kind, path } if *kind == expected && path == job.path())
    }

    fn refuse(&mut self, error: FileError) -> FileError {
        if let FilePhase::Working { kind, path } = &self.phase {
            self.phase = FilePhase::Failed {
                kind: *kind,
                path: Some(path.clone()),
                error,
            };
        }
        error
    }
}

struct RunningOpen {
    id: u64,
    path: PathBuf,
    reply: Option<OpenReply>,
}

/// Only admitted requests can hold a document. Keep their order through
/// ownership retries even if the last worker finishes first.
#[derive(Default)]
pub(crate) struct SystemOpens {
    // The launch worker or a queued file handed off to the opening screen.
    first: Option<(u64, PathBuf)>,
    retained: Vec<PathBuf>,
    waiting: VecDeque<Request>,
    focus: Option<(u64, ReadSource)>,
    running: VecDeque<RunningOpen>,
}

impl SystemOpens {
    pub(crate) fn restore_paths(&mut self) {
        for path in self.retained.drain(..).rev() {
            self.waiting.push_front(Request::system(path, false));
        }
    }

    pub(crate) fn commit_window_close(&mut self) {
        self.retained.clear();
    }

    /// Return whether the worker already delivered its reply. A cancelled
    /// worker still in flight must release its own slot when it answers.
    pub(crate) fn retire_open(&mut self, id: u64) -> bool {
        self.settle_first(id);
        if self.focus.as_ref().is_some_and(|(key, _)| *key == id) {
            self.yield_focus();
        }
        let Some(index) = self.running.iter().position(|open| open.id == id) else {
            return false;
        };
        self.running
            .remove(index)
            .is_some_and(|open| open.reply.is_some())
    }

    fn settle_first(&mut self, id: u64) {
        if matches!(self.first, Some((generation, _)) if generation == id) {
            self.first = None;
        }
    }

    pub(crate) fn yield_focus(&mut self) {
        self.focus = None;
    }
}

impl WindowSessions {
    /// Only a confirmed Cancel retires the captured prompt. Tab close has
    /// no window origin to restore, and a stale answer keeps the decision.
    pub fn answer_decision(
        &mut self,
        decision: Decision,
        request: CloseRequest,
        answer: CloseAnswer,
    ) -> Transition {
        if self.is_terminal() || self.checking_close() || self.waiting_for_copy() {
            return Transition::Confirm(decision);
        }
        let Some(Screen::Example(presenter)) = self.workspace.active_mut() else {
            return Transition::Confirm(decision);
        };
        let transition = decision.answer(presenter, request, answer);
        if matches!(
            transition,
            Transition::Proceed(crate::operations::Continuation::Close)
        ) && let Some((snapshot, evidence, _)) = presenter.close_state()
        {
            self.workspace.accept_close(snapshot, evidence, true);
        }
        if matches!(transition, Transition::Stay)
            && matches!(answer, CloseAnswer::Cancel)
            && let Some((_, ReadSource::Document(target))) = &mut self.system.focus
        {
            target.cancel_focus_prompt(request);
        }
        transition
    }

    /// Check is_terminal before passing any paths by value. Route the entire
    /// batch to another window if terminal, including paths after a refusal.
    /// Capture focus eligibility at intake, before waiting for a write,
    /// close decision or worker slot. No picker or save state is changed.
    #[must_use]
    pub fn queue_system_open(&mut self, path: PathBuf) -> bool {
        // Reserve room for cancellation. At most eight previously admitted
        // reads can put the restored queue above the waiting limit.
        if self.is_terminal() || self.system.waiting.len() + self.system.retained.len() >= 1024 {
            return false;
        }
        self.abort_close_wait();
        self.cancel_close_check();
        self.yield_focus();
        let origin = self.focus_origin();
        let request = Request::system(path, true);
        self.system.focus = origin.map(|origin| (request.id, origin));
        self.system.waiting.push_back(request);
        true
    }

    /// Hand back arrivals during the walk once, in intake order. Earlier
    /// reads and queued paths were abandoned when the close was admitted.
    pub fn take_terminal_paths(&mut self) -> Vec<PathBuf> {
        if !self.is_terminal() {
            return Vec::new();
        }
        self.system
            .waiting
            .drain(..)
            .map(|request| request.path)
            .collect()
    }

    pub fn start_system_open(&mut self) -> Option<OpenWork> {
        if self.is_terminal() || !self.system.retained.is_empty() {
            return None;
        }
        let request = self.system.waiting.pop_front()?;
        match self.reserve_read(request) {
            Ok(work) => {
                self.system.running.push_back(RunningOpen {
                    id: work.request.id,
                    path: work.request.path.clone(),
                    reply: None,
                });
                Some(work)
            }
            Err(request) => {
                self.system.waiting.push_front(request);
                None
            }
        }
    }

    /// Window close has abandoned these generations. Settle replies already
    /// here and let late ones release their own slots through finish_open.
    /// After Cancel they must not hold up the next ordered delivery.
    pub(crate) fn retire_system_reads(&mut self) {
        let system = &mut self.system;
        system.yield_focus();
        if let Some((_, path)) = system.first.take() {
            system.retained.push(path);
        }
        for running in system.running.drain(..) {
            system.retained.push(running.path);
            if running.reply.is_some() {
                let retired = self.workspace.resolve_open(running.id, false);
                debug_assert!(retired.is_none());
            }
        }
        system
            .retained
            .extend(system.waiting.drain(..).map(|request| request.path));
    }

    /// Picker and first-launch replies stay on their original routes.
    pub fn stage_system_reply(&mut self, reply: OpenReply) -> Option<OpenReply> {
        if let Some(running) = self
            .system
            .running
            .iter_mut()
            .find(|running| running.id == reply.generation())
        {
            running.reply = Some(reply);
            None
        } else {
            Some(reply)
        }
    }

    /// Move the next success to the launch handoff without settling its
    /// reservation. Failures still pass through ordinary ordered delivery.
    pub fn take_system_handoff(&mut self) -> Option<OpenReply> {
        if self.system.first.is_some() || self.active().is_some() {
            return None;
        }
        let running = self.system.running.front_mut()?;
        let reply = running.reply.take_if(|reply| reply.succeeded())?;
        let running = self.system.running.pop_front()?;
        self.system.first = Some((running.id, running.path));
        self.system.yield_focus();
        Some(reply)
    }

    pub fn next_system_result(&mut self) -> Option<(u64, OpenResult)> {
        if self.system.first.is_some() {
            return None;
        }
        let reply = self.system.running.front_mut()?.reply.take()?;
        let generation = reply.generation();
        let result = self.finish_open(reply);
        if !matches!(result, OpenResult::Retry(_)) {
            self.system.retire_open(generation);
        }
        Some((generation, result))
    }
}
