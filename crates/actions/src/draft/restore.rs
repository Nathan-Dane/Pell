use super::{Alignment, DraftIdentity, DraftStore, Worker, start};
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
    fn from_replay(stop: Stop) -> Self {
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
    /// The new checkpoint could not be made durable.
    Checkpoint(io::Error),
}

/// An unsaved, untitled copy. The session has no previous history or file
/// authority. Its first save must acquire a new destination through Save As.
pub struct RestoredDraft {
    pub session: RestoredSession,
    pub worker: Worker,
    pub source: RecoveryReport,
}

/// The admitted copy and its encoding prefix, transferred together.
pub struct RestoredSession {
    session: Session,
    prefix: &'static str,
}

impl RestoredSession {
    /// The BOM stays outside the session's editing coordinates.
    pub fn into_parts(self) -> (Session, &'static str) {
        (self.session, self.prefix)
    }
}

impl DraftStore {
    /// Recover a known identity and checkpoint a fresh copy off the input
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
        let text = recovered.text.as_str();
        const BOM: &str = "\u{feff}";
        let (prefix, body) = text
            .strip_prefix(BOM)
            .map_or(("", text), |body| (BOM, body));
        let mut session = Session::bounded(body.to_owned(), EDITABLE_LIMIT - prefix.len())
            .map_err(RestoreError::Admission)?;
        let (mut capture, mut worker) =
            start(session.byte_limit(), prefix, session.document().revision())
                .expect("a bounded restore including its BOM fits one draft");

        // Keep the original leased until the independent checkpoint is durable.
        let durable = worker
            .write_checkpoint(&self.0, text)
            .map_err(RestoreError::Checkpoint)?;
        drop(original);
        capture.durable = Some(durable);
        capture.alignment = Alignment::Aligned;
        session.draft = Some(capture);

        Ok(RestoredDraft {
            session: RestoredSession { session, prefix },
            worker,
            source,
        })
    }
}
