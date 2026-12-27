//! Sessions bind to the application at construction. Standalone callers use
//! the same document operations and release owners inline.
use crate::disposal::{Lane, Supervisor, Ticket};
use pell_document::{Document, EditOutcome, Rejection, RetiredBranch, Revision, TextSnapshot};
use std::io;
use std::ops::Range;
use std::sync::{Arc, Mutex, Weak};

// Each slot covers one live, queued or retiring owner across all windows.
const CAPACITY: usize = 256;
// Parked tabs must leave room to save or discard redo without closing a tab.
const TRANSIENT_SLOTS: usize = 8;
// A draft checkpoint is itself transient, so it may take one of those slots.
// This is a threshold on free slots, not a checkpoint count: at full
// admission one checkpoint fits and seven slots remain for saves and redo.
const CHECKPOINT_SPARE: usize = TRANSIENT_SLOTS - 1;
type Route = Arc<Lane<Payload>>;

// Only the application owns the registration. Late readers retain just
// the route, so they cannot enroll new sessions into a stopped application.
struct Registration {
    lane: Route,
}

static ACTIVE: Mutex<Weak<Registration>> = Mutex::new(Weak::new());

// Only the fields' destructors run on the disposal thread.
enum Payload {
    History { _document: Document },
    Branch { _branch: RetiredBranch },
    Reader { _text: TextSnapshot },
}

/// Keep this guard alive across the application event loop. Dropping it
/// closes admission and leaves the worker to drain outstanding reservations.
#[must_use]
pub struct DocumentResources {
    supervisor: Supervisor<Payload>,
    registration: Arc<Registration>,
}

impl DocumentResources {
    /// Install once before creating application sessions.
    pub fn start() -> io::Result<Self> {
        let mut active = ACTIVE.lock().expect("document registration");
        if active.upgrade().is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let (supervisor, lane) = Supervisor::new(CAPACITY)?;
        let registration = Arc::new(Registration {
            lane: Arc::new(lane),
        });
        *active = Arc::downgrade(&registration);
        Ok(Self {
            supervisor,
            registration,
        })
    }

    /// After the event loop, join the drain if all producers are gone.
    /// Surviving sessions or captures keep the detached drain alive instead.
    pub fn shutdown(self) -> io::Result<()> {
        self.supervisor.stop();
        if let Ok(registration) = Arc::try_unwrap(self.registration)
            && let Ok(last) = Arc::try_unwrap(registration.lane)
        {
            drop(last);
            self.supervisor.join()?;
        }
        Ok(())
    }
}

fn active_lane() -> Option<Route> {
    ACTIVE
        .lock()
        .expect("document registration")
        .upgrade()
        .map(|app| app.lane.clone())
}

fn reserve(lane: Option<&Route>, spare: usize) -> Result<Option<Ticket<Payload>>, Rejection> {
    lane.map(|lane| lane.try_reserve_leaving(spare).ok_or(Rejection::Busy))
        .transpose()
}

pub(super) struct OwnedDocument {
    document: Option<Document>,
    ticket: Option<Ticket<Payload>>,
    lane: Option<Route>,
}

impl OwnedDocument {
    pub(super) fn fresh(text: &str) -> Self {
        // This infallible path may leave just the initial root unreserved.
        // A replacement must enroll before the first history entry is added.
        let lane = active_lane();
        let ticket = lane
            .as_ref()
            .and_then(|lane| lane.try_reserve_leaving(TRANSIENT_SLOTS));
        Self {
            document: Some(Document::new(text)),
            ticket,
            lane,
        }
    }

    pub(super) fn admit(text: &str) -> Result<Self, Rejection> {
        let lane = active_lane();
        let ticket = reserve(lane.as_ref(), TRANSIENT_SLOTS)?;
        Ok(Self {
            document: Some(Document::new(text)),
            ticket,
            lane,
        })
    }

    pub(super) fn get(&self) -> &Document {
        self.document.as_ref().expect("live session")
    }

    pub(super) fn get_mut(&mut self) -> &mut Document {
        self.document.as_mut().expect("live session")
    }

    pub(super) fn replace(
        &mut self,
        revision: Revision,
        range: Range<usize>,
        value: &str,
    ) -> Result<EditOutcome, Rejection> {
        let Some(lane) = &self.lane else {
            return self.get_mut().replace(revision, range, value);
        };
        if self.ticket.is_none() {
            self.ticket = Some(
                lane.try_reserve_leaving(TRANSIENT_SLOTS)
                    .ok_or(Rejection::Busy)?,
            );
        }

        let mut ticket = None;
        let document = self.document.as_mut().expect("live session");
        let (outcome, branch) =
            document.replace_with_reservation(revision, range, value, || {
                ticket = lane.try_reserve();
                ticket.is_some()
            })?;
        if !branch.is_empty() {
            ticket
                .expect("reserved redo branch")
                .submit(Payload::Branch { _branch: branch });
        }
        Ok(outcome)
    }

    pub(super) fn capture(&self) -> Result<SavedText, Rejection> {
        self.capture_leaving(0)
    }

    /// Only for draft checkpoints, so saves keep priority over them.
    pub(super) fn capture_checkpoint(&self) -> Result<SavedText, Rejection> {
        self.capture_leaving(CHECKPOINT_SPARE)
    }

    fn capture_leaving(&self, spare: usize) -> Result<SavedText, Rejection> {
        let ticket = reserve(self.lane.as_ref(), spare)?;
        Ok(SavedText(Arc::new(Reader {
            text: Some(self.get().content().clone()),
            ticket,
            _lane: self.lane.clone(),
        })))
    }
}

impl Drop for OwnedDocument {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            ticket.submit(Payload::History {
                _document: self.document.take().expect("live session"),
            });
        }
    }
}

/// A shared reader at one revision. Retain this handle, borrowing the
/// snapshot only while reading, so the final release uses its reservation.
#[derive(Clone)]
pub struct SavedText(Arc<Reader>);

impl SavedText {
    pub fn content(&self) -> &TextSnapshot {
        self.0.text.as_ref().expect("live capture")
    }
}

struct Reader {
    text: Option<TextSnapshot>,
    ticket: Option<Ticket<Payload>>,
    // Keep shutdown from joining while this ticket can still submit.
    _lane: Option<Route>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            ticket.submit(Payload::Reader {
                _text: self.text.take().expect("live capture"),
            });
        }
    }
}

#[cfg(test)]
mod tests;
