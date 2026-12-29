//! The host supplies one shared keeper and drives a finite pass on each wake.
use super::{OpenId, Presenter, Screen, WindowSessions};
use crate::{CloseStep, operations::CloseCheck, presentation::CloseRequest};
#[cfg(feature = "test-support")]
pub use pell_actions::DocumentResources;
use pell_actions::{
    Rejection,
    draft::{Keeper, Protection, RestoredDraft, SecureRequest, Secured, Unprotected},
};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};

pub(super) struct Recovery {
    keeper: Keeper,
    removals: Removals,
    first: usize,
    observed: Option<pell_actions::Snapshot>,
    // Only failed restored admissions need metadata beyond file_identity.
    labels: HashMap<OpenId, String>,
}

/// A finite turn through the tabs. Start another pass after a change to tab
/// order or membership, a keeper notification, or a requested wake.
/// Also restart after an attempt ends without closing. Cancel has no Keeper wake.
pub struct DraftPass {
    next: usize,
    remaining: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DraftStatus {
    pub open: OpenId,
    /// None for inspections, samples and gallery screens.
    pub protection: Option<Result<Protection, Unprotected>>,
    /// Coalesce capacity wakes and arm the earliest deadline across a pass.
    pub wake: Option<DraftWake>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DraftWake {
    /// Wait for a keeper notification (including mailbox space).
    Keeper,
    /// Retry after checkpoint capacity becomes available.
    Capacity,
    RetryAt(Instant),
}

impl DraftWake {
    fn after_refresh(status: Result<Protection, Unprotected>, checked_at: Instant) -> Option<Self> {
        let p = match status {
            Err(Unprotected::Busy) => return Some(DraftWake::Keeper),
            Err(_) => return None,
            Ok(p) => p,
        };
        if p.pending {
            return Some(DraftWake::Keeper);
        }
        if p.paused || !p.owed {
            return None;
        }
        if let Some(at) = p.retry_at
            && at > checked_at
        {
            return Some(DraftWake::RetryAt(at));
        }
        Some(DraftWake::Capacity)
    }
}

impl WindowSessions {
    /// Observe the active document before and after switching tabs. Changing
    /// selection or mounting a different session does not count as an edit.
    pub fn take_draft_edit(&mut self) -> bool {
        let Some(recovery) = &mut self.recovery else {
            return false;
        };
        let current = match self.workspace.active() {
            Some(Screen::Example(p)) => p.document_snapshot(),
            _ => None,
        };
        let previous = std::mem::replace(&mut recovery.observed, current);
        matches!((previous, current), (Some(old), Some(new)) if old.same_session(new) && old != new)
    }

    /// Activation requests an ordinary settings read, preserving write backoff.
    pub fn check_draft_setting(&self) {
        if !self.is_terminal()
            && let Some(recovery) = &self.recovery
        {
            recovery.keeper.check_setting();
        }
    }

    /// The same attempt owns draft checkpoints through preflight and review.
    pub fn draft_close_check(&self) -> Option<CloseCheck> {
        self.close_drafts.as_ref().map(|drafts| drafts.check)
    }

    /// Ask the shared keeper to recheck settings and lift write backoff.
    /// Its notification triggers a fresh pass, including parked sessions.
    pub fn retry_drafts(&self) -> Result<(), pell_actions::Rejection> {
        if self.is_terminal() {
            return Err(Rejection::Stale);
        }
        self.recovery
            .as_ref()
            .ok_or(pell_actions::Rejection::Unavailable)?
            .keeper
            .retry()
    }

    #[cfg(feature = "test-support")]
    pub fn with_test_keeper(
        screen: Option<Screen>,
        drafts: std::path::PathBuf,
        notify: impl Fn() + Send + 'static,
    ) -> Self {
        let keeper = Keeper::start(drafts, || Ok(pell_actions::draft::Setting::On), notify)
            .expect("test keeper");
        match screen {
            Some(screen) => Self::new_with_keeper(screen, keeper),
            None => Self::empty_with_keeper(keeper),
        }
    }

    #[cfg(feature = "test-support")]
    pub fn has_draft_capture(&mut self, open: OpenId) -> bool {
        let Some((_, Screen::Example(note))) =
            self.workspace.iter_mut().find(|(id, _)| *id == open)
        else {
            return false;
        };
        note.has_draft_capture()
    }

    pub fn new_with_keeper(screen: Screen, keeper: Keeper) -> Self {
        let mut window = Self::new(screen);
        window.recovery = Some(Recovery::new(keeper));
        window.admit_draft(0, None);
        window
    }

    pub fn empty_with_keeper(keeper: Keeper) -> Self {
        let mut window = Self::empty();
        window.recovery = Some(Recovery::new(keeper));
        window
    }

    /// Keep the original label for capture only. The copy has no destination.
    /// The host must check is_terminal first. Terminal windows attach no capture.
    pub fn add_restored(&mut self, draft: RestoredDraft) -> OpenId {
        self.add_labeled(
            Screen::Example(Presenter::restored(draft.session)),
            Some(draft.label),
        )
    }

    pub(super) fn admit_draft(&mut self, index: usize, label: Option<String>) {
        let Some(recovery) = self
            .recovery
            .as_mut()
            .filter(|r| r.removals.deadline.is_none())
        else {
            return;
        };
        let Some((id, Screen::Example(p))) = self.workspace.iter_mut().nth(index) else {
            return;
        };
        if p.attach_draft(&recovery.keeper, label.as_deref()).is_err()
            && let Some(label) = label
        {
            // Bound retained labels even if a tab closed before attachment.
            if recovery.labels.len() >= self.workspace.count() {
                let live: HashSet<_> = self.workspace.items().map(|(open, _)| open).collect();
                recovery.labels.retain(|open, _| live.contains(open));
            }
            recovery.labels.insert(id, label);
        }
    }

    /// Rotate first access to scarce checkpoint slots across successive passes.
    pub fn draft_pass(&mut self) -> DraftPass {
        let count = self.count();
        let Some(recovery) = self
            .recovery
            .as_mut()
            .filter(|r| r.removals.deadline.is_none())
        else {
            return DraftPass {
                next: 0,
                remaining: 0,
            };
        };
        let next = recovery.first % count.max(1);
        recovery.first = next + 1;
        DraftPass {
            next,
            remaining: count,
        }
    }

    /// Visit at most one tab, without activating it. Keep the pass across
    /// host turns to limit work. Stop when this returns None.
    pub fn refresh_draft(&mut self, pass: &mut DraftPass) -> Option<DraftStatus> {
        if self.is_terminal() {
            return None;
        }
        pass.remaining = pass.remaining.checked_sub(1)?;
        let index = pass.next % self.workspace.count().max(1);
        pass.next = index + 1;
        self.refresh_at(index, false)
    }

    pub(crate) fn refresh_written_draft(&mut self, owner: OpenId, renamed: bool) {
        if self.recovery.is_some()
            && let Some(index) = self.position(owner)
        {
            let _ = self.refresh_at(index, renamed);
        }
    }

    fn refresh_at(&mut self, index: usize, renamed: bool) -> Option<DraftStatus> {
        let writer = self.writer();
        let recovery = self.recovery.as_mut()?;
        let (open, screen) = self.workspace.iter_mut().nth(index)?;
        if renamed {
            recovery.labels.remove(&open);
        }
        let checked_at = Instant::now();
        let protection = match screen {
            Screen::Example(p) => p.refresh_draft(
                &recovery.keeper,
                recovery.labels.get(&open).map(String::as_str),
                writer != Some(open) && !in_walk(self.close_drafts.as_ref(), open),
                renamed,
            ),
            Screen::Inspection(_) => None,
        };
        if matches!(protection, Some(Ok(_))) {
            recovery.labels.remove(&open);
        }
        Some(DraftStatus {
            open,
            protection,
            wake: protection.and_then(|status| DraftWake::after_refresh(status, checked_at)),
        })
    }
}

impl Recovery {
    fn new(keeper: Keeper) -> Self {
        Self {
            keeper,
            removals: Removals::default(),
            first: 0,
            observed: None,
            labels: HashMap::new(),
        }
    }
}

const VERIFY_LIMIT: Duration = Duration::from_secs(2);

enum Checkpoint {
    Busy,
    Pending(SecureRequest),
    Exact(SecureRequest, Secured),
}

impl Checkpoint {
    fn withdraw(self, p: &mut Presenter) {
        if let Self::Pending(request) | Self::Exact(request, _) = self {
            p.cancel_copy(request);
        }
    }

    fn poll(&mut self, p: &mut Presenter, attempt: u64, id: OpenId) -> Result<bool, Rejection> {
        match *self {
            Self::Busy => match p.secure_copy(attempt, id) {
                Ok(request) => *self = Self::Pending(request),
                Err(Rejection::Busy) => (),
                Err(error) => return Err(error),
            },
            Self::Pending(request) => {
                if let Some(copy) = p.secured_copy(request)? {
                    *self = Self::Exact(request, copy);
                }
            }
            Self::Exact(..) => (),
        }
        Ok(!matches!(self, Self::Exact(..)))
    }
}

struct Verification {
    deadline: Instant,
    reply: Receiver<std::io::Result<()>>,
}

pub(super) struct CloseDrafts {
    check: CloseCheck,
    only: Option<OpenId>,
    copies: HashMap<OpenId, Checkpoint>,
    verification: Option<Verification>,
    renewal: Option<u64>,
    withheld: HashSet<OpenId>,
}

impl CloseDrafts {
    // All three gates (offer, answer and commit) require the same live facts.
    pub(super) fn eligible(&self, id: OpenId, p: &mut Presenter) -> Option<Secured> {
        if self.withheld.contains(&id) {
            return None;
        }
        let Checkpoint::Exact(_, copy) = *self.copies.get(&id)? else {
            return None;
        };
        (p.recovery_candidate() && p.still_secured(self.check.attempt(), id, copy)).then_some(copy)
    }
}

impl WindowSessions {
    pub(crate) fn start_checkpoints(&mut self, check: CloseCheck, only: Option<OpenId>) {
        let mut copies = HashMap::new();
        if self.recovery.as_ref().is_some_and(|r| !r.keeper.paused()) {
            for (id, screen) in self.workspace.items() {
                if only.is_none_or(|owner| owner == id)
                    && matches!(screen, Screen::Example(p) if p.recovery_candidate())
                {
                    copies.insert(id, Checkpoint::Busy);
                }
            }
        }
        self.close_drafts = Some(CloseDrafts {
            check,
            only,
            copies,
            verification: None,
            renewal: None,
            withheld: HashSet::new(),
        });
        self.poll_checkpoints(false);
    }

    /// Retry capacity on wakes. Never promote a late reply at the deadline.
    pub(crate) fn poll_checkpoints(&mut self, expired: bool) -> bool {
        let Some(drafts) = &mut self.close_drafts else {
            return false;
        };
        if drafts.copies.is_empty() {
            return false;
        }
        let paused = self.recovery.as_ref().is_none_or(|r| r.keeper.paused());
        let mut waiting = false;
        for (id, screen) in self.workspace.iter_mut() {
            let Some(copy) = drafts.copies.get_mut(&id) else {
                continue;
            };
            let Screen::Example(p) = screen else { continue };
            if matches!(copy, Checkpoint::Exact(..)) {
                continue;
            }
            if !expired
                && !paused
                && p.recovery_candidate()
                && let Ok(pending) = copy.poll(p, drafts.check.attempt(), id)
            {
                waiting |= pending;
            } else if let Some(copy) = drafts.copies.remove(&id) {
                copy.withdraw(p);
            }
        }
        waiting
    }

    pub(crate) fn renewing(&self, request: CloseRequest) -> bool {
        self.close_drafts
            .as_ref()
            .is_some_and(|d| d.renewal == Some(request.id()))
    }

    pub(crate) fn end_renewal(&mut self) {
        if let Some(d) = &mut self.close_drafts {
            d.renewal = None;
        }
    }

    pub(crate) fn waiting_for_copy(&self) -> bool {
        self.close_drafts
            .as_ref()
            .is_some_and(|d| d.renewal.is_some() || d.verification.is_some())
    }

    pub(crate) fn withhold_copies(&mut self, owners: impl Iterator<Item = OpenId>) {
        if let Some(drafts) = &mut self.close_drafts {
            drafts.withheld.extend(owners);
        }
    }

    pub(crate) fn renew_checkpoint(&mut self, request: CloseRequest) -> bool {
        let Some(id) = self.active_id() else {
            return false;
        };
        let Some(drafts) = &mut self.close_drafts else {
            return false;
        };
        let Some(Screen::Example(p)) = self.workspace.active_mut() else {
            return false;
        };
        if drafts.withheld.contains(&id)
            || !p.recovery_candidate()
            || drafts.eligible(id, p).is_some()
        {
            return false;
        }
        if let Some(old) = drafts.copies.insert(id, Checkpoint::Busy) {
            old.withdraw(p);
        }
        if !self.poll_checkpoints(false) {
            return false;
        }
        self.close_drafts.as_mut().expect("active walk").renewal = Some(request.id());
        true
    }

    pub(super) fn withdraw_checkpoints(&mut self) {
        let Some(mut drafts) = self.close_drafts.take() else {
            return;
        };
        if drafts.copies.is_empty() {
            return;
        }
        for (id, screen) in self.workspace.iter_mut() {
            if let Some(copy) = drafts.copies.remove(&id)
                && let Screen::Example(p) = screen
            {
                copy.withdraw(p);
            }
        }
    }

    pub(crate) fn eligible_copy(&mut self, request: CloseRequest) -> Option<Secured> {
        let id = self.active_id()?;
        let Screen::Example(p) = self.workspace.active_mut()? else {
            return None;
        };
        if p.pending_close() != Some(request)
            || p.newer_input(request)
            || !request.matches_evidence(p)
        {
            return None;
        }
        self.close_drafts.as_ref()?.eligible(id, p)
    }

    /// A visible button stays in its original position if authority is lost.
    pub fn close_anyway_enabled(&mut self, request: CloseRequest) -> bool {
        request.offers_close_anyway() && self.eligible_copy(request).is_some()
    }

    pub fn verification_deadline(&self) -> Option<Instant> {
        Some(self.close_drafts.as_ref()?.verification.as_ref()?.deadline)
    }

    /// Poll after the last answer, on Keeper wakes and at the independent
    /// deadline. None means wait. Old timers cannot advance another walk.
    pub fn poll_finish_close(&mut self, check: CloseCheck, now: Instant) -> Option<CloseStep> {
        if self.checking.is_some()
            || !self.workspace.is_closing()
            || matches!(self.active(), Some(Screen::Example(p)) if p.pending_close().is_some())
            || self.close_drafts.as_ref().is_none_or(|d| d.check != check)
        {
            return Some(CloseStep::Stale);
        }
        let drafts = self.close_drafts.as_mut()?;
        if let Some(verification) = &drafts.verification {
            if now < verification.deadline {
                match verification.reply.try_recv() {
                    Ok(Ok(())) => return Some(self.commit_close(true, now)),
                    Err(TryRecvError::Empty) => return None,
                    _ => (),
                }
            }
        } else {
            let answers = self.workspace.verification_set();
            if answers.is_empty() {
                return Some(self.commit_close(false, now));
            }
            if let Some(recovery) = &self.recovery
                && let Ok(reply) = recovery.keeper.verify_again(&answers)
            {
                drafts.verification = Some(Verification {
                    deadline: now + VERIFY_LIMIT,
                    reply,
                });
                return None;
            }
        }
        self.cancel_close();
        self.close_notice = Some(crate::en::file::RECOVERY_UNCONFIRMED);
        Some(CloseStep::Stale)
    }

    pub fn take_close_notice(&mut self) -> Option<&'static str> {
        self.close_notice.take()
    }
}

fn in_walk(drafts: Option<&CloseDrafts>, id: OpenId) -> bool {
    drafts.is_some_and(|d| d.only.is_none_or(|owner| owner == id))
}

impl WindowSessions {
    pub(super) fn retire_replaced(&mut self, owner: OpenId) {
        // With file support New and Open do not replace by Discard.
        if self.recovery.is_none()
            || self.is_terminal()
            || self.writer() == Some(owner)
            || in_walk(self.close_drafts.as_ref(), owner)
        {
            return;
        }
        if let Some(Screen::Example(p)) = self.workspace.active_mut()
            && let Some((snapshot, _, _)) = p.close_state()
        {
            let _ = p.retire_closed(snapshot, false);
        }
    }

    /// Permanent from window commit, even once removal polling is done.
    pub fn is_terminal(&self) -> bool {
        self.removal_deadline().is_some()
    }

    pub fn removal_deadline(&self) -> Option<Instant> {
        self.recovery.as_ref()?.removals.deadline
    }

    /// Poll on wakes and on an independent timer. Close the native window
    /// as soon as this returns true. A fallible platform close would need
    /// a new contract before using this irreversible commit.
    pub fn poll_removals(&mut self, now: Instant) -> bool {
        self.recovery.as_mut().is_none_or(|r| r.removals.done(now))
    }

    /// Drain after tab closes and Keeper wakes. Announce unknown once.
    pub fn take_discard_result(&mut self) -> Option<DiscardResult> {
        self.recovery.as_mut()?.removals.take_result()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum DiscardResult {
    Removed,
    Unknown,
}

impl DiscardResult {
    pub fn notice(&self) -> Option<&'static str> {
        (*self == Self::Unknown).then_some(crate::en::file::REMOVAL_UNKNOWN)
    }
}

type Receipt = Receiver<std::io::Result<()>>;

#[derive(Default)]
struct Removals {
    pending: Vec<Receipt>,
    unknown: usize,
    deadline: Option<Instant>,
}

impl Removals {
    fn take_result(&mut self) -> Option<DiscardResult> {
        if self.deadline.is_some() {
            return None;
        }
        if self.unknown > 0 {
            self.unknown -= 1;
            return Some(DiscardResult::Unknown);
        }
        let (index, result) =
            self.pending
                .iter()
                .enumerate()
                .find_map(|(i, receipt)| match receipt.try_recv() {
                    Ok(Ok(())) => Some((i, DiscardResult::Removed)),
                    Err(TryRecvError::Empty) => None,
                    _ => Some((i, DiscardResult::Unknown)),
                })?;
        self.pending.swap_remove(index);
        Some(result)
    }

    fn done(&mut self, now: Instant) -> bool {
        let Some(deadline) = self.deadline else {
            return false;
        };
        self.pending
            .retain(|r| now < deadline && matches!(r.try_recv(), Err(TryRecvError::Empty)));
        self.pending.is_empty()
    }

    fn tab_discard(&mut self, result: Result<Receipt, Rejection>) {
        if let Ok(receipt) = result
            && self.pending.len() < 128
        {
            self.pending.push(receipt);
        } else {
            self.unknown += 1;
        }
    }
}

impl Recovery {
    pub(super) fn commit(
        &mut self,
        step: &CloseStep,
        now: Instant,
        receipts: Vec<(bool, Result<Receipt, Rejection>)>,
    ) {
        match step {
            CloseStep::Window => {
                self.removals.deadline = Some(now + Duration::from_secs(2));
                self.removals
                    .pending
                    .extend(receipts.into_iter().filter_map(|(_, r)| r.ok()));
            }
            CloseStep::Removed(_) => {
                for (discard, result) in receipts {
                    if discard {
                        self.removals.tab_discard(result);
                    }
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn tab_discard_reports_each_outcome_once_and_bounds_pending_receipts() {
        let mut removals = Removals::default();
        let (tx, rx) = mpsc::channel();
        removals.tab_discard(Ok(rx));
        assert_eq!(removals.take_result(), None);
        tx.send(Err(std::io::ErrorKind::PermissionDenied.into()))
            .expect("receipt");
        assert_eq!(
            removals.take_result().expect("receipt").notice(),
            Some("Pell couldn't confirm that the recovery copy was removed.")
        );
        assert_eq!(removals.take_result(), None);
        removals.tab_discard(Ok(mpsc::channel().1));
        assert_eq!(removals.take_result(), Some(DiscardResult::Unknown));
        assert_eq!(removals.take_result(), None);

        let mut senders = Vec::new();
        for _ in 0..129 {
            let (tx, rx) = mpsc::channel();
            senders.push(tx);
            removals.tab_discard(Ok(rx));
        }
        assert_eq!(removals.pending.len(), 128);
        assert_eq!(removals.take_result(), Some(DiscardResult::Unknown));
        assert_eq!(removals.take_result(), None);
        senders[0].send(Ok(())).expect("receipt");
        assert_eq!(removals.take_result(), Some(DiscardResult::Removed));
        assert_eq!(removals.take_result(), None);
    }

    #[test]
    fn errors_and_disconnects_finish_immediately_and_silence_uses_one_deadline() {
        for silent in [false, true] {
            let now = Instant::now();
            let deadline = now + Duration::from_secs(2);
            let mut removals = Removals::default();
            let (held, rx) = mpsc::channel();
            if silent {
                removals.tab_discard(Ok(rx));
            }
            let (tx, failure) = mpsc::channel();
            tx.send(Err(std::io::ErrorKind::PermissionDenied.into()))
                .expect("receipt");
            removals.pending.extend([failure, mpsc::channel().1]);
            removals.deadline = Some(deadline);
            assert_eq!(removals.done(now), !silent);
            assert_eq!(removals.done(deadline - Duration::from_nanos(1)), !silent);
            assert!(removals.done(deadline));
            assert!(removals.done(deadline + Duration::from_secs(1)));
            assert!(held.send(Ok(())).is_err() || !silent);
        }
    }
}
