use super::{DraftIdentity, DraftStore};
use crate::{EDITABLE_LIMIT, Rejection, Session};
use pell_storage::draft::{DraftId, Stop};
use std::io::{self, ErrorKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryStop {
    Torn,
    Unsupported,
    Checksum,
    OtherDraft,
    Disconnected,
    InvalidRange,
    InvalidText,
    TooLarge,
    Budget,
}

impl RecoveryStop {
    pub(super) fn from_replay(stop: Stop) -> Self {
        match stop {
            Stop::Torn => Self::Torn,
            Stop::Unsupported => Self::Unsupported,
            Stop::Checksum => Self::Checksum,
            Stop::OtherDraft => Self::OtherDraft,
            Stop::Disconnected => Self::Disconnected,
            Stop::InvalidRange => Self::InvalidRange,
            Stop::InvalidText => Self::InvalidText,
            Stop::TooLarge => Self::TooLarge,
            Stop::Budget => Self::Budget,
        }
    }
}

/// Coverage of the original draft at the time of recovery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RecoveryReport {
    pub sequence: u64,
    pub stopped: Option<RecoveryStop>,
    pub newer_rejected: Option<RecoveryStop>,
    pub newer_unreadable: Option<ErrorKind>,
}

#[derive(Debug)]
pub enum RestoreError {
    /// The original could not be leased or read, including a missing lease.
    Read(io::Error),
    /// No checkpoint verified for the requested identity.
    NoCheckpoint(RecoveryStop),
    /// A fresh bounded session could not be admitted.
    Admission(Rejection),
}

/// An unsaved, untitled copy. The session has no previous history or file
/// authority. Its first save must acquire a new destination through Save As.
pub struct RestoredDraft {
    pub session: RestoredSession,
    pub label: String,
    pub source: RecoveryReport,
}

/// The admitted copy and its encoding prefix, transferred together.
pub struct RestoredSession {
    session: Session,
    prefix: &'static str,
}

impl RestoredSession {
    pub(crate) fn from_text(text: &str) -> Result<Self, Rejection> {
        const BOM: &str = "\u{feff}";
        let (prefix, body) = text
            .strip_prefix(BOM)
            .map_or(("", text), |body| (BOM, body));
        let session = Session::bounded(body.to_owned(), EDITABLE_LIMIT - prefix.len())?;
        Ok(Self { session, prefix })
    }

    /// The BOM stays outside the session's editing coordinates.
    pub fn into_parts(self) -> (Session, &'static str) {
        (self.session, self.prefix)
    }
}

impl DraftStore {
    /// Recover a known identity as a fresh copy off the input
    /// thread. A stopped journal can supply its verified prefix. The original
    /// stays intact and its lease is released before returning the copy.
    pub fn restore(&self, id: DraftIdentity) -> Result<RestoredDraft, RestoreError> {
        let original = self.0.recover(DraftId(id.0)).map_err(RestoreError::Read)?;
        let recovered = original
            .prefix
            .as_ref()
            .map_err(|stop| RestoreError::NoCheckpoint(RecoveryStop::from_replay(*stop)))?;
        let source = RecoveryReport {
            sequence: recovered.sequence,
            stopped: recovered.stopped.map(RecoveryStop::from_replay),
            newer_rejected: original.newer_rejected.map(RecoveryStop::from_replay),
            newer_unreadable: original.newer_unreadable,
        };
        let session =
            RestoredSession::from_text(&recovered.text).map_err(RestoreError::Admission)?;
        Ok(RestoredDraft {
            session,
            label: recovered.label.clone(),
            source,
        })
    }
}
