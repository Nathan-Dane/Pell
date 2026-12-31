//! Organization requests carry opaque targets, never caller-selected paths.
//! A preview describes loaded state only. It grants no authority to commit.
use std::path::{Component, Path};

pub mod permanent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination<T> {
    /// The picked authority ceiling.
    Root,
    /// The folder currently being browsed, possibly below the root.
    Current,
    Entry(T),
    /// A Move To destination issued by one scoped walk. Never a source.
    Folder(super::FolderToken),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation<T> {
    NewFile { at: Destination<T>, name: String },
    NewFolder { at: Destination<T>, name: String },
    Rename { entry: T, name: String },
    Move { entry: T, to: Destination<T> },
    Duplicate { entry: T, name: String },
    Trash { entry: T },
    Reveal { item: Destination<T> },
    CopyPath { item: Destination<T> },
    CopyRelativePath { item: Destination<T> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Right {
    NewFile,
    NewFolder,
    Rename,
    Move,
    DuplicateSaved,
    Trash,
    RevealExternal,
    CopyPath,
    CopyRelativePath,
    ClipboardWrite,
    BrowseDestinations,
}

impl Right {
    pub fn required_rights(self) -> &'static [Self] {
        use Right::*;
        match self {
            NewFile => &[NewFile],
            NewFolder => &[NewFolder],
            Rename => &[Rename],
            Move => &[Move],
            DuplicateSaved => &[DuplicateSaved],
            Trash => &[Trash],
            RevealExternal => &[RevealExternal],
            CopyPath => &[CopyPath, ClipboardWrite],
            CopyRelativePath => &[CopyRelativePath, ClipboardWrite],
            ClipboardWrite => &[ClipboardWrite],
            BrowseDestinations => &[BrowseDestinations],
        }
    }
}

impl<T> Operation<T> {
    pub fn right(&self) -> Right {
        match self {
            Self::NewFile { .. } => Right::NewFile,
            Self::NewFolder { .. } => Right::NewFolder,
            Self::Rename { .. } => Right::Rename,
            Self::Move { .. } => Right::Move,
            Self::Duplicate { .. } => Right::DuplicateSaved,
            Self::Trash { .. } => Right::Trash,
            Self::Reveal { .. } => Right::RevealExternal,
            Self::CopyPath { .. } => Right::CopyPath,
            Self::CopyRelativePath { .. } => Right::CopyRelativePath,
        }
    }
    pub fn required_rights(&self) -> &'static [Right] {
        self.right().required_rights()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preview {
    Ready,
    Unchanged,
    ExtensionChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Stale,
    Denied,
    Busy,
    Dirty,
    Incomplete,
    Conflict,
    InvalidName,
    Exists,
    Cycle,
    CrossVolume,
    Unsupported,
    Unverified,
    ProtectedRoot,
    NoTrash,
    Link,
    StyleConflict,
    Unconfirmed,
    /// Access could not be verified for the new file or saved-byte copy.
    CopyAccess,
    /// The copy was made, but its contents or attributes could not be verified.
    CopyUnverified,
    OpenDescendant,
    ApprovalRequired,
    OpenFailed,
    RefreshFailed,
    Durability,
    Unresolved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Outcome {
    Cancelled,
    Unchanged,
    Refused(Reason),
    FailedBeforeEffect(Reason),
    Applied,
    AppliedWithWarning(Reason),
    OutcomeUnknown,
}

/// Reject normalization by Path::components (including trailing separators).
/// A platform may still refuse the name during the exclusive operation.
pub fn validate_name(name: &str) -> Result<(), Reason> {
    let path = Path::new(name);
    if name.contains('\0')
        || !matches!(path.components().next(), Some(Component::Normal(s)) if s == path.as_os_str())
    {
        return Err(Reason::InvalidName);
    }
    #[cfg(windows)]
    if invalid_windows_name(name) {
        return Err(Reason::InvalidName);
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn invalid_windows_name(name: &str) -> bool {
    if name.ends_with([' ', '.'])
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(|c| c < ' ')
    {
        return true;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

#[test]
fn windows_device_names_and_streams_are_not_leaves() {
    for name in [
        "nul.txt", "a:b", "Lpt².md", "con .csv", "COM1", "a.", "b ", "a\\b",
    ] {
        assert!(invalid_windows_name(name));
    }
    assert!(!invalid_windows_name("company.md"));
}

/// A complete snapshot must account for inactive tabs and pending work in
/// every window. These facts are independent (a dirty tab may also be busy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Impact {
    pub open: bool,
    pub dirty: bool,
    pub busy: bool,
    pub incomplete: bool,
    pub unresolved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Native,
    Client,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    None,
    Extension,
    SavedBytes,
    Trash,
}

impl<T> Operation<T> {
    /// Apply only after resolving the target, grant and full impact. A
    /// decision here cannot authorize disk access or stand in for consent.
    pub fn review(
        &self,
        _origin: Origin,
        preview: Preview,
        impact: Impact,
    ) -> Result<Review, Reason> {
        // A no-op is a terminal outcome, never an approved plan.
        match preview {
            Preview::Ready => {}
            Preview::ExtensionChange if matches!(self, Self::Rename { .. }) => {}
            _ => return Err(Reason::Stale),
        }
        if matches!(
            self,
            Self::Reveal { .. } | Self::CopyPath { .. } | Self::CopyRelativePath { .. }
        ) {
            return Ok(Review::None);
        }
        if impact.unresolved {
            return Err(Reason::Unverified);
        }
        if impact.busy {
            return Err(Reason::Busy);
        }
        match self {
            Self::Trash { .. } if impact.dirty => Err(Reason::Dirty),
            Self::Trash { .. } | Self::Duplicate { .. } if impact.incomplete => {
                Err(Reason::Incomplete)
            }
            Self::Trash { .. } => Ok(Review::Trash),
            Self::Rename { .. } if preview == Preview::ExtensionChange => Ok(Review::Extension),
            Self::Duplicate { .. } if impact.dirty => Ok(Review::SavedBytes),
            Self::NewFile { .. }
            | Self::NewFolder { .. }
            | Self::Rename { .. }
            | Self::Move { .. }
            | Self::Duplicate { .. }
            | Self::Reveal { .. }
            | Self::CopyPath { .. }
            | Self::CopyRelativePath { .. } => Ok(Review::None),
        }
    }
}

/// Identifies exactly one host-held review. This ID carries no authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlanId(u64);

/// At most one outstanding decision per coordinator. The host retains the
/// exact operation, pinned objects and authority in T. A replacement review
/// cannot be answered by an old dialog, even from a different coordinator.
pub struct ReviewSlot<T> {
    pending: Option<(PlanId, T, bool)>,
}

impl<T> Default for ReviewSlot<T> {
    fn default() -> Self {
        Self { pending: None }
    }
}

impl<T> ReviewSlot<T> {
    pub fn prepare(&mut self, plan: T, review: Review) -> Result<PlanId, Reason> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.pending.is_some() {
            return Err(Reason::Busy);
        }
        let id = PlanId(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| Reason::Busy)?,
        );
        self.pending = Some((id, plan, review == Review::None));
        Ok(id)
    }

    /// The trusted native decision handler owns this slot, never a client.
    pub fn approve(&mut self, id: PlanId) -> Result<(), Reason> {
        let (_, _, approved) = self
            .pending
            .as_mut()
            .filter(|p| p.0 == id)
            .ok_or(Reason::Stale)?;
        if *approved {
            return Err(Reason::Stale);
        }
        *approved = true;
        Ok(())
    }

    /// Return the evidence for disposal on a worker.
    pub fn cancel(&mut self, id: PlanId) -> Option<T> {
        self.pending.as_ref().filter(|p| p.0 == id)?;
        self.pending.take().map(|p| p.1)
    }

    /// Consume on the worker under the host reservation. Even a failed
    /// recheck requires a new plan. Never retry a disputed effect.
    pub fn consume(
        &mut self,
        id: PlanId,
        recheck: impl FnOnce(&T) -> Result<(), Reason>,
    ) -> Result<T, Reason> {
        let (_, _, approved) = self
            .pending
            .as_ref()
            .filter(|p| p.0 == id)
            .ok_or(Reason::Stale)?;
        if !approved {
            return Err(Reason::ApprovalRequired);
        }
        let plan = self.cancel(id).ok_or(Reason::Stale)?;
        recheck(&plan)?;
        Ok(plan)
    }
}

/// Deterministic host for testing the client boundary without platform effects.
#[cfg(feature = "test-support")]
#[derive(Default)]
pub struct ReviewHost {
    slot: ReviewSlot<u64>,
    generation: u64,
    calls: usize,
    effects: usize,
}

#[cfg(feature = "test-support")]
impl ReviewHost {
    pub fn prepare(&mut self, review: Review) -> Result<PlanId, Reason> {
        self.slot.prepare(self.generation, review)
    }
    pub fn approve(&mut self, id: PlanId) -> Result<(), Reason> {
        self.slot.approve(id)
    }
    pub fn expire_approval(&mut self, id: PlanId) {
        let _ = self.slot.cancel(id);
    }
    pub fn change_impact(&mut self) {
        self.generation += 1;
    }
    /// Dispatch entries, including calls that fail before any effect.
    pub fn calls(&self) -> usize {
        self.calls
    }
    pub fn effects(&self) -> usize {
        self.effects
    }
    pub fn commit(&mut self, id: PlanId, result: Outcome) -> Outcome {
        let current = self.generation;
        if let Err(reason) = self.slot.consume(id, |generation| {
            if *generation == current {
                Ok(())
            } else {
                Err(Reason::Stale)
            }
        }) {
            return Outcome::Refused(reason);
        }
        self.calls += 1;
        if matches!(
            result,
            Outcome::Applied | Outcome::AppliedWithWarning(_) | Outcome::OutcomeUnknown
        ) {
            self.effects += 1;
        }
        result
    }
}

/// Private to the native host. A client gets only the authorized outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AffectedTab {
    pub id: crate::OpenId,
    pub label: String,
    /// Short disambiguating location below the reviewed item.
    pub location: String,
    pub other_window: bool,
    pub state: Impact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockedId(u64);

/// Blocked lists can route Show or Save but have no approval token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImpactId {
    Blocked(BlockedId),
    Review(PlanId),
}

#[derive(Clone, Debug)]
pub struct ImpactList {
    id: ImpactId,
    items: std::sync::Arc<[AffectedTab]>,
    reason: Option<Reason>,
}

impl ImpactList {
    pub fn id(&self) -> ImpactId {
        self.id
    }
    pub fn items(&self) -> &[AffectedTab] {
        &self.items
    }
    pub fn reason(&self) -> Option<Reason> {
        self.reason
    }
}

/// The generation covers bindings, edits, decisions and pending work in all
/// windows. The host must capture it under the same reservation as the rows.
#[derive(Debug, PartialEq, Eq)]
pub struct TrashImpact {
    generation: u64,
    items: std::sync::Arc<[AffectedTab]>,
    state: Impact,
}

impl TrashImpact {
    /// Include non-tab blockers (e.g. a pending open) in additional.
    pub fn new(generation: u64, items: Vec<AffectedTab>, additional: Impact) -> Self {
        let mut state = additional;
        // An open item without an identified row cannot be detached.
        state.unresolved |= additional.open;
        let mut ids = std::collections::HashSet::new();
        for row in &items {
            state.open = true;
            state.dirty |= row.state.dirty;
            state.busy |= row.state.busy;
            state.incomplete |= row.state.incomplete;
            state.unresolved |= row.state.unresolved || !ids.insert(row.id);
        }
        Self {
            generation,
            items: items.into(),
            state,
        }
    }
}

/// A host-owned Trash decision. The exact plan T includes the pinned source,
/// authority and window reservation. No client can confirm by supplying a flag.
pub struct TrashDecision<T> {
    impact: TrashImpact,
    slot: ReviewSlot<T>,
    id: ImpactId,
    refusal: Option<Reason>,
}

impl<T> TrashDecision<T> {
    pub fn prepare(plan: T, impact: TrashImpact, origin: Origin) -> Result<Self, Reason> {
        let mut slot = ReviewSlot::default();
        let review = Operation::Trash { entry: () }.review(origin, Preview::Ready, impact.state);
        let (id, refusal) = match review {
            Ok(Review::Trash) => (ImpactId::Review(slot.prepare(plan, Review::Trash)?), None),
            other => {
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(1);
                let serial = NEXT
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                    .map_err(|_| Reason::Busy)?;
                let reason = other.err().unwrap_or(Reason::Unverified);
                (ImpactId::Blocked(BlockedId(serial)), Some(reason))
            }
        };
        Ok(Self {
            impact,
            slot,
            id,
            refusal,
        })
    }

    pub fn list(&self) -> ImpactList {
        ImpactList {
            id: self.id,
            items: self.impact.items.clone(),
            reason: self.refusal,
        }
    }

    pub fn needs_confirmation(&self) -> bool {
        matches!(self.id, ImpactId::Review(_))
    }

    /// Check the current host decision before routing a row action. A dialog
    /// clone alone never authorizes selecting or saving an open item.
    pub fn resolve(
        &self,
        id: ImpactId,
        tab: crate::OpenId,
        current: &TrashImpact,
    ) -> Result<&AffectedTab, Reason> {
        if self.id != id || current != &self.impact {
            return Err(Reason::Stale);
        }
        self.impact
            .items
            .iter()
            .find(|row| row.id == tab)
            .ok_or(Reason::Stale)
    }

    pub fn approve(&mut self, id: PlanId, current: &TrashImpact) -> Result<(), Reason> {
        if current != &self.impact {
            return Err(Reason::Stale);
        }
        self.slot.approve(id)
    }

    /// Consume once on the worker. Recheck grant and pins while the same
    /// reservation still protects the complete impact snapshot.
    pub fn consume(
        mut self,
        id: PlanId,
        current: &TrashImpact,
        recheck: impl FnOnce(&T) -> Result<(), Reason>,
    ) -> Result<T, Reason> {
        if let Some(reason) = self.refusal {
            return Err(reason);
        }
        if current != &self.impact {
            return Err(Reason::Stale);
        }
        self.slot.consume(id, recheck)
    }
}

/// A worker request cloned from an actual row. The listed spelling is not
/// proof of identity. Capture the pin before presenting a fresh review.
#[derive(Clone)]
pub struct MoveRequest {
    entry: std::sync::Arc<super::Folder>,
    leaf: std::ffi::OsString,
    kind: super::EntryKind,
    destination: super::ListedFolder,
    name: std::ffi::OsString,
}

impl MoveRequest {
    pub fn rename(entry: &super::ListedEntry, name: &str) -> Result<Self, Reason> {
        validate_name(name)?;
        if entry.name().to_str().is_none() {
            return Err(Reason::InvalidName);
        }
        Self::new(
            entry,
            super::ListedFolder(entry.folder.clone()),
            name.into(),
        )
    }

    pub fn move_to(
        entry: &super::ListedEntry,
        destination: super::ListedFolder,
    ) -> Result<Self, Reason> {
        Self::new(entry, destination, entry.name().to_owned())
    }

    fn new(
        entry: &super::ListedEntry,
        destination: super::ListedFolder,
        name: std::ffi::OsString,
    ) -> Result<Self, Reason> {
        if !std::sync::Arc::ptr_eq(&entry.folder.root.0, &destination.0.root.0) {
            return Err(Reason::Denied);
        }
        if !super::is_child_name(entry.name()) {
            return Err(Reason::InvalidName);
        }
        match entry.kind() {
            super::EntryKind::Link => return Err(Reason::Link),
            super::EntryKind::Unavailable => return Err(Reason::Unsupported),
            _ => {}
        }
        Ok(Self {
            entry: entry.folder.clone(),
            leaf: entry.name().to_owned(),
            kind: entry.kind(),
            destination,
            name,
        })
    }

    /// May block. Only after authorizing both parents within this picked root.
    /// No filesystem change. Do not recapture this evidence after approval.
    pub fn pin(self) -> Result<MoveEvidence, Reason> {
        let root = match &self.entry.root.0.source {
            super::RootSource::Native(root) => root.pin().map_err(storage_reason)?,
            #[cfg(feature = "test-support")]
            super::RootSource::Fixture(_) => return Err(Reason::Unsupported),
        };
        let parent = super::relative(&self.entry.names()).ok_or(Reason::InvalidName)?;
        let target = super::relative(&self.destination.components()).ok_or(Reason::InvalidName)?;
        if parent == target && self.name == self.leaf {
            return Err(Reason::Stale);
        }
        if self.kind == super::EntryKind::Folder && target.starts_with(parent.join(&self.leaf)) {
            return Err(Reason::Cycle);
        }
        let kind = match self.kind {
            super::EntryKind::File => super::Kind::File,
            super::EntryKind::Folder => super::Kind::Directory,
            _ => return Err(Reason::Unsupported),
        };
        let source = root
            .directory(&parent)
            .and_then(|dir| dir.source(&self.leaf, kind))
            .map_err(storage_reason)?;
        let destination = root.directory(&target).map_err(storage_reason)?;
        Ok(MoveEvidence {
            source,
            destination,
            name: self.name,
        })
    }
}

/// One held source and destination, never a grant or an approval. Keep this
/// inside the host plan and release on a worker even when cancelled.
pub struct MoveEvidence {
    pub(crate) source: pell_storage::listing::SourcePin,
    pub(crate) destination: pell_storage::listing::DirectoryPin,
    pub(crate) name: std::ffi::OsString,
}

impl MoveEvidence {
    pub fn name(&self) -> &std::ffi::OsStr {
        &self.name
    }

    pub fn revalidate(&self) -> Result<(), Reason> {
        self.destination
            .revalidate()
            .and_then(|()| self.source.revalidate())
            .map_err(storage_reason)
    }
}

pub(crate) fn storage_reason(error: std::io::Error) -> Reason {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::AlreadyExists => Reason::Exists,
        ErrorKind::PermissionDenied => Reason::Denied,
        ErrorKind::NotFound | ErrorKind::NotADirectory => Reason::Stale,
        ErrorKind::CrossesDevices => Reason::CrossVolume,
        ErrorKind::Unsupported => Reason::Unsupported,
        _ => Reason::Unverified,
    }
}
