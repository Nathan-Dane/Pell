//! Open items outlive their activation. The host supplies the portable item
//! type so Actions never needs to know how a note or inspection is presented.
use crate::OpenId;
mod jobs;
use jobs::Jobs;

#[cfg(test)]
mod tests;

/// One ordered set with a mounted item. Closing the final item leaves it
/// alive until the host actually closes the window.
pub struct Workspace<T> {
    items: Vec<(OpenId, T)>,
    active: usize,
    closing: Option<Closing>,
    jobs: Jobs,
}

enum Closing {
    Tab(OpenId),
    Window {
        origin: OpenId,
        reviewing: OpenId,
        pending: Vec<OpenId>,
    },
}

/// The host handles focus and prompts. Only Removed drops an item here.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum CloseStep {
    Window,
    Review(OpenId),
    Removed(OpenId),
    Stale,
}

impl<T> Workspace<T> {
    pub fn new(initial: T) -> Self {
        Self {
            items: vec![(OpenId::new(), initial)],
            active: 0,
            closing: None,
            jobs: Jobs::default(),
        }
    }

    pub fn active(&self) -> &T {
        &self.items[self.active].1
    }
    pub fn active_mut(&mut self) -> &mut T {
        &mut self.items[self.active].1
    }
    pub fn active_id(&self) -> OpenId {
        self.items[self.active].0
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
            && !matches!(self.closing, Some(Closing::Window { reviewing, .. }) if reviewing == id)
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
        let (Some(from), Some(to)) = (self.position(id), self.position(target)) else {
            return false;
        };
        let active = self.active_id();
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

    /// Enrol an item without moving input away from the active session.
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
        self.items[self.active] = (id, value);
        id
    }

    pub fn begin_tab_close(&mut self) {
        self.yield_focus();
        if !self.opening() && self.writer().is_none() {
            self.closing = Some(Closing::Tab(self.active_id()));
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
            .filter_map(|(id, item)| (*id != origin && dirty(item)).then_some(*id))
            .collect();
        self.closing = Some(Closing::Window {
            origin,
            reviewing: origin,
            pending,
        });
    }

    pub fn cancel_close(&mut self) -> Option<OpenId> {
        match self.closing.take() {
            Some(Closing::Window { origin, .. }) => Some(origin),
            _ => None,
        }
    }

    /// Advance only after the current item's save or discard was accepted.
    /// The file lifecycle checks revision and write authority before this call.
    pub fn finish_close(&mut self) -> CloseStep {
        if self.writer().is_some() || self.opening() {
            return CloseStep::Stale;
        }
        match self.closing.take() {
            Some(Closing::Tab(id)) if id == self.active_id() => {
                if self.items.len() == 1 {
                    return CloseStep::Window;
                }
                self.items.remove(self.active);
                self.active = self.active.min(self.items.len() - 1);
                CloseStep::Removed(id)
            }
            Some(Closing::Window {
                origin,
                reviewing,
                mut pending,
            }) if reviewing == self.active_id() => {
                let Some(next) = pending.pop() else {
                    return CloseStep::Window;
                };
                self.closing = Some(Closing::Window {
                    origin,
                    reviewing: next,
                    pending,
                });
                CloseStep::Review(next)
            }
            _ => CloseStep::Stale,
        }
    }
}
