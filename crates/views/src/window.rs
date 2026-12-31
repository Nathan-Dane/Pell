//! Portable window sessions. The native host mounts views and schedules work.
//! Only this owner may route a completion to an open item.
use crate::surface::table::{Accepted, GridState, OrderReply, TablePane, TableReply, TableWork};
use crate::{
    CloseStep, Workspace,
    operations::{
        FileError, FileKind, FileLifecycle, FilePhase, FileSource, OpenId, Rechecks, SystemOpens,
    },
    presentation::{
        Delivery, Inspection, Presenter,
        files::{FileDetails, Opened},
    },
};
use browser::Browser;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub mod browser;
pub use crate::en::session;
#[cfg(feature = "test-support")]
pub use pell_actions::EDITABLE_LIMIT;
mod edit;
mod files;
pub mod find;
pub mod recovery;
pub use edit::HostInput;
mod table_move;

/// The native host fits the display name to the available title width.
pub fn opening_title(name: &str) -> String {
    crate::en::file_title(name, false)
}

pub enum Screen {
    Example(Presenter),
    Inspection(Inspection),
}

impl From<Opened> for Screen {
    fn from(opened: Opened) -> Self {
        match opened {
            Opened::Editable(p) => Self::Example(p),
            Opened::ReadOnly(i) => Self::Inspection(i),
        }
    }
}

impl Screen {
    fn table_mut(&mut self, open: OpenId) -> Option<GridState<'_, &mut TablePane>> {
        match self {
            Screen::Example(p) => p.table_mut(open),
            Screen::Inspection(i) => i.table_mut(open),
        }
    }

    pub fn details(&self) -> Option<FileDetails<'_>> {
        match self {
            Self::Example(p) => p.file_details(),
            Self::Inspection(i) => i.file_details(),
        }
    }
    pub fn path(&self) -> Option<PathBuf> {
        self.details()?.path().map(Path::to_owned)
    }
    pub fn dirty(&self) -> bool {
        self.details().is_some_and(|d| d.identity.modified)
    }

    pub fn needs_confirmation(&self) -> bool {
        matches!(self, Self::Example(p) if p.needs_confirmation())
    }

    pub(crate) fn close_state(&self) -> Option<(pell_actions::Snapshot, u64, bool)> {
        match self {
            Self::Example(p) => p.close_state(),
            Self::Inspection(_) => None,
        }
    }

    pub fn file_source(&self) -> FileSource<'_> {
        match self {
            Self::Example(p) => FileSource::Document(p),
            Self::Inspection(i) => FileSource::Inspection(i),
        }
    }
}

/// One place towards either end of the tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Earlier,
    Later,
}

/// The first document-related reason to keep the session open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEndBlocker {
    Writing,
    Closing,
    SaveReview,
    Composing,
    NeedsConfirmation,
}

pub struct WindowSessions {
    pub(crate) workspace: Workspace<Screen>,
    pub(crate) parked: HashMap<OpenId, FileLifecycle>,
    pub(crate) system: SystemOpens,
    pub(crate) rechecks: Rechecks,
    pub(crate) checking: Option<crate::operations::Checking>,
    browser: Browser,
    listed: Vec<files::Pending>,
    recovery: Option<recovery::Recovery>,
    close_drafts: Option<recovery::CloseDrafts>,
    pub(crate) close_notice: Option<&'static str>,
}

impl WindowSessions {
    pub fn new(screen: Screen) -> Self {
        Self::with_workspace(Workspace::new(screen))
    }

    pub fn empty() -> Self {
        Self::with_workspace(Workspace::empty())
    }

    fn with_workspace(workspace: Workspace<Screen>) -> Self {
        Self {
            workspace,
            parked: HashMap::new(),
            system: Default::default(),
            rechecks: Rechecks::default(),
            checking: None,
            browser: Browser::default(),
            listed: Vec::new(),
            recovery: None,
            close_drafts: None,
            close_notice: None,
        }
    }

    /// The folder this window browses. It is independent of the open documents.
    pub fn browser(&self) -> &Browser {
        &self.browser
    }
    pub fn browser_mut(&mut self) -> &mut Browser {
        &mut self.browser
    }

    pub fn active(&self) -> Option<&Screen> {
        self.workspace.active()
    }
    /// Handing out mutable input authority retires an in-flight close check.
    /// Paste and table edits can start before the first revision change.
    /// Use active() to inspect the screen while waiting for a close check.
    pub fn active_mut(&mut self) -> Option<&mut Screen> {
        if self.is_terminal() {
            return None;
        }
        self.cancel_close_check();
        self.abort_close_wait();
        self.workspace.active_mut()
    }

    /// A frame may move the reading anchor without granting editing authority.
    pub fn adopt_source_frame(
        &mut self,
        input: &crate::presentation::SourceCapture,
        reading: crate::presentation::Anchor,
    ) -> Result<(), pell_actions::Rejection> {
        if self.is_terminal() {
            return Err(pell_actions::Rejection::Stale);
        }
        match self.workspace.active_mut() {
            Some(Screen::Example(p)) => p.adopt_source_frame(input, reading),
            _ => Err(pell_actions::Rejection::Stale),
        }
    }

    pub fn checking_close(&self) -> bool {
        self.checking.is_some()
    }

    /// Checks this window's documents without starting a close. This may compare
    /// text once per changed tab. The interface owns clipboard transfers,
    /// unfinished table cell input and unsaved panel settings, so `None` alone
    /// does not grant permission to end the session.
    pub fn session_end_blocker(&self) -> Option<SessionEndBlocker> {
        if self.is_terminal() {
            return None;
        }
        if self.writer().is_some() {
            return Some(SessionEndBlocker::Writing);
        }
        if self.checking_close()
            || self.workspace.is_closing()
            || self.items().any(
                |(_, screen)| matches!(screen, Screen::Example(p) if p.pending_close().is_some()),
            )
        {
            return Some(SessionEndBlocker::Closing);
        }
        if self.pending_review().is_some() {
            return Some(SessionEndBlocker::SaveReview);
        }
        if self
            .items()
            .any(|(_, screen)| matches!(screen, Screen::Example(p) if p.has_composition()))
        {
            return Some(SessionEndBlocker::Composing);
        }
        self.items()
            .any(|(_, screen)| screen.needs_confirmation())
            .then_some(SessionEndBlocker::NeedsConfirmation)
    }

    /// Retire only preflight reads, never a captured close or a live question.
    pub fn cancel_close_check(&mut self) {
        if self.checking.is_some() {
            self.invalidate_close_check();
        }
    }

    pub(crate) fn abort_close_wait(&mut self) {
        if self.waiting_for_copy() {
            self.cancel_close();
            self.close_notice = Some(crate::en::file::CLOSE_CHANGED);
        }
    }

    pub fn active_id(&self) -> Option<OpenId> {
        self.workspace.active_id()
    }
    /// File commands act on the active document, or on the empty window.
    pub fn file_source(&self) -> FileSource<'_> {
        self.active().map_or(FileSource::Empty, Screen::file_source)
    }
    pub fn active_index(&self) -> usize {
        self.workspace.active_index()
    }
    pub fn count(&self) -> usize {
        self.workspace.count()
    }
    pub fn position(&self, id: OpenId) -> Option<usize> {
        self.workspace.position(id)
    }
    pub fn at(&self, index: usize) -> Option<(OpenId, &Screen)> {
        self.workspace.at(index)
    }
    pub fn items(&self) -> impl Iterator<Item = (OpenId, &Screen)> {
        self.workspace.items()
    }
    pub fn opening(&self) -> bool {
        self.workspace.opening()
    }
    pub fn cancel_open(&mut self, generation: u64) -> bool {
        let cancelled = self.workspace.cancel_open(generation);
        if cancelled && self.system.retire_open(generation) {
            let retired = self.workspace.resolve_open(generation, false);
            debug_assert!(retired.is_none());
        }
        cancelled
    }
    pub fn yield_focus(&mut self) {
        if self.is_terminal() {
            return;
        }
        self.cancel_table_move();
        self.system.yield_focus();
        self.workspace.yield_focus()
    }
    pub fn writer(&self) -> Option<OpenId> {
        self.workspace.writer()
    }

    pub fn activate(&mut self, id: OpenId) -> bool {
        if self.is_terminal() {
            return false;
        }
        if self.writer().is_some() && self.holds_review(id) {
            return false;
        }
        if self.active_id() != Some(id) && self.position(id).is_some() {
            self.retire_question();
            self.cancel_table_move();
        }
        let closing = self.workspace.is_closing();
        let activated = self.workspace.activate(id);
        if closing && !self.workspace.is_closing() {
            self.system.restore_paths();
            self.withdraw_checkpoints();
            self.clear_staged_questions();
        }
        activated
    }
    /// Move a tab into another tab's place. Both must still be open, and no
    /// close may be waiting for a decision.
    pub fn move_tab(&mut self, id: OpenId, target: OpenId) -> bool {
        !self.is_terminal() && self.checking.is_none() && self.workspace.relocate(id, target)
    }
    /// Move a tab past one neighbor. The ends of the order refuse.
    pub fn shift_tab(&mut self, id: OpenId, shift: Shift) -> bool {
        let neighbor = self.position(id).and_then(|at| match shift {
            Shift::Earlier => at.checked_sub(1),
            Shift::Later => at.checked_add(1),
        });
        let target = neighbor.and_then(|at| self.at(at)).map(|(id, _)| id);
        target.is_some_and(|target| self.move_tab(id, target))
    }
    /// The host must check is_terminal first. Terminal windows attach no capture.
    pub fn add(&mut self, screen: Screen) -> OpenId {
        self.add_labeled(screen, None)
    }

    fn add_labeled(&mut self, screen: Screen, label: Option<String>) -> OpenId {
        self.abort_close_wait();
        self.invalidate_close_check();
        self.retire_question();
        self.cancel_table_move();
        let id = self.workspace.add(screen);
        self.admit_draft(self.active_index(), label);
        id
    }
    /// The host must check is_terminal first. Terminal windows attach no capture.
    pub fn add_background(&mut self, screen: Screen) -> OpenId {
        self.abort_close_wait();
        self.invalidate_close_check();
        self.retire_question();
        let id = self.workspace.add_background(screen);
        self.admit_draft(self.count() - 1, None);
        id
    }
    /// The host must check is_terminal first. Terminal windows attach no capture.
    pub fn replace_active(&mut self, screen: Screen) -> OpenId {
        if let Some(id) = self.active_id() {
            self.retire_replaced(id);
        }
        self.invalidate_close_check();
        if let Some(id) = self.active_id() {
            self.parked.remove(&id);
            self.browser.forget_open(id);
        }
        let id = self.workspace.replace_active(screen);
        self.admit_draft(self.active_index(), None);
        id
    }

    /// Only the front pane may request a rebuild. Opening already supplied
    /// the first index, including for background and read-only tabs.
    pub fn table_work(&mut self) -> Result<Option<TableWork>, pell_actions::Rejection> {
        if self.is_terminal() {
            return Ok(None);
        }
        let Some(id) = self.active_id() else {
            return Ok(None);
        };
        match self.workspace.active_mut() {
            Some(Screen::Example(p)) => p.table_work(id),
            _ => Ok(None),
        }
    }

    pub fn cancel_table(&mut self) {
        if let Some(Screen::Example(p)) = self.active_mut() {
            p.cancel_table();
        }
    }

    pub fn active_table_mut(&mut self) -> Option<GridState<'_, &mut TablePane>> {
        if self.is_terminal() {
            return None;
        }
        let open = self.active_id()?;
        // Layout, hover and scrolling also borrow the pane. CloseBinding
        // validates selection, and starting an edit takes input authority.
        self.workspace.active_mut()?.table_mut(open)
    }

    /// Apply to the originating pane without activating it. Only a visible
    /// acceptance requires the host to reveal the selection and repaint.
    pub fn deliver_order(&mut self, reply: OrderReply) -> Accepted {
        if self.is_terminal() {
            return Accepted::Dropped;
        }
        let open = reply.surface.open;
        let visible = self.active_id() == Some(open);
        let Some(mut grid) = self
            .workspace
            .iter_mut()
            .find(|(id, _)| *id == open)
            .and_then(|(_, screen)| screen.table_mut(open))
        else {
            return Accepted::Dropped;
        };
        if grid.accept_order(reply).is_err() {
            return Accepted::Dropped;
        }
        if visible {
            Accepted::Visible
        } else {
            Accepted::Hidden
        }
    }

    pub fn deliver_table(&mut self, reply: TableReply) -> Accepted {
        if self.is_terminal() {
            return Accepted::Dropped;
        }
        let visible = self.active_id() == Some(reply.open());
        let Some((_, Screen::Example(p))) = self
            .workspace
            .iter_mut()
            .find(|(id, _)| *id == reply.open())
        else {
            return Accepted::Dropped;
        };
        p.deliver_table(reply, visible)
    }

    pub fn deliver_page(&mut self, ticket: u64, response: Delivery) -> Option<OpenId> {
        if self.is_terminal() {
            return None;
        }
        let (id, reader) = self
            .workspace
            .iter_mut()
            .find_map(|(id, screen)| match screen {
                Screen::Inspection(i) if i.page_id() == ticket => Some((id, i)),
                _ => None,
            })?;
        reader.deliver(response).then_some(id)
    }

    /// Hand off plain failure feedback once. Only a comparison needs to
    /// retain a draft and destination until its tab is mounted again.
    pub fn take_parked_error(&mut self, id: OpenId) -> Option<(FileKind, FileError)> {
        let flow = self.parked.get(&id)?;
        let FilePhase::Failed { kind, error, .. } = flow.phase() else {
            return None;
        };
        let failure = (*kind, *error);
        if flow.review().is_none() {
            self.parked.remove(&id);
        }
        Some(failure)
    }

    pub fn pending_review(&self) -> Option<OpenId> {
        self.items()
            .map(|(id, _)| id)
            .find(|id| self.holds_review(*id))
    }
    pub fn holds_review(&self, id: OpenId) -> bool {
        self.parked
            .get(&id)
            .is_some_and(|flow| flow.review().is_some())
    }
    pub fn take_review(&mut self, id: OpenId) -> Option<FileLifecycle> {
        if self.active_id() != Some(id) {
            return None;
        }
        self.parked
            .remove(&id)
            .filter(|flow| flow.review().is_some())
    }
    pub(crate) fn begin_tab_close(&mut self) {
        if self.is_terminal() {
            return;
        }
        if self.checking.is_some() {
            return;
        }
        self.cancel_table_move();
        if !self.workspace.is_closing() {
            self.workspace.begin_tab_close();
            self.workspace.capture_close(Screen::close_state);
        }
    }
    pub(crate) fn begin_window_close(&mut self) {
        if self.is_terminal() {
            return;
        }
        if self.checking.is_none()
            && !self.workspace.is_closing()
            && self.pending_review().is_none()
            && self.writer().is_none()
        {
            // Preflight already retired the reads for this walk.
            self.cancel_table_move();
            self.workspace
                .begin_window_close(Screen::needs_confirmation);
            self.workspace.capture_close(Screen::close_state);
        }
    }
    fn invalidate_close_check(&mut self) {
        self.checking = None;
        self.system.restore_paths();
        self.withdraw_checkpoints();
        if self.workspace.is_closing() {
            self.clear_staged_questions();
        }
    }

    fn clear_staged_questions(&mut self) {
        for (_, screen) in self.workspace.iter_mut() {
            if let Screen::Example(p) = screen
                && p.close_copy_only()
            {
                p.retire_close();
            }
        }
    }

    fn retire_question(&mut self) {
        if let Some(Screen::Example(p)) = self.active_mut() {
            p.retire_close();
        }
    }

    /// Capture the return tab before an answer ends the walk.
    pub fn close_origin(&self) -> Option<OpenId> {
        self.workspace.close_origin()
    }

    pub fn cancel_close(&mut self) -> Option<OpenId> {
        if self.is_terminal() {
            return None;
        }
        self.invalidate_close_check();
        self.retire_question();
        self.workspace.cancel_close()
    }
    /// Called only after accepting the active document. A live question
    /// cannot serve as its own answer. A multi-window quit must defer each
    /// window commit until no other window can still cancel the quit.
    pub fn finish_close(&mut self) -> CloseStep {
        if self.verification_deadline().is_some() || !self.workspace.verification_set().is_empty() {
            return CloseStep::Stale;
        }
        self.commit_close(false, std::time::Instant::now())
    }

    fn commit_close(&mut self, verified: bool, now: std::time::Instant) -> CloseStep {
        if self.is_terminal() {
            return CloseStep::Stale;
        }
        if self.checking.is_some() {
            return CloseStep::Stale;
        }
        if matches!(self.active(), Some(Screen::Example(p)) if p.pending_close().is_some()) {
            return CloseStep::Stale;
        }
        let drafts = self.close_drafts.as_ref();
        let mut receipts = Vec::new();
        let recovering = self.recovery.is_some();
        let step = self.workspace.finish_verified_with(
            Screen::close_state,
            |id, screen, copy| {
                let Screen::Example(p) = screen else {
                    return false;
                };
                verified && drafts.is_some_and(|d| d.eligible(id, p) == Some(copy))
            },
            |_, screen, snapshot, discard| {
                if recovering
                    && let Screen::Example(p) = screen
                    && let Some(result) = p.retire_closed(snapshot, discard)
                {
                    receipts.push((discard, result));
                }
            },
        );
        if let Some(recovery) = &mut self.recovery {
            recovery.commit(&step, now, receipts);
        }
        if matches!(step, CloseStep::Changed(_)) {
            self.close_notice = Some(crate::en::file::CLOSE_CHANGED);
        }
        if !self.workspace.is_closing() {
            if matches!(step, CloseStep::Window) {
                self.system.commit_window_close();
            } else {
                self.system.restore_paths();
            }
            self.withdraw_checkpoints();
            self.clear_staged_questions();
        }
        if let CloseStep::Removed(id) = &step {
            self.parked.remove(id);
            self.browser.forget_open(*id);
        }
        step
    }
}
