//! Window-local admission and ownership. Only the matching generation can
//! settle a job. The host can move focus without changing a writer's owner.
use super::{OpenId, Workspace};

const MAX_PENDING: usize = 8;

#[derive(Default)]
pub(super) struct Jobs {
    pending: Vec<u64>,
    abandoned: Vec<u64>,
    /// The latest Open and the item that was active when it began, if any.
    focus: Option<(u64, Option<OpenId>)>,
    writer: Option<(u64, OpenId)>,
}

impl<T> Workspace<T> {
    pub fn opening(&self) -> bool {
        !self.jobs.pending.is_empty()
    }

    pub fn yield_focus(&mut self) {
        self.jobs.focus = None;
    }

    /// Retire just this request. Its worker still counts towards the limit
    /// until resolve_open receives the late reply.
    #[must_use]
    pub fn cancel_open(&mut self, generation: u64) -> bool {
        let jobs = &mut self.jobs;
        let Some(index) = jobs.pending.iter().position(|key| *key == generation) else {
            return false;
        };
        jobs.abandoned.push(jobs.pending.swap_remove(index));
        if jobs.focus.is_some_and(|(key, _)| key == generation) {
            jobs.focus = None;
        }
        true
    }

    pub(super) fn abandon_opens(&mut self) {
        self.yield_focus();
        // Keep worker slots charged if quit is subsequently cancelled.
        self.jobs.abandoned.append(&mut self.jobs.pending);
    }

    #[must_use]
    pub fn reserve_open(&mut self, generation: u64) -> bool {
        self.reserve_read(generation, true)
    }

    /// Background clients must not take or clear a person's focus claim.
    #[must_use]
    pub fn reserve_read(&mut self, generation: u64, foreground: bool) -> bool {
        if foreground {
            self.yield_focus();
        }
        let active = self.active_id();
        let jobs = &mut self.jobs;
        if self.closing.is_some()
            || jobs.writer.is_some()
            || jobs.pending.len() + jobs.abandoned.len() >= MAX_PENDING
            || jobs.pending.contains(&generation)
            || jobs.abandoned.contains(&generation)
        {
            return false;
        }
        jobs.pending.push(generation);
        if foreground {
            jobs.focus = Some((generation, active));
        }
        true
    }

    /// None discards a foreign or abandoned result. A recheck retains its
    /// slot and focus eligibility until the final delivery. Without an active
    /// item the first result to arrive takes focus, whichever was asked last.
    pub fn resolve_open(&mut self, generation: u64, recheck: bool) -> Option<bool> {
        let active = self.active_id();
        let jobs = &mut self.jobs;
        let Some(index) = jobs.pending.iter().position(|key| *key == generation) else {
            jobs.abandoned.retain(|key| *key != generation);
            return None;
        };
        // No item closes while a read is pending, so this one began without
        // an item too. Anything that arrives first ends its claim.
        let focus = active.is_none() || jobs.focus == Some((generation, active));
        if !recheck {
            jobs.pending.swap_remove(index);
            if focus {
                jobs.focus = None;
            }
        }
        Some(focus)
    }

    pub fn writer(&self) -> Option<OpenId> {
        self.jobs.writer.map(|(_, owner)| owner)
    }

    #[must_use]
    pub fn reserve_write(&mut self, generation: u64) -> bool {
        if self.opening() || self.writer().is_some() {
            return false;
        }
        let Some(owner) = self.active_id() else {
            return false;
        };
        self.jobs.writer = Some((generation, owner));
        true
    }

    /// Return the original identity even when retired. The caller must
    /// consume that attempt without delivering it to the replacement.
    pub fn settle_write(&mut self, generation: u64) -> Option<OpenId> {
        let (expected, owner) = self.jobs.writer?;
        if expected != generation {
            return None;
        }
        self.jobs.writer = None;
        Some(owner)
    }
}
