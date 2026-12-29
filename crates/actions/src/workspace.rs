//! Open items outlive their activation. The host supplies the portable item
//! type so Actions never needs to know how a note or inspection is presented.
use crate::{OpenId, Snapshot, draft::Secured};
mod jobs;
use jobs::Jobs;

#[cfg(test)]
mod tests;

/// One ordered set of open items. One of them is always active, unless the set
/// is empty.
pub struct Workspace<T> {
    items: Vec<(OpenId, T)>,
    /// Names no item only when there are none.
    active: usize,
    closing: Option<Closing>,
    jobs: Jobs,
}

/// One attempt owns the whole walk. Dropping it drops every answer.
struct Closing {
    window: bool,
    origin: Option<OpenId>,
    reviewing: Option<OpenId>,
    pending: Vec<OpenId>,
    answers: Vec<Answer>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Clean,
    Pending,
    Saved,
    Discard,
    CloseAnyway(Secured),
}

struct Answer {
    owner: OpenId,
    snapshot: Snapshot,
    evidence: u64,
    choice: Choice,
}

impl Answer {
    fn refusal(
        &self,
        (snapshot, evidence, needs_confirmation): (Snapshot, u64, bool),
    ) -> Option<CloseStep> {
        if self.snapshot != snapshot || self.evidence != evidence {
            return Some(CloseStep::Changed(self.owner));
        }
        if self.choice == Choice::Pending {
            return Some(CloseStep::Stale);
        }
        (needs_confirmation && !matches!(self.choice, Choice::Discard | Choice::CloseAnyway(_)))
            .then_some(CloseStep::Stale)
    }
}

/// The host handles focus and prompts. Only Removed drops an item here, and it
/// can leave none. Window answers a window close and keeps every item.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum CloseStep {
    Window,
    Review(OpenId),
    Removed(OpenId),
    /// The first tab in display order whose answer no longer applies.
    Changed(OpenId),
    Stale,
}

impl<T> Workspace<T> {
    pub fn new(initial: T) -> Self {
        Self {
            items: vec![(OpenId::new(), initial)],
            ..Self::empty()
        }
    }

    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            active: 0,
            closing: None,
            jobs: Jobs::default(),
        }
    }

    pub fn active(&self) -> Option<&T> {
        self.items.get(self.active).map(|(_, item)| item)
    }
    pub fn active_mut(&mut self) -> Option<&mut T> {
        self.items.get_mut(self.active).map(|(_, item)| item)
    }
    pub fn is_closing(&self) -> bool {
        self.closing.is_some()
    }

    pub fn active_id(&self) -> Option<OpenId> {
        self.items.get(self.active).map(|(id, _)| *id)
    }
    pub fn active_index(&self) -> usize {
        self.active
    }
    pub fn count(&self) -> usize {
        self.items.len()
    }
    pub fn at(&self, index: usize) -> Option<(OpenId, &T)> {
        self.items.get(index).map(|(id, item)| (*id, item))
    }
    pub fn position(&self, id: OpenId) -> Option<usize> {
        self.items.iter().position(|(key, _)| *key == id)
    }
    pub fn items(&self) -> impl Iterator<Item = (OpenId, &T)> {
        self.items.iter().map(|(id, item)| (*id, item))
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (OpenId, &mut T)> {
        self.items.iter_mut().map(|(id, item)| (*id, item))
    }

    pub fn activate(&mut self, id: OpenId) -> bool {
        let Some(index) = self.position(id) else {
            return false;
        };
        // Only the expected review may continue a close sequence.
        if index != self.active
            && !self
                .closing
                .as_ref()
                .is_some_and(|c| c.window && c.reviewing == Some(id))
        {
            self.closing = None;
        }
        self.yield_focus();
        self.active = index;
        true
    }

    /// Move an item into the place `target` holds. The items between them
    /// shift by one. The active item, pending jobs and their owners stay the
    /// same. Refuse retired identities and any close in progress.
    pub fn relocate(&mut self, id: OpenId, target: OpenId) -> bool {
        if self.closing.is_some() || id == target {
            return false;
        }
        let (Some(from), Some(to), Some(active)) =
            (self.position(id), self.position(target), self.active_id())
        else {
            return false;
        };
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.active = self.position(active).expect("relocation keeps every item");
        true
    }

    pub fn add(&mut self, value: T) -> OpenId {
        let id = self.add_background(value);
        self.yield_focus();
        self.active = self.items.len() - 1;
        id
    }

    /// Enrol an item without moving input away from the active session. The
    /// first item in an empty set becomes active, as nothing else can be.
    pub fn add_background(&mut self, value: T) -> OpenId {
        let id = OpenId::new();
        self.closing = None;
        self.items.push((id, value));
        id
    }

    pub fn replace_active(&mut self, value: T) -> OpenId {
        let id = OpenId::new();
        self.closing = None;
        self.yield_focus();
        match self.items.get_mut(self.active) {
            Some(item) => *item = (id, value),
            None => self.items.push((id, value)),
        }
        id
    }

    pub fn begin_tab_close(&mut self) {
        self.yield_focus();
        if !self.opening() && self.writer().is_none() {
            self.closing = self.active_id().map(|id| Closing {
                window: false,
                origin: None,
                reviewing: Some(id),
                pending: Vec::new(),
                answers: Vec::new(),
            });
        }
    }

    /// Retire pending Opens after admitting a window close, before file
    /// checks. Slots stay charged until the corresponding workers answer.
    pub fn abandon_opens_for_window_close(&mut self) {
        if !self.is_closing() && self.writer().is_none() {
            self.abandon_opens();
        }
    }

    /// The active item is reviewed first. Never remove previously reviewed
    /// items during quit: cancellation must restore the entire working set.
    pub fn begin_window_close(&mut self, mut dirty: impl FnMut(&T) -> bool) {
        if self.writer().is_some() {
            return;
        }
        self.abandon_opens();
        let origin = self.active_id();
        let pending = self
            .items
            .iter()
            .rev()
            .filter_map(|(id, item)| (Some(*id) != origin && dirty(item)).then_some(*id))
            .collect();
        self.closing = Some(Closing {
            window: true,
            answers: Vec::new(),
            origin,
            reviewing: origin,
            pending,
        });
    }

    /// Capture the return tab before an answer ends the walk.
    pub fn close_origin(&self) -> Option<OpenId> {
        self.closing.as_ref()?.origin
    }

    pub fn cancel_close(&mut self) -> Option<OpenId> {
        self.closing.take()?.origin
    }

    /// Include the initially clean tabs, even though they need no review.
    pub fn capture_close(&mut self, state: impl Fn(&T) -> Option<(Snapshot, u64, bool)>) {
        let Some(close) = &mut self.closing else {
            return;
        };
        close.answers = self
            .items
            .iter()
            .filter(|(id, _)| close.window || Some(*id) == close.reviewing)
            .filter_map(|(id, item)| {
                let (snapshot, evidence, ask) = state(item)?;
                Some(Answer {
                    owner: *id,
                    snapshot,
                    evidence,
                    choice: if ask { Choice::Pending } else { Choice::Clean },
                })
            })
            .collect();
    }

    /// Only a live, accepted prompt may update the evidence it answered.
    /// Editing the document ends the attempt, even if its text was restored.
    pub fn accept_close(&mut self, snapshot: Snapshot, evidence: u64, discarded: bool) {
        self.record_answer(
            snapshot,
            evidence,
            if discarded {
                Choice::Discard
            } else {
                Choice::Saved
            },
        );
    }

    pub fn accept_secured(&mut self, snapshot: Snapshot, evidence: u64, secured: Secured) -> bool {
        self.record_answer(snapshot, evidence, Choice::CloseAnyway(secured))
    }

    fn record_answer(&mut self, snapshot: Snapshot, evidence: u64, choice: Choice) -> bool {
        let active = self.active_id();
        let Some(close) = &mut self.closing else {
            return false;
        };
        if close.reviewing == active
            && let Some(answer) = close.answers.iter_mut().find(|a| Some(a.owner) == active)
            && answer.snapshot == snapshot
            && answer.choice == Choice::Pending
        {
            answer.evidence = evidence;
            answer.choice = choice;
            return true;
        }
        false
    }

    /// A repeated close cannot start a second question after an answer.
    pub fn reviewing_close(&self) -> bool {
        self.closing.as_ref().is_some_and(|c| {
            c.reviewing == self.active_id()
                && !c.answers.iter().any(|a| {
                    Some(a.owner) == c.reviewing
                        && !matches!(a.choice, Choice::Clean | Choice::Pending)
                })
        })
    }

    /// Only the last step needs a second read, across all accepted copies.
    pub fn verification_set(&self) -> Vec<Secured> {
        let Some(close) = self.closing.as_ref().filter(|c| c.pending.is_empty()) else {
            return Vec::new();
        };
        close
            .answers
            .iter()
            .filter_map(|a| match a.choice {
                Choice::CloseAnyway(copy) => Some(copy),
                _ => None,
            })
            .collect()
    }

    pub fn finish_close(&mut self) -> CloseStep {
        self.finish_close_checked(|_| None)
    }

    /// Validate the complete walk in the update that commits it. No item
    /// leaves the workspace while another answer is still outstanding.
    pub fn finish_close_checked(
        &mut self,
        state: impl Fn(&T) -> Option<(Snapshot, u64, bool)>,
    ) -> CloseStep {
        self.finish_verified(state, |_, _, _| false)
    }

    pub fn finish_verified(
        &mut self,
        state: impl Fn(&T) -> Option<(Snapshot, u64, bool)>,
        valid: impl FnMut(OpenId, &mut T, Secured) -> bool,
    ) -> CloseStep {
        self.finish_verified_with(state, valid, |_, _, _, _| {})
    }

    /// After every answer passes, visit only committed Clean, Saved and
    /// Discard answers before dropping any item. The last flag is true
    /// exclusively for an explicit Discard. Close anyway always keeps its copy.
    pub fn finish_verified_with(
        &mut self,
        state: impl Fn(&T) -> Option<(Snapshot, u64, bool)>,
        mut valid: impl FnMut(OpenId, &mut T, Secured) -> bool,
        mut commit: impl FnMut(OpenId, &mut T, Snapshot, bool),
    ) -> CloseStep {
        if self.writer().is_some() || self.opening() {
            return CloseStep::Stale;
        }
        let Some(mut close) = self.closing.take() else {
            return CloseStep::Stale;
        };
        if close.reviewing != self.active_id() {
            return CloseStep::Stale;
        }
        if let Some(next) = close.pending.pop() {
            close.reviewing = Some(next);
            self.closing = Some(close);
            return CloseStep::Review(next);
        }
        let mut answers = close.answers.iter();
        for (id, item) in &mut self.items {
            if (close.window || Some(*id) == close.reviewing)
                && let Some(live) = state(item)
            {
                let Some(answer) = answers.next().filter(|a| a.owner == *id) else {
                    return CloseStep::Stale;
                };
                if let Choice::CloseAnyway(copy) = answer.choice
                    && !valid(*id, item, copy)
                {
                    return CloseStep::Changed(*id);
                }
                if let Some(step) = answer.refusal(live) {
                    return step;
                }
            }
        }
        if answers.next().is_some() {
            return CloseStep::Stale;
        }
        let mut answers = close.answers.into_iter().peekable();
        for (id, item) in &mut self.items {
            if let Some(answer) = answers.next_if(|a| a.owner == *id)
                && !matches!(answer.choice, Choice::CloseAnyway(_))
            {
                commit(*id, item, answer.snapshot, answer.choice == Choice::Discard);
            }
        }
        if close.window {
            CloseStep::Window
        } else {
            let (id, _) = self.items.remove(self.active);
            self.active = self.active.min(self.items.len().saturating_sub(1));
            CloseStep::Removed(id)
        }
    }
}

#[cfg(test)]
#[test]
fn pending_read_blocks_verified_commit_until_resolved() {
    let snapshot = crate::Session::new(String::new()).snapshot();
    let mut w = Workspace::new(snapshot);
    let owner = w.active_id().expect("note");
    let state = |s: &Snapshot| Some((*s, 0, true));
    w.begin_window_close(|_| true);
    w.capture_close(state);
    w.accept_close(snapshot, 0, true);

    // Public admission prevents this overlap. Preserve the completed walk
    // while reserving a real read to exercise the final guard in isolation.
    let walk = w.closing.take().expect("accepted window close");
    assert!(w.reserve_read(1, false));
    w.closing = Some(walk);
    let mut committed = Vec::new();
    let finish = |w: &mut Workspace<Snapshot>, committed: &mut Vec<_>| {
        w.finish_verified_with(
            state,
            |_, _, _| unreachable!(),
            |id, _, saved, discard| {
                committed.push((id, saved, discard));
            },
        )
    };
    assert_eq!(finish(&mut w, &mut committed), CloseStep::Stale);
    assert!(committed.is_empty());
    assert!(w.is_closing() && w.opening());
    assert_eq!(w.resolve_open(1, false), Some(false));
    assert_eq!(finish(&mut w, &mut committed), CloseStep::Window);
    assert_eq!(committed, [(owner, snapshot, true)]);
}
