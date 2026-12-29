//! Portable table panel. Only worker jobs own disk access. A presented choice
//! binds both the opaque file identity and the revision it was offered for.
pub use crate::en::styles as labels;
use crate::table_style::{Preset, Style, TileGroup};
use crate::{
    operations::OpenId,
    surface::Builtin,
    window::{Screen, WindowSessions},
};
use pell_actions::styles::{Change, Choice, DefaultScope, Key, Library, Scope, Value};
pub use pell_actions::styles::{Error, Reference, Revision, StyleId};
use sha2::{Digest, Sha256};
use std::path::Path;
mod layers;
pub use layers::*;
#[cfg(test)]
mod tests;

/// Clip the grid at the moving top of the sheet or the window bottom,
/// whichever comes first.
pub fn sheet_layout(height: f32, travel: f32) -> (f32, f32, f32) {
    let sheet = (height * 0.54).round();
    let reserved = sheet + 16.;
    let bottom = 8. - reserved * (1. - travel);
    (sheet, bottom, (height - bottom - sheet).min(height).max(1.))
}

/// Reverse along the same curve from the last frame actually shown.
pub fn stage_phase(elapsed: f32, reduced: bool, reverse_from: Option<f32>) -> f32 {
    let step = elapsed / if reduced { 0.16 } else { 0.44 };
    reverse_from.map_or(step.min(1.), |start| (start - step).max(0.))
}

/// Prefer the space below the button, then the larger side. Keep an
/// incomplete row visible when the list would otherwise end on a boundary.
pub fn font_popup_height(above: f32, below: f32, weights: bool) -> f32 {
    let head = if weights { 80. } else { 44. };
    let room = above.max(below).clamp(head + 64., 360.);
    let tail = (room - head) % 32.;
    if tail < 12. && room >= head + 72. {
        room - tail - 8.
    } else {
        room
    }
}

/// Use the measured list height, since the panel and window can grow
/// while the list loses space on its chosen side of the button.
pub fn font_reveal(previous: f32, current: f32, focused: Option<usize>) -> Option<usize> {
    focused.filter(|_| current < previous)
}

fn key(name: &str) -> Key {
    Key::new(name).expect("static style identifier")
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target(pell_actions::styles::Target);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NameTaken,
    Invalid,
    Stale,
    Unavailable,
    Spacing,
    Reopen,
}

impl Failure {
    pub fn publication(error: &Error) -> Self {
        match error {
            Error::NameTaken => Self::NameTaken,
            Error::Invalid => Self::Invalid,
            Error::Stale => Self::Stale,
            _ => Self::Unavailable,
        }
    }

    pub fn validation(self) -> bool {
        matches!(self, Self::NameTaken | Self::Invalid)
    }

    pub fn reload_available(self, question: bool) -> bool {
        !question && !self.validation() && self != Self::Reopen
    }
}

/// Keep one failure per opaque file without retaining paths or submitted values.
#[derive(Default)]
pub struct PendingFailures {
    messages: std::collections::VecDeque<(Target, Failure)>,
}

impl PendingFailures {
    const LIMIT: usize = 16;

    pub fn record(&mut self, target: Target, failure: Failure) {
        if self.needs_reload(&target) {
            return;
        }
        self.messages.retain(|(file, _)| file != &target);
        if self.messages.len() == Self::LIMIT {
            // Ordinary late failures must not evict the window's recovery.
            let oldest = self
                .messages
                .iter()
                .position(|(_, f)| *f != Failure::Reopen);
            match oldest {
                Some(index) => {
                    self.messages.remove(index);
                }
                None if failure == Failure::Reopen => {
                    self.messages.pop_front();
                }
                None => return,
            }
        }
        self.messages.push_back((target, failure));
    }

    /// The window announced this failure. Leave the recovery pending through
    /// dismissal and failed reads, without replaying it as a panel alert.
    pub fn needs_reload(&self, target: &Target) -> bool {
        self.messages
            .iter()
            .any(|(file, failure)| file == target && *failure == Failure::Reopen)
    }

    pub fn finish_reload(&mut self, target: &Target, success: bool) -> bool {
        if !success || !self.needs_reload(target) {
            return false;
        }
        self.messages.retain(|(file, _)| file != target);
        true
    }

    pub fn take(&mut self, target: &Target) -> Option<Failure> {
        let index = self
            .messages
            .iter()
            .position(|(file, failure)| file == target && *failure != Failure::Reopen)?;
        self.messages.remove(index).map(|(_, failure)| failure)
    }
}

impl Target {
    /// The saved descriptor owns defaults even when detection chose an
    /// alternate separator. Unknown formats and examples have no file scope.
    pub fn mounted(screen: &Screen) -> Option<Self> {
        let shown = match screen {
            Screen::Example(editor) => editor.shown(),
            Screen::Inspection(reader) => reader.shown(),
        }?;
        Self::file(screen.details()?.path()?, shown.recognized?)
    }

    /// Save As can change the registered format without replacing the pane.
    /// Check each mount, even when returning to a tab with no previous owner.
    /// The flag requests one repaint only if an old appearance was removed.
    pub fn reconcile(sessions: &mut WindowSessions) -> (Option<Self>, bool) {
        let target = sessions.active().and_then(Self::mounted);
        if target.is_none()
            && let Some(mut grid) = sessions.active_table_mut()
        {
            let plain = Preset::Plain.style();
            if grid.style() != &plain {
                grid.set_style(plain);
                return (None, true);
            }
        }
        (target, false)
    }

    fn file(path: &Path, registered: Builtin) -> Option<Self> {
        if !path.is_absolute() {
            return None;
        }
        let Builtin::Delimited(entry) = registered else {
            return None;
        };
        let kind = entry.format.id;
        let mut hash = Sha256::new();
        hash.update(b"pell/table/v1\0");
        hash.update(kind.as_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            hash.update(path.as_os_str().as_bytes());
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            for word in path.as_os_str().encode_wide() {
                hash.update(word.to_le_bytes());
            }
        }
        #[cfg(not(any(unix, windows)))]
        hash.update(path.to_str()?.as_bytes());
        let file = u128::from_be_bytes(hash.finalize()[..16].try_into().expect("128 bits"));
        Some(Self(pell_actions::styles::Target {
            family: key("tables"),
            kind: Key::new(kind).ok()?,
            file,
            fallback: key(Preset::Plain.metadata().key),
        }))
    }
    pub fn kind(&self) -> &str {
        match self.0.kind.as_str() {
            "csv" => labels::CSV,
            "tsv" => labels::TSV,
            id => id,
        }
    }
}

fn preset(k: &Key) -> Result<Preset, Error> {
    Preset::ALL
        .into_iter()
        .find(|p| p.metadata().key == k.as_str())
        .ok_or(Error::UnknownStyle)
}
fn decode(value: &Value) -> Result<Style, Error> {
    if value.version() != 1 {
        return Err(Error::Invalid);
    }
    Style::decode(value.bytes()).map_err(|_| Error::Invalid)
}
fn encode(style: &Style) -> Result<Value, Error> {
    Value::new(1, &style.encode().map_err(|_| Error::Invalid)?)
}
fn builtin(reference: &Reference) -> Result<Option<Value>, Error> {
    match reference {
        Reference::BuiltIn(k) => Ok(Some(encode(&preset(k)?.style())?)),
        Reference::Custom(_) => Ok(None),
    }
}

pub struct Book(Library, Option<Target>);
#[derive(Clone)]
pub struct Panel {
    pub target: Target,
    pub revision: Revision,
    pub original: Style,
    pub style: Style,
    pub name: String,
    pub edited: bool,
    pub base: Option<Reference>,
    pub can_undo: bool,
    pub undo_spacing: Option<bool>,
    pub scope: Level,
    pub tiles: Vec<Tile>,
    pub more: bool,
}
#[derive(Clone)]
pub struct Tile {
    pub group: TileGroup,
    pub id: TileId,
    pub name: String,
    pub style: Style,
    pub selected: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    File,
    Type,
    All,
    Plain,
}
#[derive(Clone)]
pub enum Intent {
    Pick(Reference),
    Edit(Box<Style>, Option<Revision>),
    Reset,
    Inherit,
    Save(String),
    Duplicate(Reference, String),
    Rename(StyleId, String),
    Update,
    Delete(StyleId),
    Type,
    All,
    Undo,
}

/// One slot shared by the panel and its detached publication task on the
/// application thread. Dropping the panel does not cancel an accepted pick.
#[derive(Clone, Default)]
pub struct PendingPicks(std::rc::Rc<std::cell::Cell<Option<Reference>>>);

impl PendingPicks {
    fn replace(&self, reference: Reference) {
        self.0.set(Some(reference));
    }

    /// A failed revision ends the chain, including choices already queued.
    pub fn next_after(&self, result: &Result<(), Error>) -> Option<Reference> {
        self.take().filter(|_| result.is_ok())
    }

    fn take(&self) -> Option<Reference> {
        self.0.take()
    }
}

/// A submitted write owns a whole sequence of coalesced picks. A later
/// visit can see the saved result, but cannot extend the sequence or undo it.
pub struct Publication {
    owner: (OpenId, Target),
    session: usize,
    close: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved,
    Close,
    Panel,
    Notice,
    Remember,
}

impl Publication {
    pub fn start(owner: (OpenId, Target), session: usize) -> Self {
        Self {
            owner,
            session,
            close: false,
        }
    }

    pub fn defer_close(&mut self) {
        self.close = true;
    }

    pub fn finish(
        self,
        book: &mut Book,
        mounted: Option<&(OpenId, Target)>,
        session: usize,
        panel_open: bool,
        success: bool,
    ) -> (bool, Outcome) {
        let current = mounted == Some(&self.owner) && self.session == session;
        if !current {
            book.end_session();
        }
        let outcome = if success {
            if self.close {
                Outcome::Close
            } else {
                Outcome::Saved
            }
        } else if panel_open && mounted.is_some_and(|(_, file)| file == &self.owner.1) {
            Outcome::Panel
        } else if self.close {
            Outcome::Notice
        } else {
            Outcome::Remember
        };
        (current, outcome)
    }
}

pub enum Offer {
    Ignore,
    Queued,
    Start(Option<PendingPicks>),
}

impl Panel {
    pub fn offer(&self, intent: &Intent, busy: bool, picks: Option<&PendingPicks>) -> Offer {
        if let Intent::Pick(reference) = intent {
            if (busy || self.scope != Level::File)
                && !self.edited
                && self.base.as_ref() == Some(reference)
            {
                return Offer::Ignore;
            }
            if !busy {
                return Offer::Start(Some(PendingPicks::default()));
            }
            if let Some(picks) = picks {
                picks.replace(reference.clone());
                return Offer::Queued;
            }
        }
        if busy {
            Offer::Ignore
        } else {
            Offer::Start(None)
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum TileId {
    Edited,
    Style(Reference),
}

impl TileId {
    pub fn reference(&self) -> Option<&Reference> {
        match self {
            Self::Edited => None,
            Self::Style(reference) => Some(reference),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileCommand {
    Edit,
    Rename,
    Duplicate,
    Delete,
    Save,
    New,
    Discard,
}

pub enum TileAction {
    Edit(Option<Reference>),
    Rename(StyleId, String),
    Name,
    Apply(Intent),
}

impl Panel {
    pub fn tile_commands(&self, id: &TileId) -> &'static [TileCommand] {
        use TileCommand::*;
        if !self.tiles.iter().any(|tile| &tile.id == id) {
            return &[];
        }
        match id {
            TileId::Style(Reference::BuiltIn(_)) => &[Edit, Duplicate],
            TileId::Style(Reference::Custom(_)) => &[Edit, Rename, Duplicate, Delete],
            TileId::Edited if matches!(self.base, Some(Reference::Custom(_))) => {
                &[Edit, Save, New, Discard]
            }
            TileId::Edited => &[Edit, New, Discard],
        }
    }

    /// Recheck the live page before binding an intent. Book::apply also
    /// checks the submitted panel revision before any library change.
    pub fn tile_action(&self, id: &TileId, command: TileCommand) -> Option<TileAction> {
        use TileCommand::*;
        if !self.tile_commands(id).contains(&command) {
            return None;
        }
        let tile = self.tiles.iter().find(|tile| &tile.id == id)?;
        Some(match (command, id.reference()) {
            (Edit, reference) => TileAction::Edit(reference.cloned()),
            (Rename, Some(Reference::Custom(id))) => TileAction::Rename(*id, tile.name.clone()),
            (Delete, Some(Reference::Custom(id))) => TileAction::Apply(Intent::Delete(*id)),
            (Duplicate, Some(r)) => {
                TileAction::Apply(Intent::Duplicate(r.clone(), tile.name.clone()))
            }
            (Save, _) => TileAction::Apply(Intent::Update),
            (New, _) => TileAction::Name,
            (Discard, _) => TileAction::Apply(Intent::Reset),
            _ => return None,
        })
    }
}

impl Tile {
    fn edited(style: &Style) -> Self {
        Self {
            group: TileGroup::Yours,
            id: TileId::Edited,
            name: labels::EDITED.into(),
            style: style.clone(),
            selected: true,
        }
    }
}

impl Panel {
    /// Project only values already available in the panel. The checked write
    /// keeps the original panel and remains authoritative for scope and undo.
    pub fn preview_change(&mut self, intent: &Intent) {
        match intent {
            Intent::Pick(reference) => {
                let Some(tile) = self
                    .tiles
                    .iter()
                    .find(|t| t.id.reference() == Some(reference))
                else {
                    return;
                };
                self.style = tile.style.clone();
                self.original = self.style.clone();
                self.name = tile.name.clone();
                self.base = Some(reference.clone());
                self.edited = false;
            }
            Intent::Edit(style, _) => {
                self.style = (**style).clone();
                self.edited = self.style != self.original;
            }
            Intent::Reset => {
                self.style = self.original.clone();
                self.edited = false;
            }
            _ => return,
        }
        self.tiles.retain(|t| t.id != TileId::Edited);
        if self.edited {
            self.tiles.insert(0, Tile::edited(&self.style));
        } else if self.base.is_none() {
            self.base = Some(Reference::BuiltIn(self.target.0.fallback.clone()));
            self.name = Preset::Plain.name().into();
        }
        for tile in &mut self.tiles {
            tile.selected = if self.edited {
                tile.id == TileId::Edited
            } else {
                tile.id.reference() == self.base.as_ref()
            };
        }
    }
}

pub const PAGE: usize = 12;
impl Book {
    pub fn load(root: &Path) -> Result<Self, Error> {
        Library::load_private(root).map(|library| Self(library, None))
    }

    pub fn end_session(&mut self) {
        self.0.end_session();
        self.1 = None;
    }

    fn bind(&mut self, panel: &Panel, undo: bool) -> Result<(), Error> {
        if panel.revision != self.0.revision() || (undo && !panel.can_undo) {
            return Err(Error::Stale);
        }
        if self.1.as_ref() != Some(&panel.target) {
            if undo {
                return Err(Error::Stale);
            }
            if self.1.is_some() {
                self.end_session();
            }
            self.1 = Some(panel.target.clone());
        }
        Ok(())
    }

    pub fn spacing(
        &mut self,
        panel: &Panel,
        before: bool,
        after: bool,
        undo: bool,
    ) -> Result<(), Error> {
        if undo && panel.undo_spacing != Some(after) {
            return Err(Error::Invalid);
        }
        self.bind(panel, undo)?;
        if undo || before != after {
            self.0.switched(before, undo)?;
        }
        Ok(())
    }
    fn resolve(&self, target: &Target, r: &Reference) -> Result<(String, Style), Error> {
        match r {
            Reference::BuiltIn(k) => {
                let p = preset(k)?;
                Ok((p.name().into(), p.style()))
            }
            Reference::Custom(id) => {
                let (name, value) = self
                    .0
                    .style(&target.0.family, *id)
                    .ok_or(Error::UnknownStyle)?;
                Ok((name.into(), decode(value)?))
            }
        }
    }
    pub fn selected_page(&self, target: &Target) -> usize {
        let Choice::Use(Reference::Custom(id)) = self.0.effective(&target.0).choice else {
            return 0;
        };
        self.0
            .styles(&target.0.family)
            .position(|(key, _, _)| key == id)
            .unwrap_or_default()
            / PAGE
    }
    pub fn saved_tile(&self, target: &Target, name: &str) -> Option<(TileId, usize)> {
        self.0
            .styles(&target.0.family)
            .enumerate()
            .find(|(_, (_, n, _))| *n == name)
            .map(|(index, (id, _, _))| (TileId::Style(Reference::Custom(id)), index / PAGE))
    }
    pub fn duplicate_name(&self, target: &Target, source: &str) -> String {
        let names: std::collections::HashSet<_> = self
            .0
            .styles(&target.0.family)
            .map(|(_, n, _)| n.to_lowercase())
            .collect();
        let base = source
            .rsplit_once(' ')
            .filter(|(_, end)| !end.is_empty() && end.bytes().all(|c| c.is_ascii_digit()))
            .map_or(source, |(name, _)| name);
        for n in 2.. {
            let suffix = format!(" {n}");
            let candidate = format!(
                "{}{}",
                base.chars()
                    .take(24 - suffix.len())
                    .collect::<String>()
                    .trim_end(),
                suffix
            );
            if !names.contains(&candidate.to_lowercase()) {
                return candidate;
            }
        }
        unreachable!()
    }
    pub fn panel(&self, target: Target, page: usize) -> Result<Panel, Error> {
        let current = self.0.effective(&target.0);
        let scope = match current.scope {
            None => Level::Plain,
            Some(Scope::All) => Level::All,
            Some(Scope::Type(_)) => Level::Type,
            Some(Scope::File(_)) => Level::File,
        };
        let (base, edited) = match current.choice {
            Choice::Use(r) => (Some(r), None),
            Choice::Edited { base, value } => (base, Some(decode(&value)?)),
        };
        let (name, original) = match &base {
            Some(r) => self.resolve(&target, r)?,
            None => (labels::CUSTOM.into(), Preset::Plain.style()),
        };
        let mut tiles = Vec::new();
        if let Some(style) = &edited {
            tiles.push(Tile::edited(style));
        }
        let mut add = |group, r| {
            let (name, style) = self.resolve(&target, &r)?;
            tiles.push(Tile {
                group,
                selected: edited.is_none() && base.as_ref() == Some(&r),
                id: TileId::Style(r),
                name,
                style,
            });
            Ok::<_, Error>(())
        };
        let more = {
            let mut saved = self
                .0
                .styles(&target.0.family)
                .skip(page.saturating_mul(PAGE));
            for (id, _, _) in saved.by_ref().take(PAGE) {
                add(TileGroup::Yours, Reference::Custom(id))?;
            }
            saved.next().is_some()
        };
        for preset in Preset::panel_order() {
            let metadata = preset.metadata();
            add(metadata.group, Reference::BuiltIn(key(metadata.key)))?;
        }
        let current_session = self.1.as_ref() == Some(&target);
        Ok(Panel {
            target,
            revision: self.0.revision(),
            style: edited.clone().unwrap_or_else(|| original.clone()),
            original,
            name,
            edited: edited.is_some(),
            base,
            can_undo: current_session && self.0.can_undo(),
            undo_spacing: self.0.pending_switch().filter(|_| current_session),
            scope,
            tiles,
            more,
        })
    }
    pub fn apply(&mut self, panel: &Panel, intent: Intent) -> Result<(), Error> {
        self.bind(panel, matches!(intent, Intent::Undo))?;
        let t = &panel.target.0;
        let name = |s: String| {
            let trimmed = s.trim();
            if trimmed.chars().count() > 24 || trimmed.is_empty() {
                return Err(Error::Invalid);
            }
            if Preset::ALL
                .iter()
                .any(|p| p.name().eq_ignore_ascii_case(trimmed))
            {
                return Err(Error::NameTaken);
            }
            Ok(trimmed.to_owned())
        };
        let scope = || match panel.scope {
            Level::File => Scope::File(t.file),
            Level::Type => Scope::Type(t.kind.clone()),
            Level::All => Scope::All,
            Level::Plain => Scope::File(t.file),
        };
        let change = match intent {
            Intent::Pick(r) => {
                self.resolve(&panel.target, &r)?;
                if !panel.edited && panel.base.as_ref() == Some(&r) && panel.scope != Level::File {
                    return Ok(());
                }
                Change::Pick(r)
            }
            Intent::Edit(style, _) if *style == panel.style => return Ok(()),
            Intent::Edit(style, run) => Change::Edit {
                value: encode(&style)?,
                builtin: match &panel.base {
                    Some(reference) => builtin(reference)?,
                    None => Some(encode(&preset(&t.fallback)?.style())?),
                },
                run,
            },
            // Deleting a saved style can leave an entire default detached.
            // Discard is local even then. Only Inherit clears a shared scope.
            Intent::Reset => Change::Pick(
                panel
                    .base
                    .clone()
                    .unwrap_or_else(|| Reference::BuiltIn(t.fallback.clone())),
            ),
            Intent::Inherit => Change::Reset(scope()),
            Intent::Save(s) => Change::SaveAs { name: name(s)? },
            Intent::Duplicate(source, s) => Change::Duplicate {
                name: name(s)?,
                builtin: builtin(&source)?,
                source,
            },
            Intent::Rename(id, s) => Change::Rename(id, name(s)?),
            Intent::Update => Change::Update,
            Intent::Delete(id) => Change::Delete(id),
            Intent::Type => Change::SetDefault(DefaultScope::Type),
            Intent::All => Change::SetDefault(DefaultScope::All),
            Intent::Undo => Change::Undo,
        };
        self.0.change(self.0.revision(), t, change).map(|_| ())
    }
}
