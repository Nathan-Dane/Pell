//! Read a single granted lineage. Only tests issue grants today. Work runs off
//! the input thread. The host serializes delivery and revocation via &mut self.

use crate::{OpenId, Rejection, draft::RestoredSession};
use pell_storage::history::store as archive;
use std::io::ErrorKind;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(test)]
mod tests;

pub const PREVIEW_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VersionId(archive::VersionId);

#[derive(Debug, Eq, PartialEq)]
pub struct Row {
    pub id: VersionId,
    pub saved_seconds: u64,
    pub bytes: usize,
}

#[derive(Clone, Copy)]
pub enum Request {
    List,
    Preview(VersionId),
    Restore(VersionId),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Listed(Vec<Row>),
    Preview { text: String, truncated: bool },
    Restored(OpenId),
}

#[derive(Debug, Eq, PartialEq)]
pub enum HistoryFailure {
    Denied,
    Stale,
    Storage(ErrorKind),
    Admission(Rejection),
}

struct Grant {
    archive: Arc<archive::Archive>,
    revoked: AtomicBool,
    read: bool,
    open: bool,
}

impl Grant {
    fn check(&self, request: Request) -> Result<(), HistoryFailure> {
        let allowed = match request {
            Request::List => true,
            Request::Preview(_) => self.read,
            Request::Restore(_) => self.open,
        };
        if !allowed || self.revoked.load(Ordering::Acquire) {
            return Err(HistoryFailure::Denied);
        }
        Ok(())
    }
}

/// A host-bound grant. The installer cannot be supplied by a restore request.
pub struct History {
    grant: Arc<Grant>,
    install: Box<dyn FnMut(RestoredSession) -> Result<OpenId, Rejection>>,
}

pub struct Work {
    grant: Arc<Grant>,
    request: Request,
}

enum Prepared {
    Reply(Outcome),
    Copy(Box<RestoredSession>),
}

/// Keep even failures private until the originating grant is checked again.
pub struct Delivery {
    work: Work,
    result: Result<Prepared, HistoryFailure>,
}

impl History {
    pub fn revoke(&mut self) {
        self.grant.revoked.store(true, Ordering::Release);
    }

    pub fn start(&self, request: Request) -> Result<Work, HistoryFailure> {
        self.grant.check(request)?;
        Ok(Work {
            grant: Arc::clone(&self.grant),
            request,
        })
    }

    pub fn finish(&mut self, delivery: Delivery) -> Result<Outcome, HistoryFailure> {
        if !Arc::ptr_eq(&self.grant, &delivery.work.grant) {
            return Err(HistoryFailure::Denied);
        }
        self.grant.check(delivery.work.request)?;
        match delivery.result? {
            Prepared::Reply(outcome) => Ok(outcome),
            Prepared::Copy(session) => (self.install)(*session)
                .map(Outcome::Restored)
                .map_err(HistoryFailure::Admission),
        }
    }
}

impl Drop for History {
    fn drop(&mut self) {
        self.revoke();
    }
}

impl Work {
    pub fn run(self) -> Delivery {
        let result = self.prepare();
        Delivery { work: self, result }
    }

    fn prepare(&self) -> Result<Prepared, HistoryFailure> {
        self.grant.check(self.request)?;
        let versions = self
            .grant
            .archive
            .read()
            .map_err(|error| HistoryFailure::Storage(error.kind()))?;
        let id = match self.request {
            Request::List => {
                let rows = versions
                    .into_iter()
                    .map(|version| Row {
                        id: VersionId(version.id),
                        saved_seconds: version.saved_seconds,
                        bytes: version.text.len(),
                    })
                    .collect();
                return Ok(Prepared::Reply(Outcome::Listed(rows)));
            }
            Request::Preview(id) | Request::Restore(id) => id,
        };
        let mut text = versions
            .into_iter()
            .find(|version| version.id == id.0)
            .ok_or(HistoryFailure::Stale)?
            .text;
        if matches!(self.request, Request::Restore(_)) {
            return RestoredSession::from_text(&text)
                .map(Box::new)
                .map(Prepared::Copy)
                .map_err(HistoryFailure::Admission);
        }
        let truncated = text.len() > PREVIEW_BYTES;
        if truncated {
            text.truncate(text.floor_char_boundary(PREVIEW_BYTES));
        }
        Ok(Prepared::Reply(Outcome::Preview { text, truncated }))
    }
}
