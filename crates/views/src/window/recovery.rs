//! The host supplies one shared keeper and drives a finite pass on each wake.
use super::{OpenId, Presenter, Screen, WindowSessions};
use pell_actions::draft::{Keeper, Protection, RestoredDraft, Unprotected};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

pub(super) struct Recovery {
    keeper: Keeper,
    first: usize,
    // Only failed restored admissions need metadata beyond file_identity.
    labels: HashMap<OpenId, String>,
}

/// A finite turn through the tabs. Start another pass after a change to tab
/// order or membership, a keeper notification, or a requested wake.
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
    /// Ask the shared keeper to recheck settings and lift write backoff.
    /// Its notification triggers a fresh pass, including parked sessions.
    pub fn retry_drafts(&self) -> Result<(), pell_actions::Rejection> {
        self.recovery
            .as_ref()
            .ok_or(pell_actions::Rejection::Unavailable)?
            .keeper
            .retry()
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
    pub fn add_restored(&mut self, draft: RestoredDraft) -> OpenId {
        self.add_labeled(
            Screen::Example(Presenter::restored(draft.session)),
            Some(draft.label),
        )
    }

    pub(super) fn admit_draft(&mut self, index: usize, label: Option<String>) {
        let Some(recovery) = &mut self.recovery else {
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
        let Some(recovery) = &mut self.recovery else {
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
        let recovery = self.recovery.as_mut()?;
        pass.remaining = pass.remaining.checked_sub(1)?;
        let index = pass.next % self.workspace.count().max(1);
        pass.next = index + 1;
        let (open, screen) = self.workspace.iter_mut().nth(index)?;
        let checked_at = Instant::now();
        let protection = match screen {
            Screen::Example(p) => p.refresh_draft(
                &recovery.keeper,
                recovery.labels.get(&open).map(String::as_str),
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
            first: 0,
            labels: HashMap::new(),
        }
    }
}
