//! Private presentation choices, independent of document and settings history.
//! Run load and changes off the input thread. A family owns its built-in keys,
//! default, and the meaning and validation of versioned full appearances.
//! Supply only opaque file identities and presentation data, never paths or text.

mod codec;

/// An opaque library revision, also usable as the start of an edit run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Revision(crate::OpenId);
use pell_storage::save;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::TryLockError,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const MAX_BYTES: usize = crate::EDITABLE_LIMIT;
pub const MAX_VALUE_BYTES: usize = 8192;
const UNDO_LIMIT: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    TooLarge,
    NameTaken,
    UnknownStyle,
    Stale,
    Busy,
    Unavailable(ErrorKind),
}

/// Stable family, type or preset token, independent of its localized label.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(String);

impl Key {
    pub fn new(key: &str) -> Result<Self, Error> {
        if key.is_empty()
            || key.len() > 64
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Error::Invalid);
        }
        Ok(Self(key.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Value {
    version: u32,
    bytes: Arc<[u8]>,
}

impl Value {
    pub fn new(version: u32, bytes: &[u8]) -> Result<Self, Error> {
        if version == 0 || bytes.is_empty() {
            return Err(Error::Invalid);
        }
        if bytes.len() > MAX_VALUE_BYTES {
            return Err(Error::TooLarge);
        }
        Ok(Self {
            version,
            bytes: bytes.into(),
        })
    }

    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StyleId(u64);

#[derive(Clone, PartialEq, Eq)]
pub enum Reference {
    BuiltIn(Key),
    Custom(StyleId),
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    All,
    Type(Key),
    File(u128),
}

/// A full edited appearance remains independent of subsequent base changes.
/// Deleting the base detaches the edit without changing its value.
#[derive(Clone, PartialEq, Eq)]
pub enum Choice {
    Use(Reference),
    Edited {
        base: Option<Reference>,
        value: Value,
    },
}

pub struct Effective {
    /// None for the family's fallback.
    pub scope: Option<Scope>,
    pub choice: Choice,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub family: Key,
    pub kind: Key,
    /// Stable, private identity supplied by the host.
    pub file: u128,
    pub fallback: Key,
}

pub enum DefaultScope {
    Type,
    All,
}

pub enum Change {
    Pick(Reference),
    /// Full file appearance. Supply the family-resolved base for built-ins.
    /// For a detached edit, supply the resolved fallback to recognize reversion.
    /// Reuse the initial revision of one continuous gesture to group successive steps.
    Edit {
        value: Value,
        builtin: Option<Value>,
        run: Option<Revision>,
    },
    SetDefault(DefaultScope),
    Reset(Scope),
    /// Name an edited appearance at its deciding scope. Use Duplicate for copies.
    SaveAs {
        name: String,
    },
    Duplicate {
        name: String,
        source: Reference,
        builtin: Option<Value>,
    },
    Rename(StyleId, String),
    /// Commit the current edit to its named base wherever used.
    Update,
    Delete(StyleId),
    Undo,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Family {
    styles: BTreeMap<StyleId, (String, Value)>,
    choices: BTreeMap<Scope, Applied>,
}

#[derive(Clone, PartialEq, Eq)]
struct Applied {
    choice: Choice,
    // Only custom file edits need their type to resume inheritance when
    // another file saves the same change, possibly after a restart.
    edit_kind: Option<Key>,
}

impl Choice {
    fn edits_custom(&self) -> bool {
        matches!(
            self,
            Self::Edited {
                base: Some(Reference::Custom(_)),
                ..
            }
        )
    }
}

impl Applied {
    fn plain(choice: Choice) -> Self {
        Self {
            choice,
            edit_kind: None,
        }
    }
}

fn validate_name(name: &str) -> Result<(), Error> {
    if name.is_empty() || name.len() > 128 || name.trim() != name || name.contains(char::is_control)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Target {
    fn fallback(&self) -> Effective {
        Effective {
            scope: None,
            choice: Choice::Use(Reference::BuiltIn(self.fallback.clone())),
        }
    }
}

impl Family {
    fn check(&self, choice: &Choice) -> Result<(), Error> {
        let id = match choice {
            Choice::Use(Reference::Custom(id))
            | Choice::Edited {
                base: Some(Reference::Custom(id)),
                ..
            } => id,
            _ => return Ok(()),
        };
        let (_, definition) = self.styles.get(id).ok_or(Error::UnknownStyle)?;
        if let Choice::Edited { value, .. } = choice
            && value == definition
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    fn check_name(&self, name: &str, except: Option<StyleId>) -> Result<(), Error> {
        validate_name(name)?;
        let folded = name.to_lowercase();
        if self
            .styles
            .iter()
            .any(|(id, (other, _))| Some(*id) != except && other.to_lowercase() == folded)
        {
            return Err(Error::NameTaken);
        }
        Ok(())
    }

    fn inherited(&self, kind: &Key) -> Option<(&Scope, &Applied)> {
        self.choices
            .get_key_value(&Scope::Type(kind.clone()))
            .or_else(|| self.choices.get_key_value(&Scope::All))
    }

    fn effective(&self, target: &Target) -> Effective {
        match self
            .choices
            .get_key_value(&Scope::File(target.file))
            .or_else(|| self.inherited(&target.kind))
        {
            Some((scope, applied)) => Effective {
                scope: Some(scope.clone()),
                choice: applied.choice.clone(),
            },
            None => target.fallback(),
        }
    }

    fn set_file(&mut self, target: &Target, choice: Choice) -> Result<(), Error> {
        self.check(&choice)?;
        let file = Scope::File(target.file);
        self.choices.remove(&file);
        if self.effective(target).choice != choice {
            let edit_kind = choice.edits_custom().then(|| target.kind.clone());
            self.choices.insert(file, Applied { choice, edit_kind });
        }
        Ok(())
    }

    fn resolve(&self, source: Reference, builtin: Option<Value>) -> Result<Value, Error> {
        match source {
            Reference::BuiltIn(_) => builtin.ok_or(Error::Invalid),
            Reference::Custom(id) => self
                .styles
                .get(&id)
                .map(|(_, v)| v.clone())
                .ok_or(Error::UnknownStyle),
        }
    }

    fn apply(
        &mut self,
        target: &Target,
        change: Change,
        last: &mut u64,
    ) -> Result<Option<StyleId>, Error> {
        let file = Scope::File(target.file);
        match change {
            Change::Pick(reference) => self.set_file(target, Choice::Use(reference))?,
            Change::Edit { value, builtin, .. } => {
                let base = match self.effective(target).choice {
                    Choice::Use(r) => Some(r),
                    Choice::Edited { base, .. } => base,
                };
                let choice = match &base {
                    None if builtin.as_ref() == Some(&value) => {
                        Choice::Use(Reference::BuiltIn(target.fallback.clone()))
                    }
                    Some(r) if self.resolve(r.clone(), builtin)? == value => Choice::Use(r.clone()),
                    _ => Choice::Edited { base, value },
                };
                self.set_file(target, choice)?;
            }
            Change::SetDefault(level) => {
                let choice = self.effective(target).choice;
                self.choices.remove(&file);
                let kind = Scope::Type(target.kind.clone());
                let scope = match level {
                    DefaultScope::Type => kind,
                    DefaultScope::All => {
                        self.choices.remove(&kind);
                        Scope::All
                    }
                };
                self.choices.insert(scope, Applied::plain(choice));
            }
            Change::Reset(scope) => {
                self.choices.remove(&scope);
            }
            Change::SaveAs { name } => {
                let Effective {
                    scope: Some(scope),
                    choice: Choice::Edited { value, .. },
                } = self.effective(target)
                else {
                    return Err(Error::Invalid);
                };
                let id = self.add(name, value, last)?;
                self.choices
                    .insert(scope, Applied::plain(Choice::Use(Reference::Custom(id))));
                return Ok(Some(id));
            }
            Change::Duplicate {
                name,
                source,
                builtin,
            } => {
                let value = self.resolve(source, builtin)?;
                return self.add(name, value, last).map(Some);
            }
            Change::Rename(id, name) => {
                self.check_name(&name, Some(id))?;
                self.styles.get_mut(&id).ok_or(Error::UnknownStyle)?.0 = name;
            }
            Change::Update => {
                let effective = self.effective(target);
                let Choice::Edited {
                    base: Some(Reference::Custom(id)),
                    value,
                } = effective.choice
                else {
                    return Err(Error::Invalid);
                };
                self.styles.get_mut(&id).ok_or(Error::UnknownStyle)?.1 = value.clone();
                let saved = Choice::Use(Reference::Custom(id));
                let mut relinked = Vec::new();
                for (scope, applied) in &mut self.choices {
                    if let Choice::Edited {
                        base: Some(Reference::Custom(base)),
                        value: edited,
                    } = &applied.choice
                        && *base == id
                        && *edited == value
                    {
                        applied.choice = saved.clone();
                        if let Some(kind) = applied.edit_kind.take() {
                            relinked.push((scope.clone(), kind));
                        }
                    }
                }
                // Compare only newly relinked files, after both levels of
                // defaults have been updated. Keep unrelated explicit picks.
                for (scope, kind) in relinked {
                    let kind = if scope == file { &target.kind } else { &kind };
                    if self.inherited(kind).is_some_and(|(_, a)| a.choice == saved) {
                        self.choices.remove(&scope);
                    }
                }
            }
            Change::Delete(id) => {
                let (_, value) = self.styles.remove(&id).ok_or(Error::UnknownStyle)?;
                for applied in self.choices.values_mut() {
                    match &mut applied.choice {
                        Choice::Use(Reference::Custom(base)) if *base == id => {
                            applied.choice = Choice::Edited {
                                base: None,
                                value: value.clone(),
                            };
                        }
                        Choice::Edited { base, .. } if *base == Some(Reference::Custom(id)) => {
                            *base = None;
                            applied.edit_kind = None;
                        }
                        _ => {}
                    }
                }
            }
            Change::Undo => unreachable!("undo uses the previous library"),
        }
        Ok(None)
    }

    fn add(&mut self, name: String, value: Value, last: &mut u64) -> Result<StyleId, Error> {
        self.check_name(&name, None)?;
        *last = last.checked_add(1).ok_or(Error::TooLarge)?;
        let id = StyleId(*last);
        self.styles.insert(id, (name, value));
        Ok(id)
    }
}

type Families = BTreeMap<Key, Family>;

enum Undo {
    Library(Families),
    // A view-only switch belongs in the same sequence but never on disk.
    Switch(bool),
}

pub struct Library {
    private: bool,
    path: PathBuf,
    disk: Option<save::Version>,
    revision: Revision,
    // Never rewind the allocator on undo, even across a restart.
    last: u64,
    families: Families,
    undo: VecDeque<Undo>,
    gesture: Option<(Target, Revision)>,
}

impl Library {
    /// Validate the host's local directory on load and before each write.
    /// A first visit does not create even the directory.
    pub fn load_private(root: &Path) -> Result<Self, Error> {
        let exists = pell_storage::styles::directory(root, false)
            .map_err(|e| Error::Unavailable(e.kind()))?;
        Self::read(root, true, exists)
    }

    /// Reserve styles and styles.lock under an existing absolute, private,
    /// local directory with reliable locks. Only absence selects defaults.
    pub fn load(root: &Path) -> Result<Self, Error> {
        Self::read(root, false, true)
    }

    fn read(root: &Path, private: bool, exists: bool) -> Result<Self, Error> {
        let path = root.join("styles");
        let disk = if !exists {
            None
        } else {
            match save::probe_within(&path, MAX_BYTES) {
                Ok(version) => Some(version),
                Err(e) if e.kind() == ErrorKind::NotFound && root.is_dir() => None,
                Err(e) => return Err(Error::Unavailable(e.kind())),
            }
        };
        let (last, families) = match &disk {
            Some(version) => codec::decode(version.text())?,
            None => (0, Families::new()),
        };
        Ok(Self {
            private,
            path,
            disk,
            revision: Revision(crate::OpenId::new()),
            last,
            families,
            undo: VecDeque::new(),
            gesture: None,
        })
    }

    pub fn is_missing(&self) -> bool {
        self.disk.is_none()
    }
    pub fn revision(&self) -> Revision {
        self.revision
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn push_undo(&mut self, entry: Undo) {
        if self.undo.len() == UNDO_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(entry);
    }

    pub fn end_session(&mut self) {
        self.undo.clear();
        self.gesture = None;
        self.revision = Revision(crate::OpenId::new());
    }

    pub fn pending_switch(&self) -> Option<bool> {
        match self.undo.back()? {
            Undo::Switch(previous) => Some(*previous),
            Undo::Library(_) => None,
        }
    }

    /// Called only after the view has confirmed the requested switch.
    pub fn switched(&mut self, previous: bool, undo: bool) -> Result<(), Error> {
        if undo {
            self.pending_switch().ok_or(Error::Invalid)?;
            self.undo.pop_back();
        } else {
            self.push_undo(Undo::Switch(previous));
        }
        self.gesture = None;
        self.revision = Revision(crate::OpenId::new());
        Ok(())
    }

    pub fn styles(&self, family: &Key) -> impl Iterator<Item = (StyleId, &str, &Value)> {
        self.families.get(family).into_iter().flat_map(|f| {
            f.styles
                .iter()
                .map(|(id, (name, value))| (*id, name.as_str(), value))
        })
    }

    pub fn style(&self, family: &Key, id: StyleId) -> Option<(&str, &Value)> {
        self.families
            .get(family)?
            .styles
            .get(&id)
            .map(|(name, value)| (name.as_str(), value))
    }

    pub fn choice(&self, family: &Key, scope: &Scope) -> Option<&Choice> {
        Some(&self.families.get(family)?.choices.get(scope)?.choice)
    }

    pub fn effective(&self, target: &Target) -> Effective {
        self.families
            .get(&target.family)
            .map_or_else(|| target.fallback(), |f| f.effective(target))
    }

    /// Check the presented revision and publish before changing memory.
    /// Undo is library-wide, session-local and subject to the same disk checks.
    pub fn change(
        &mut self,
        expected: Revision,
        target: &Target,
        change: Change,
    ) -> Result<Option<StyleId>, Error> {
        self.change_with(expected, target, change, save::create)
    }

    fn change_with(
        &mut self,
        expected: Revision,
        target: &Target,
        change: Change,
        create: impl FnOnce(&Path, &str) -> std::io::Result<save::Version>,
    ) -> Result<Option<StyleId>, Error> {
        if expected != self.revision {
            return Err(Error::Stale);
        }
        let family = &target.family;
        let gesture = match &change {
            Change::Edit {
                run: Some(token), ..
            } => Some((target.clone(), *token)),
            _ => None,
        };
        let mut last = self.last;
        let undo = matches!(change, Change::Undo);
        let (next, created) = if undo {
            let Some(Undo::Library(old)) = self.undo.back() else {
                return Err(Error::Invalid);
            };
            (old.clone(), None)
        } else {
            let mut next = self.families.clone();
            let entry = next.entry(family.clone()).or_default();
            let created = entry.apply(target, change, &mut last)?;
            if entry.styles.is_empty() && entry.choices.is_empty() {
                next.remove(family);
            }
            (next, created)
        };
        let text = codec::encode(last, &next)?;
        if self.private {
            let root = self.path.parent().ok_or(Error::Invalid)?;
            if !pell_storage::styles::directory(root, self.disk.is_none() && !next.is_empty())
                .map_err(|e| Error::Unavailable(e.kind()))?
            {
                return if self.disk.is_none() {
                    Ok(None)
                } else {
                    Err(Error::Stale)
                };
            }
        }
        let written = match &self.disk {
            Some(version) => save::replace_settings(&self.path, version, &text),
            None if next.is_empty() => {
                return match save::probe_within(&self.path, MAX_BYTES) {
                    Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                    _ => Err(Error::Stale),
                };
            }
            None => create(&self.path, &text).map_err(TryLockError::Error),
        }
        .map_err(|error| match error {
            TryLockError::WouldBlock => Error::Busy,
            TryLockError::Error(e) => match e.kind() {
                ErrorKind::AlreadyExists | ErrorKind::NotFound => Error::Stale,
                kind => Error::Unavailable(kind),
            },
        })?;
        self.disk = Some(written);
        if next != self.families {
            let old = std::mem::replace(&mut self.families, next);
            if undo {
                self.gesture = None;
                self.undo.pop_back();
            } else if gesture.is_some() && self.gesture == gesture {
                if matches!(self.undo.back(),Some(Undo::Library(old)) if old == &self.families) {
                    self.undo.pop_back();
                    self.gesture = None;
                }
            } else {
                self.gesture = gesture;
                self.push_undo(Undo::Library(old));
            }
            self.last = last;
            self.revision = Revision(crate::OpenId::new());
        }
        Ok(created)
    }
}

#[test]
fn unsettled_styles_apply_but_unclear_writes_fail() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let mut library = Library::load(&temp.path().canonicalize()?).expect("library");
    let target = Target {
        family: Key::new("table").expect("family"),
        kind: Key::new("csv").expect("kind"),
        file: 1,
        fallback: Key::new("plain").expect("fallback"),
    };
    let picked = Reference::BuiltIn(Key::new("blue").expect("style"));
    let revision = library.revision();
    let unclear = library.change_with(revision, &target, Change::Pick(picked.clone()), |_, _| {
        Err(save::SaveError::Unclear(ErrorKind::TimedOut.into()).into())
    });
    assert!(matches!(
        unclear,
        Err(Error::Unavailable(ErrorKind::TimedOut))
    ));
    assert!(!library.can_undo());
    library
        .change_with(
            revision,
            &target,
            Change::Pick(picked.clone()),
            |path, text| {
                save::create(path, text)?;
                save::probe(path)
            },
        )
        .expect("verified style");
    assert!(!library.disk.as_ref().expect("version").is_settled());
    assert!(library.effective(&target).choice == Choice::Use(picked));
    assert!(library.can_undo());
    assert!(library.revision() != revision);
    Ok(())
}
