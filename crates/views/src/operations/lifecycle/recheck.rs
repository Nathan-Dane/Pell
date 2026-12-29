//! Compare the note in front with its file after the window or tab returns.
//! A window runs one comparison at a time. Its answer can only change the
//! disk warning of the version it read.
use super::next_generation;
use crate::{
    operations::{Files, OpenId},
    presentation::files::{DiskVersion, Standing},
    window::{Screen, WindowSessions},
};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Rechecks {
    /// The item in front when a comparison was last considered.
    front: Option<OpenId>,
    /// Something returned to the front and has not been compared since.
    /// Repeated returns ask only once, for whatever is in front by then.
    due: bool,
    running: Option<Running>,
}

/// Occupied until the worker answers. A stalled read cannot be stopped, so
/// retiring it withdraws its answer and never frees the slot for a second one.
struct Running {
    id: u64,
    owner: OpenId,
    retired: bool,
}

impl Rechecks {
    /// A save or close check supersedes only its own note’s comparison.
    pub(super) fn retire(&mut self, owner: OpenId) {
        if let Some(running) = &mut self.running
            && running.owner == owner
        {
            running.retired = true;
        }
    }
}

struct Request {
    id: u64,
    owner: OpenId,
    held: DiskVersion,
}

#[must_use]
pub struct RecheckWork {
    request: Request,
    path: PathBuf,
}

#[must_use]
pub struct RecheckReply {
    request: Request,
    standing: Standing,
}

impl RecheckWork {
    /// Run on a worker. This only reads.
    pub fn execute(self, files: Files) -> RecheckReply {
        let Self { request, path } = self;
        let standing = files.checked.recheck(&path, &request.held);
        RecheckReply { request, standing }
    }
}

impl WindowSessions {
    /// The window became active, so the file in front may have changed since.
    pub fn window_returned(&mut self) {
        self.rechecks.due = true;
    }

    /// Start the comparison that is due, if any. Call this after the window or
    /// a tab returns, a save settles or a comparison ends. A tab that came to
    /// the front since the last call is due by itself. A running comparison or
    /// save keeps the request until the next call.
    pub fn start_recheck(&mut self) -> Option<RecheckWork> {
        if self.is_terminal() {
            return None;
        }
        let front = self.active_id();
        if self.rechecks.front != front {
            self.rechecks.front = front;
            self.rechecks.due = true;
        }
        if self.checking.is_some()
            || !self.rechecks.due
            || self.rechecks.running.is_some()
            || self.writer().is_some()
        {
            return None;
        }
        self.rechecks.due = false;
        let Some(Screen::Example(presenter)) = self.active() else {
            return None;
        };
        let (path, held) = presenter.held_file()?;
        let work = RecheckWork {
            path: path.to_owned(),
            request: Request {
                id: next_generation(),
                owner: front?,
                held: held.clone(),
            },
        };
        self.rechecks.running = Some(Running {
            id: work.request.id,
            owner: work.request.owner,
            retired: false,
        });
        Some(work)
    }

    /// Return whether a displayed warning changed. The answer belongs to the
    /// tab it was asked for, in front or not, and only while that tab still
    /// holds the very capture that was compared.
    pub fn finish_recheck(&mut self, reply: RecheckReply) -> bool {
        let RecheckReply { request, standing } = reply;
        let running = &mut self.rechecks.running;
        let Some(running) = running.take_if(|running| running.id == request.id) else {
            return false;
        };
        if running.retired || self.is_terminal() {
            return false;
        }
        self.workspace
            .iter_mut()
            .find(|(id, _)| *id == request.owner)
            .is_some_and(|(_, screen)| match screen {
                Screen::Example(presenter) => presenter.note_recheck(&request.held, standing),
                Screen::Inspection(_) => false,
            })
    }
}
