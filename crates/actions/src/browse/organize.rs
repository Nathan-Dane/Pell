//! Organization requests carry opaque targets, never caller-selected paths.
//! A preview describes loaded state only. It grants no authority to commit.
use std::path::{Component, Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination<T> {
    /// The picked authority ceiling.
    Root,
    /// The folder currently being browsed, possibly below the root.
    Current,
    Entry(T),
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
        origin: Origin,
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
            Self::Trash { .. } if impact.incomplete => Err(Reason::Incomplete),
            Self::Trash { .. } if impact.open || origin == Origin::Client => Ok(Review::Trash),
            Self::Rename { .. } if preview == Preview::ExtensionChange => Ok(Review::Extension),
            Self::Duplicate { .. } if impact.dirty => Ok(Review::SavedBytes),
            _ => Ok(Review::None),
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
        if matches!(
            result,
            Outcome::Applied | Outcome::AppliedWithWarning(_) | Outcome::OutcomeUnknown
        ) {
            self.effects += 1;
        }
        result
    }
}
