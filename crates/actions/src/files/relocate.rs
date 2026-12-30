//! Worker-side relocation of reserved editable bindings. The host owns the
//! cross-window reservation from before impact collection through delivery.
//! Nothing here discovers tabs, takes a UI lock or authorizes a client.
use super::{DiskVersion, OpenId, save};
use crate::browse::organize::{MoveEvidence, Reason, storage_reason};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Held at review time. Never rebuild this list from the active tab at delivery.
pub struct MoveBatch {
    evidence: MoveEvidence,
    bindings: Vec<(OpenId, DiskVersion)>,
}

impl MoveBatch {
    /// The caller must account for *all* affected windows and block unresolved
    /// ownership, inspections, protected notes, pending saves and unsettled
    /// original attempts.
    /// Storage independently proves each supplied version by checked descent.
    pub(crate) fn prepare(
        evidence: MoveEvidence,
        bindings: Vec<(OpenId, DiskVersion)>,
    ) -> Result<Self, Reason> {
        let mut seen = HashSet::new();
        for (id, version) in &bindings {
            if !seen.insert(*id) || version.version().is_err() {
                return Err(Reason::Unverified);
            }
        }
        #[cfg(windows)]
        if !bindings.is_empty() && evidence.source.kind() == pell_storage::listing::Kind::Directory
        {
            return Err(Reason::OpenDescendant);
        }
        evidence.revalidate()?;
        Ok(Self { evidence, bindings })
    }

    /// The callback must atomically validate and consume the host plan,
    /// including the visit, grant, approval and impact generation. It runs
    /// under save serialization. Use an atomic or try_lock and refuse on
    /// contention. No I/O, waiting for another lock or re-entering Save.
    pub(crate) fn commit(
        self,
        authorize: impl FnOnce() -> Result<(), Reason>,
    ) -> Result<MoveReceipt, Reason> {
        let versions = self
            .bindings
            .iter()
            .map(|(_, version)| version.version())
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(storage_reason)?;
        let mut denied = None;
        let result = save::relocate(
            &self.evidence.source,
            &self.evidence.destination,
            &self.evidence.name,
            &versions,
            || {
                authorize().map_err(|reason| {
                    denied = Some(reason);
                    std::io::ErrorKind::PermissionDenied.into()
                })
            },
        );
        MoveReceipt::from_storage(self.bindings, result, denied)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveOutcome {
    Applied,
    AppliedWithWarning(Reason),
    /// The reviewed item is now at the new location. The error leaves the
    /// cause unattributed and this receipt cannot authorize undo.
    ArrivedAfterError,
    OutcomeUnknown,
}

/// Internal reconciliation must run even after a client loses polling rights.
/// Old and new are both retained for the native warning. Never serialize
/// this receipt into a client response.
#[must_use]
pub struct MoveReceipt {
    old: PathBuf,
    new: PathBuf,
    outcome: MoveOutcome,
    synced: bool,
    bindings: Vec<MovedBinding>,
}

impl MoveReceipt {
    fn from_storage(
        bindings: Vec<(OpenId, DiskVersion)>,
        result: save::Relocation,
        denied: Option<Reason>,
    ) -> Result<Self, Reason> {
        match result {
            save::Relocation::Refused(error) => Err(denied.unwrap_or_else(|| {
                if error.kind() == std::io::ErrorKind::ResourceBusy {
                    Reason::Busy
                } else {
                    storage_reason(error)
                }
            })),
            save::Relocation::OutcomeUnknown { old, new, .. } => Ok(Self::new(
                bindings,
                old,
                new,
                MoveOutcome::OutcomeUnknown,
                false,
                Vec::new(),
            )),
            save::Relocation::ArrivedAfterError {
                old,
                new,
                rebound,
                synced,
            } => {
                let verified = rebound.len() == bindings.len();
                Ok(Self::new(
                    bindings,
                    old,
                    new,
                    if verified {
                        MoveOutcome::ArrivedAfterError
                    } else {
                        MoveOutcome::OutcomeUnknown
                    },
                    verified && synced,
                    if verified { rebound } else { Vec::new() },
                ))
            }
            save::Relocation::Applied {
                old,
                new,
                rebound,
                location_unconfirmed,
                synced,
            } => {
                let verified = !location_unconfirmed && rebound.len() == bindings.len();
                let outcome = if !verified {
                    MoveOutcome::AppliedWithWarning(Reason::Unconfirmed)
                } else if rebound.iter().any(Option::is_none) {
                    MoveOutcome::AppliedWithWarning(Reason::Unresolved)
                } else if !synced {
                    MoveOutcome::AppliedWithWarning(Reason::Durability)
                } else {
                    MoveOutcome::Applied
                };
                Ok(Self::new(
                    bindings,
                    old,
                    new,
                    outcome,
                    synced,
                    if verified { rebound } else { Vec::new() },
                ))
            }
        }
    }

    fn new(
        bindings: Vec<(OpenId, DiskVersion)>,
        old: PathBuf,
        new: PathBuf,
        outcome: MoveOutcome,
        synced: bool,
        rebound: Vec<Option<save::Version>>,
    ) -> Self {
        let mut versions = rebound.into_iter();
        let bindings = bindings
            .into_iter()
            .map(|(id, original)| {
                let verified = versions.next().flatten().map(DiskVersion::native);
                MovedBinding {
                    id,
                    original,
                    verified,
                }
            })
            .collect();
        Self {
            old,
            new,
            outcome,
            synced,
            bindings,
        }
    }

    pub fn places(&self) -> (&Path, &Path) {
        (&self.old, &self.new)
    }
    pub fn outcome(&self) -> MoveOutcome {
        self.outcome
    }
    pub fn synced(&self) -> bool {
        self.synced
    }
    pub fn into_bindings(self) -> impl Iterator<Item = MovedBinding> {
        self.bindings.into_iter()
    }
}

/// A missed or stale delivery must never change a newer binding. On an
/// unresolved delivery retain the session and both places, disable direct
/// Save and allow Save As only to an independent destination.
pub struct MovedBinding {
    id: OpenId,
    original: DiskVersion,
    verified: Option<DiskVersion>,
}

impl MovedBinding {
    pub fn id(&self) -> OpenId {
        self.id
    }

    /// Match by exact capture, even if a later open returned identical bytes.
    /// The path comes from the checked new Version, never string substitution.
    pub fn resolve(
        self,
        id: OpenId,
        current: &DiskVersion,
    ) -> Result<(PathBuf, DiskVersion), Reason> {
        if self.id != id || !self.original.same_capture(current) {
            return Err(Reason::Stale);
        }
        let version = self.verified.ok_or(Reason::Unresolved)?;
        let path = version
            .version()
            .map_err(storage_reason)?
            .captured_path()
            .to_owned();
        Ok((path, version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_lock_refusal_is_reported_as_busy() {
        let result = MoveReceipt::from_storage(
            Vec::new(),
            save::Relocation::Refused(std::io::ErrorKind::ResourceBusy.into()),
            None,
        );
        assert!(matches!(result, Err(Reason::Busy)));
    }

    #[test]
    fn unknown_keeps_all_bindings_and_rejects_recaptured_bytes() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().canonicalize()?.join("note");
        std::fs::write(&path, b"saved")?;
        let original = DiskVersion::native(save::probe(&path)?);
        let reopened = DiskVersion::native(save::probe(&path)?);
        let ids = [OpenId::new(), OpenId::new()];
        let target = path.with_file_name("new");
        let receipt = MoveReceipt::from_storage(
            ids.map(|id| (id, original.clone())).into(),
            save::Relocation::OutcomeUnknown {
                old: path.clone(),
                new: target.clone(),
                error: std::io::ErrorKind::Interrupted.into(),
            },
            None,
        )
        .expect("uncertain effect must return a receipt");
        assert_eq!(receipt.places(), (path.as_path(), target.as_path()));
        assert_eq!(receipt.outcome(), MoveOutcome::OutcomeUnknown);
        assert!(!receipt.synced());
        let mut rows = receipt.into_bindings();
        assert!(matches!(
            rows.next().expect("first").resolve(ids[0], &reopened),
            Err(Reason::Stale)
        ));
        assert!(matches!(
            rows.next().expect("second").resolve(ids[1], &original),
            Err(Reason::Unresolved)
        ));
        assert!(rows.next().is_none());
        Ok(())
    }

    #[test]
    fn arrival_after_error_keeps_proven_bindings_and_suspends_the_rest() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let base = root.path().canonicalize()?;
        let old = base.join("old");
        let new = base.join("new");
        std::fs::write(&old, b"saved")?;
        std::fs::write(&new, b"saved")?;
        let original = DiskVersion::native(save::probe(&old)?);
        // Model the checked new capture returned by Storage without moving a file.
        let checked = save::probe(&new)?;
        let ids = [OpenId::new(), OpenId::new()];
        let receipt = MoveReceipt::from_storage(
            ids.map(|id| (id, original.clone())).into(),
            save::Relocation::ArrivedAfterError {
                old: old.clone(),
                new: new.clone(),
                rebound: vec![Some(checked), None],
                synced: false,
            },
            None,
        )
        .expect("confirmed arrival must return a receipt");
        assert_eq!(receipt.places(), (old.as_path(), new.as_path()));
        assert_eq!(receipt.outcome(), MoveOutcome::ArrivedAfterError);
        assert!(!receipt.synced());
        let mut rows = receipt.into_bindings();
        let first = rows.next().expect("verified binding");
        assert_eq!(first.id(), ids[0]);
        let (path, binding) = first.resolve(ids[0], &original).expect("exact capture");
        assert_eq!(path, new);
        assert_eq!(binding.text(), original.text());
        let second = rows.next().expect("suspended binding");
        assert_eq!(second.id(), ids[1]);
        assert!(matches!(
            second.resolve(ids[1], &original),
            Err(Reason::Unresolved)
        ));
        assert!(rows.next().is_none());
        Ok(())
    }
}
