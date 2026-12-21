//! Reserve before acquiring an owner that may be expensive to release. Keep
//! the ticket with that owner until its last use, then submit it exactly once.
//! Capacity covers live tickets, queued payloads and destruction in progress.

use std::io;
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

// The high bit stops reservations atomically. The channel publishes T.
const CLOSED: usize = 1 << (usize::BITS - 1);

/// One per application. Drop stops admissions and detaches the drain.
pub(crate) struct Supervisor<T> {
    free: Arc<AtomicUsize>,
    handle: Option<JoinHandle<io::Result<()>>>,
    payload: PhantomData<fn(T)>,
}

pub(crate) struct Lane<T> {
    free: Arc<AtomicUsize>,
    sender: SyncSender<T>,
}

impl<T> Clone for Lane<T> {
    fn clone(&self) -> Self {
        Self {
            free: self.free.clone(),
            sender: self.sender.clone(),
        }
    }
}

impl<T> Lane<T> {
    /// Refuse immediately when full or stopped, before changing owner state.
    pub(crate) fn try_reserve(&self) -> Option<Ticket<T>> {
        self.try_reserve_leaving(0)
    }

    pub(crate) fn try_reserve_leaving(&self, spare: usize) -> Option<Ticket<T>> {
        self.free
            .try_update(Relaxed, Relaxed, |n| {
                (n > spare && n < CLOSED).then(|| n - 1)
            })
            .ok()?;
        Some(Ticket(Some(self.clone())))
    }
}

/// Dropping an unused reservation cancels it, even during shutdown.
pub(crate) struct Ticket<T>(Option<Lane<T>>);

impl<T> Ticket<T> {
    pub(crate) fn submit(mut self, payload: T) {
        let lane = self.0.take().expect("unsubmitted ticket");
        // This ticket excludes at least one slot from the queue. Its sender
        // keeps the supervisor receiving until this handoff finishes.
        lane.sender
            .try_send(payload)
            .expect("reserved disposal slot");
    }
}

impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        if let Some(lane) = &self.0 {
            lane.free.fetch_add(1, Relaxed);
        }
    }
}

impl<T: Send + 'static> Supervisor<T> {
    /// Use a small positive slot count. If the supervisor cannot start,
    /// propagate the error before accepting any owners.
    pub(crate) fn new(capacity: usize) -> io::Result<(Self, Lane<T>)> {
        Self::start(capacity, Mailbox::drain)
    }

    fn start(
        capacity: usize,
        worker: impl FnOnce(&mut Mailbox<T>) + Send + 'static,
    ) -> io::Result<(Self, Lane<T>)> {
        if !(1..CLOSED).contains(&capacity) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let free = Arc::new(AtomicUsize::new(capacity));
        let (sender, receiver) = sync_channel(capacity);
        let mut inbox = Mailbox {
            free: free.clone(),
            receiver,
            parked: None,
            failed: false,
        };
        let handle = thread::Builder::new()
            .name("disposal supervisor".into())
            .spawn(move || {
                // Only lend the mailbox. If the worker cannot start, exits early
                // or unwinds before destruction, take over on this thread.
                thread::scope(|scope| {
                    if let Ok(handle) = thread::Builder::new()
                        .name("disposal".into())
                        .spawn_scoped(scope, || worker(&mut inbox))
                    {
                        let _ = handle.join();
                    }
                });
                inbox.drain();
                if inbox.failed {
                    return Err(io::Error::other("payload destruction failed"));
                }
                Ok(())
            })?;
        let lane = Lane {
            free: free.clone(),
            sender,
        };
        Ok((
            Self {
                free,
                handle: Some(handle),
                payload: PhantomData,
            },
            lane,
        ))
    }

    /// Call off input after dropping all lanes and settling all tickets.
    /// A destructor panic stops admissions and is reported after draining.
    pub(crate) fn join(mut self) -> io::Result<()> {
        self.stop();
        self.handle
            .take()
            .expect("owned supervisor")
            .join()
            .map_err(|_| io::Error::other("disposal supervisor panicked"))?
    }
}

impl<T> Supervisor<T> {
    /// Outstanding tickets remain valid. Drain ends on sender disconnect.
    pub(crate) fn stop(&self) {
        self.free.fetch_or(CLOSED, Relaxed);
    }
}

impl<T> Drop for Supervisor<T> {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Mailbox<T> {
    free: Arc<AtomicUsize>,
    receiver: Receiver<T>,
    parked: Option<T>,
    failed: bool,
}

impl<T> Mailbox<T> {
    fn receive(&mut self) -> bool {
        if self.parked.is_none() {
            self.parked = self.receiver.recv().ok();
        }
        self.parked.is_some()
    }

    fn drain(&mut self) {
        while self.receive() {
            let payload = self.parked.take().expect("received payload");
            if let Err(_panic) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                // Never retry or refund uncertain destruction. Close admission
                // but continue accepting every already reserved handoff.
                self.free.fetch_or(CLOSED, Relaxed);
                self.failed = true;
            } else {
                self.free.fetch_add(1, Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests;
