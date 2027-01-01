//! Worker preparation for creating a sibling or a child. Only the trusted
//! host holds these plans. A listed name alone conveys no mutation right.
use super::organize::{
    Destination, Impact, Operation, Origin, Outcome, PlanId, Preview, Reason, Review, ReviewSlot,
    Right, storage_reason, validate_name,
};
use super::{EntryKind, ListedEntry, ListedFolder, PinnedFile, RootSource, relative};
use pell_storage::listing::{CreateResult, DirectoryPin, Kind, SourcePin, duplicate::Duplicate};
use std::ffi::{OsStr, OsString};

#[cfg(test)]
mod tests;

fn refusal(error: std::io::Error) -> Reason {
    if DirectoryPin::file_access_refused(&error)
        || pell_storage::listing::duplicate::access_mismatch(&error)
    {
        Reason::CopyAccess
    } else {
        storage_reason(error)
    }
}

/// A request for selection evidence, before the person enters a name.
pub struct CreationRequest {
    folder: ListedFolder,
    kind: SelectionKind,
}

enum SelectionKind {
    File,
    Folder,
    Duplicate(OsString),
}

impl CreationRequest {
    pub fn new_file(folder: ListedFolder) -> Self {
        Self {
            folder,
            kind: SelectionKind::File,
        }
    }
    pub fn new_folder(folder: ListedFolder) -> Self {
        Self {
            folder,
            kind: SelectionKind::Folder,
        }
    }
    pub fn duplicate(entry: &ListedEntry) -> Result<Self, Reason> {
        if entry.kind() == EntryKind::Link {
            return Err(Reason::Link);
        }
        if entry.kind() != EntryKind::File {
            return Err(Reason::Unsupported);
        }
        if !super::is_child_name(entry.name()) {
            return Err(Reason::InvalidName);
        }
        Ok(Self {
            folder: ListedFolder(entry.folder.clone()),
            kind: SelectionKind::Duplicate(entry.name().to_owned()),
        })
    }

    pub fn right(&self) -> Right {
        match self.kind {
            SelectionKind::File => Right::NewFile,
            SelectionKind::Folder => Right::NewFolder,
            SelectionKind::Duplicate(_) => Right::DuplicateSaved,
        }
    }

    /// Check the exact issuing grant, right, visit and subtree on both sides
    /// of worker inspection. Discard a retired selection before disclosure.
    pub fn pin(self, authorized: impl Fn() -> bool) -> Result<CreationSelection, Reason> {
        checked(authorized, || {
            let path = relative(&self.folder.components()).ok_or(Reason::InvalidName)?;
            let parent = match &self.folder.0.root.0.source {
                RootSource::Native(root) => root
                    .pin()
                    .and_then(|pin| pin.directory(&path))
                    .map_err(refusal)?,
                #[cfg(feature = "test-support")]
                RootSource::Fixture(_) => return Err(Reason::Unsupported),
            };
            let selected = match self.kind {
                SelectionKind::File => Selected::File(parent),
                SelectionKind::Folder => Selected::Folder(parent),
                SelectionKind::Duplicate(leaf) => {
                    Selected::Duplicate(parent.source(&leaf, Kind::File).map_err(refusal)?)
                }
            };
            Ok(CreationSelection(selected))
        })
    }
}

fn checked<T>(
    authorized: impl Fn() -> bool,
    inspect: impl FnOnce() -> Result<T, Reason>,
) -> Result<T, Reason> {
    if !authorized() {
        return Err(Reason::Stale);
    }
    let result = inspect();
    if !authorized() {
        return Err(Reason::Stale);
    }
    result
}

enum Selected {
    File(DirectoryPin),
    Folder(DirectoryPin),
    Duplicate(SourcePin),
}

/// Hold the selected directory chain or original duplicate source throughout
/// naming. Never replace the selection with a fresh lookup upon submission.
pub struct CreationSelection(Selected);

impl CreationSelection {
    pub fn named(self, name: &str, authorized: impl Fn() -> bool) -> Result<CreationPin, Reason> {
        checked(authorized, || {
            validate_name(name)?;
            let (intent, effect) = match self.0 {
                Selected::File(parent) => (
                    Operation::NewFile {
                        at: Destination::Current,
                        name: name.into(),
                    },
                    Effect::Create(parent),
                ),
                Selected::Folder(parent) => (
                    Operation::NewFolder {
                        at: Destination::Current,
                        name: name.into(),
                    },
                    Effect::Create(parent),
                ),
                Selected::Duplicate(source) => {
                    let leaf = source
                        .relative()
                        .file_name()
                        .ok_or(Reason::Stale)?
                        .to_owned();
                    if leaf == OsStr::new(name) {
                        return Err(Reason::Exists);
                    }
                    let duplicate =
                        Duplicate::prepare(source, OsStr::new(name)).map_err(refusal)?;
                    (
                        Operation::Duplicate {
                            entry: leaf,
                            name: name.into(),
                        },
                        Effect::Duplicate(Box::new(duplicate)),
                    )
                }
            };
            let pin = CreationPin { intent, effect };
            pin.revalidate()?;
            Ok(pin)
        })
    }
}

enum Effect {
    Create(DirectoryPin),
    Duplicate(Box<Duplicate>),
}

/// Opaque worker evidence, held through review. Never pin again on approval.
pub struct CreationPin {
    intent: Operation<OsString>,
    effect: Effect,
}

impl CreationPin {
    pub fn right(&self) -> Right {
        self.intent.right()
    }

    pub fn revalidate(&self) -> Result<(), Reason> {
        match &self.effect {
            Effect::Create(parent) if self.right() == Right::NewFile => parent
                .revalidate()
                .and_then(|()| parent.check_new_file_access()),
            Effect::Create(parent) => parent.revalidate(),
            Effect::Duplicate(copy) => copy.revalidate(),
        }
        .map_err(refusal)
    }

    fn dispatch(
        self,
        authorize: impl FnOnce() -> Result<(), Reason>,
        progress: impl FnMut(u64, u64) -> bool,
    ) -> CreationReceipt {
        let mut denial = None;
        let guard = || {
            authorize().map_err(|reason| {
                denial = Some(reason);
                std::io::Error::from(std::io::ErrorKind::PermissionDenied)
            })
        };
        let result = match (self.effect, self.intent) {
            (Effect::Create(parent), Operation::NewFile { name, .. }) => {
                CreationReceipt::from_result(
                    parent.create_file_if(OsStr::new(&name), guard),
                    |pin| (Some(pin), None),
                )
            }
            (Effect::Create(parent), Operation::NewFolder { name, .. }) => {
                CreationReceipt::from_result(
                    parent.create_folder_if(OsStr::new(&name), guard),
                    |()| (None, None),
                )
            }
            (Effect::Duplicate(copy), Operation::Duplicate { .. }) => {
                let mut stop = DuplicateStop::NotObserved;
                let result = copy.commit(guard, stop.observe(progress));
                CreationReceipt::duplicate(result, stop)
            }
            _ => return CreationReceipt::refused(Reason::Unsupported),
        };
        result.with_denial(denial)
    }
}

/// S is the immutable host witness, including the initiating client and grant,
/// window, root, visit, selected subtree, listing and impact generations.
/// Epochs must never be reused, even if a later grant looks identical.
pub struct CreationDecision<S> {
    scope: S,
    impact: Impact,
    right: Right,
    review: Review,
    id: PlanId,
    slot: ReviewSlot<CreationPin>,
}

impl<S: Eq> CreationDecision<S> {
    pub fn prepare(
        pin: CreationPin,
        scope: S,
        origin: Origin,
        impact: Impact,
    ) -> Result<Self, Reason> {
        let right = pin.right();
        let review = pin.intent.review(origin, Preview::Ready, impact)?;
        let mut slot = ReviewSlot::default();
        let id = slot.prepare(pin, review)?;
        Ok(Self {
            scope,
            impact,
            right,
            review,
            id,
            slot,
        })
    }
    pub fn id(&self) -> PlanId {
        self.id
    }
    pub fn review(&self) -> Review {
        self.review
    }
    pub fn right(&self) -> Right {
        self.right
    }

    /// Only the person's native decision handler may call this.
    pub fn approve(&mut self, id: PlanId, current: &S, impact: Impact) -> Result<(), Reason> {
        if current != &self.scope || impact != self.impact {
            return Err(Reason::Stale);
        }
        self.slot.approve(id)
    }

    /// Consume even on failure. The first check protects inspection. The last
    /// check must atomically consume live authority under the host reservation
    /// after final disk validation. It cannot block or perform I/O.
    /// Duplicate reports bytes processed and total. Returning false requests
    /// a stop. Windows verifies the stage after each progress call before
    /// honoring that request. Linux reports progress before publication.
    /// On macOS progress covers verification after publication, so stopping
    /// the check leaves the copy in place with a warning.
    pub fn commit(
        mut self,
        id: PlanId,
        current: &S,
        impact: Impact,
        check: impl FnOnce(&S, Right) -> Result<(), Reason>,
        authorize: impl FnOnce(&S, Right) -> Result<(), Reason>,
        progress: impl FnMut(u64, u64) -> bool,
    ) -> CreationReceipt {
        if current != &self.scope || self.impact != impact {
            return CreationReceipt::refused(Reason::Stale);
        }
        match self.slot.consume(id, |_| check(&self.scope, self.right)) {
            Ok(pin) => pin.dispatch(|| authorize(&self.scope, self.right), progress),
            Err(reason) => CreationReceipt::refused(reason),
        }
    }
}

/// A warning about a temporary duplicate, independent of publication.
/// Neither variant identifies an entry or permits cleanup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageResidue {
    Unreported,
    MayRemain,
}

impl StageResidue {
    fn from_error(error: &std::io::Error) -> Self {
        if pell_storage::listing::duplicate::stage_may_remain(error) {
            Self::MayRemain
        } else {
            Self::Unreported
        }
    }
}

/// A request records only that Duplicate progress returned false. It does
/// not establish why work ended or whether the copy was published.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicateStop {
    NotObserved,
    Requested,
}

impl DuplicateStop {
    fn observe(
        &mut self,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> impl FnMut(u64, u64) -> bool {
        move |offset, total| {
            let proceed = progress(offset, total);
            if !proceed {
                *self = Self::Requested;
            }
            proceed
        }
    }
}

/// A terminal result. Refresh once after success or uncertainty. Do not retry
/// creation or infer ownership from a name that appears after an error.
#[must_use]
pub struct CreationReceipt {
    outcome: Outcome,
    created: Option<SourcePin>,
    synced: Option<bool>,
    residue: StageResidue,
    stop: DuplicateStop,
}

impl CreationReceipt {
    fn refused(reason: Reason) -> Self {
        Self {
            outcome: Outcome::Refused(reason),
            created: None,
            synced: None,
            residue: StageResidue::Unreported,
            stop: DuplicateStop::NotObserved,
        }
    }

    fn with_denial(self, denial: Option<Reason>) -> Self {
        match denial {
            Some(reason) => Self {
                residue: self.residue,
                stop: self.stop,
                ..Self::refused(reason)
            },
            None => self,
        }
    }

    fn duplicate(result: CreateResult<bool>, stop: DuplicateStop) -> Self {
        Self {
            stop,
            ..Self::from_result(result, |synced| (None, Some(synced)))
        }
    }

    fn from_result<T>(
        result: CreateResult<T>,
        map: impl FnOnce(T) -> (Option<SourcePin>, Option<bool>),
    ) -> Self {
        match result {
            CreateResult::Refused(error) => Self {
                residue: StageResidue::from_error(&error),
                ..Self::refused(refusal(error))
            },
            CreateResult::OutcomeUnknown(error) => Self {
                residue: StageResidue::from_error(&error),
                stop: DuplicateStop::NotObserved,
                outcome: Outcome::OutcomeUnknown,
                created: None,
                synced: None,
            },
            CreateResult::Applied {
                result,
                location_unconfirmed,
            } => {
                let (mut created, synced) = map(result);
                let outcome = if location_unconfirmed.is_some() {
                    created = None;
                    Outcome::AppliedWithWarning(if synced.is_some() {
                        Reason::CopyUnverified
                    } else {
                        Reason::Unconfirmed
                    })
                } else if synced == Some(false) {
                    Outcome::AppliedWithWarning(Reason::Durability)
                } else {
                    Outcome::Applied
                };
                Self {
                    outcome,
                    created,
                    synced,
                    stop: DuplicateStop::NotObserved,
                    residue: location_unconfirmed
                        .as_ref()
                        .map_or(StageResidue::Unreported, StageResidue::from_error),
                }
            }
        }
    }

    pub fn duplicate_stop(&self) -> DuplicateStop {
        self.stop
    }

    pub fn stage_residue(&self) -> StageResidue {
        self.residue
    }

    pub fn outcome(&self) -> Outcome {
        self.outcome
    }
    /// Duplicate checks both flushes. Ordinary creation carries no sync proof.
    pub fn synced(&self) -> Option<bool> {
        self.synced
    }

    /// A separate Open authorization is required. This only supplies the
    /// checked file to ordinary ownership resolution. Failure leaves the file
    /// in place. Never reopen the label, even to retry.
    pub fn open_created(self, allowed: impl Fn() -> bool) -> Result<PinnedFile, Reason> {
        let pin = self.created.ok_or(Reason::Unverified)?;
        if !allowed() {
            return Err(Reason::Denied);
        }
        let file = pin.listed_file();
        if !allowed() {
            return Err(Reason::Denied);
        }
        file.map(PinnedFile::new).map_err(|_| Reason::OpenFailed)
    }
}
