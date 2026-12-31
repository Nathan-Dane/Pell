//! Inert native Delete Permanently policy. Evidence is synthetic and grants
//! no disk authority. The native host owns the question and must drop it or
//! its approval on dismissal, replacement or shutdown.
use super::{AffectedTab, Impact, Reason};
use crate::browse::{EntryKind, is_child_name};
use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::atomic::{AtomicU64, Ordering};

/// Identities and versions stand for exact observations, never path hashes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub object: u64,
    pub parent: u64,
    pub name: OsString,
    pub kind: EntryKind,
    pub size: u64,
    pub modified_ns: i128,
    pub changed_ns: i128,
    pub links: u64,
    pub version: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub row: AffectedTab,
    pub saved_version: Option<u64>,
}

/// Capture all windows together, including inactive tabs. Mark any gaps
/// unresolved in additional, which also covers work without a tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub selection: Vec<File>,
    pub generation: u64,
    pub tabs: Vec<Tab>,
    pub additional: Impact,
}

fn check(state: Impact) -> Result<(), Reason> {
    if state.unresolved {
        Err(Reason::Unverified)
    } else if state.busy {
        Err(Reason::Busy)
    } else if state.dirty {
        Err(Reason::Dirty)
    } else if state.incomplete {
        Err(Reason::Incomplete)
    } else {
        Ok(())
    }
}

/// Identifies a question only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecisionId(u64);

pub struct Decision {
    id: DecisionId,
    evidence: Evidence,
}

impl Decision {
    pub fn prepare(evidence: Evidence) -> Result<Self, Reason> {
        let [file] = evidence.selection.as_slice() else {
            return Err(Reason::Unsupported);
        };
        if file.kind != EntryKind::File {
            return Err(Reason::Unsupported);
        }
        if file.links != 1 {
            return Err(Reason::Link);
        }
        if !is_child_name(&file.name) || file.name.as_encoded_bytes().contains(&0) {
            return Err(Reason::InvalidName);
        }
        check(evidence.additional)?;
        if evidence.additional.open {
            return Err(Reason::Unverified);
        }
        let mut seen = HashSet::new();
        for tab in &evidence.tabs {
            check(tab.row.state)?;
            if !tab.row.state.open || !seen.insert(tab.row.id) {
                return Err(Reason::Unverified);
            }
            if tab.saved_version != Some(file.version) {
                return Err(Reason::Conflict);
            }
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Reason::Busy)?;
        Ok(Self {
            id: DecisionId(serial),
            evidence,
        })
    }

    pub fn id(&self) -> DecisionId {
        self.id
    }

    pub fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    /// Only the affirmative native answer takes this path. Every answer
    /// spends the question, even if it belongs to a different dialog.
    ///
    /// ```compile_fail
    /// use pell_actions::browse::organize::{PlanId, permanent::Decision};
    /// fn wrong_action(question: Decision, trash: PlanId) {
    ///     let current = question.evidence().clone();
    ///     let _ = question.approve(trash, &current);
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// use pell_actions::browse::organize::permanent::{Decision, DecisionId, Evidence};
    /// fn answer_again(question: Decision, id: DecisionId, current: &Evidence) {
    ///     let _ = question.approve(id, current);
    ///     let _ = question.approve(id, current);
    /// }
    /// ```
    pub fn approve(self, id: DecisionId, current: &Evidence) -> Result<Approval, Reason> {
        if id != self.id || current != &self.evidence {
            return Err(Reason::Stale);
        }
        Ok(Approval(self.evidence))
    }
}

/// Cannot be constructed from evidence or a question identifier.
///
/// ```compile_fail
/// use pell_actions::browse::organize::permanent::{Approval, Evidence};
/// fn forge(current: Evidence) -> Approval {
///     Approval(current)
/// }
/// ```
///
/// ```compile_fail
/// use pell_actions::browse::organize::permanent::{Approval, Evidence};
/// fn replay(approval: Approval, current: &Evidence) {
///     let _ = approval.consume(current, || Ok(()));
///     let _ = approval.consume(current, || Ok(()));
/// }
/// ```
pub struct Approval(Evidence);

impl Approval {
    /// Spend approval before checking the complete snapshot again. The
    /// additional fresh check can veto a match but cannot waive a mismatch.
    pub fn consume(
        self,
        current: &Evidence,
        recheck: impl FnOnce() -> Result<(), Reason>,
    ) -> Result<ConsumedPlan, Reason> {
        if current != &self.0 {
            return Err(Reason::Stale);
        }
        recheck()?;
        Ok(ConsumedPlan(self.0))
    }
}

/// The only input to a simulated permanent deletion.
///
/// ```compile_fail
/// use pell_actions::browse::organize::permanent::ConsumedPlan;
/// fn repeat(plan: ConsumedPlan) {
///     let _ = plan.finish(Ok(()));
///     let _ = plan.finish(Ok(()));
/// }
/// ```
pub struct ConsumedPlan(Evidence);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermanentFailure {
    VerifiedUnchanged,
    Unverified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Outcome {
    RefusedUnchanged,
    Done,
    Unknown,
}

impl ConsumedPlan {
    pub fn evidence(&self) -> &Evidence {
        &self.0
    }

    pub fn finish(self, result: Result<(), PermanentFailure>) -> Outcome {
        match result {
            Ok(()) => Outcome::Done,
            Err(PermanentFailure::VerifiedUnchanged) => Outcome::RefusedUnchanged,
            Err(PermanentFailure::Unverified) => Outcome::Unknown,
        }
    }
}
