//! Folders below one browsed location. Only expanded folders cost anything
//! here: rows are described by runs of entries, never one by one.
use super::{
    listing::{Item, Listing},
    work::{Garbage, Load, LoadReply, LoadSource, Step, Ticket},
};
use crate::presentation::sidebar::{EntryKind, FolderState, RowKey, Spot};
use pell_actions::browse::{BrowseRoot, ListedFile};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    mem,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) struct Tree {
    root: BrowseRoot,
    /// The picked location. It groups the storage work that can block together.
    pub lane: Arc<Path>,
    /// Names from the root down to the browsed folder.
    names: Vec<OsString>,
    pub base: RowKey,
    folders: HashMap<RowKey, Folder>,
    layout: Layout,
    pub focus: Option<Spot>,
    pub selected: Option<Spot>,
}

/// A folder that was expanded at least once. Collapsing keeps its entries.
struct Folder {
    parent: Option<RowKey>,
    name: OsString,
    expanded: bool,
    listing: Listing,
    state: FolderState,
    request: Option<Request>,
}

struct Request {
    serial: u32,
    cancel: Arc<AtomicBool>,
}

impl Folder {
    fn new(parent: Option<RowKey>, name: OsString, serial: u32) -> Self {
        Self {
            parent,
            name,
            expanded: true,
            listing: Listing::new(serial),
            state: FolderState::Unlisted,
            request: None,
        }
    }

    fn halt(&mut self) {
        if let Some(request) = self.request.take() {
            request.cancel.store(true, Ordering::Relaxed);
            if self.state == FolderState::Loading {
                self.state = FolderState::Stopped;
            }
        }
    }
}

/// Displayed rows as runs of consecutive entries from one folder.
#[derive(Default)]
struct Layout {
    runs: Vec<Run>,
    /// Displayed folders whose contents are expanded, including the base.
    open: Vec<RowKey>,
    count: usize,
}

struct Run {
    row: usize,
    folder: RowKey,
    start: usize,
    len: usize,
    depth: u16,
}

type Children = HashMap<RowKey, Vec<(usize, RowKey)>>;

impl Layout {
    fn place(
        &mut self,
        folders: &HashMap<RowKey, Folder>,
        children: &Children,
        folder: RowKey,
        depth: u16,
    ) {
        self.open.push(folder);
        let mut start = 0;
        for &(position, child) in children.get(&folder).into_iter().flatten() {
            self.push(folder, start, position + 1, depth);
            self.place(folders, children, child, depth.saturating_add(1));
            start = position + 1;
        }
        let end = folders.get(&folder).map_or(0, |f| f.listing.len());
        self.push(folder, start, end, depth);
    }

    fn push(&mut self, folder: RowKey, start: usize, end: usize, depth: u16) {
        if start < end {
            self.runs.push(Run {
                row: self.count,
                folder,
                start,
                len: end - start,
                depth,
            });
            self.count += end - start;
        }
    }
}

/// An unfiltered row, resolved from its number.
pub(super) struct Placed {
    pub spot: Spot,
    pub index: usize,
    pub position: usize,
    pub depth: u16,
}

pub(super) enum Delivered {
    /// A reply to a cancelled or replaced request.
    Stale(LoadReply),
    /// The same, with a folder left to close. Running the load closes it.
    Closing(Load),
    More(Load),
    Settled(Garbage),
}

impl Tree {
    pub fn new(root: BrowseRoot, names: Vec<OsString>, serial: u32) -> Self {
        // No entry can carry this key, as no listing uses the same serial.
        let base = RowKey {
            listing: serial,
            entry: u32::MAX,
        };
        let mut tree = Self {
            lane: root.path().into(),
            root,
            names,
            base,
            folders: HashMap::from([(base, Folder::new(None, OsString::new(), serial))]),
            layout: Layout::default(),
            focus: None,
            selected: None,
        };
        tree.arrange_rows();
        tree
    }

    /// The same root, browsed from one of its listed folders.
    pub fn below(&self, folder: Spot, serial: u32) -> Option<Self> {
        let item = self.item(folder)?;
        if item.kind != EntryKind::Folder {
            return None;
        }
        let names = self.names_to(folder)?;
        Some(Self::new(self.root.clone(), names, serial))
    }

    pub fn root(&self) -> &BrowseRoot {
        &self.root
    }

    pub fn names(&self) -> &[OsString] {
        &self.names
    }

    pub fn count(&self) -> usize {
        self.layout.count
    }

    /// Displayed expanded folders in row order, starting with the base.
    pub fn open_folders(&self) -> &[RowKey] {
        &self.layout.open
    }

    pub fn state(&self, folder: RowKey) -> FolderState {
        self.folders
            .get(&folder)
            .map_or(FolderState::Unlisted, |f| f.state)
    }

    pub fn is_expanded(&self, folder: RowKey) -> bool {
        self.folders.get(&folder).is_some_and(|f| f.expanded)
    }

    pub fn listing(&self, folder: RowKey) -> Option<&Listing> {
        self.folders.get(&folder).map(|f| &f.listing)
    }

    /// Every loaded folder, including collapsed ones.
    pub fn listings(&self) -> HashMap<RowKey, Listing> {
        self.folders
            .iter()
            .map(|(&key, folder)| (key, folder.listing.clone()))
            .collect()
    }

    /// Whether rows matched in these listings still name current entries. An
    /// empty listing contributed no rows.
    pub fn still_lists(&self, listings: &HashMap<RowKey, Listing>) -> bool {
        listings.iter().all(|(folder, listing)| {
            listing.len() == 0
                || self
                    .listing(*folder)
                    .is_some_and(|current| current.same_observation(listing))
        })
    }

    pub fn item(&self, spot: Spot) -> Option<&Item> {
        let listing = self.listing(spot.folder)?;
        Some(listing.item(listing.index_of(spot.key)?))
    }

    pub fn at(&self, row: usize) -> Option<Placed> {
        if row >= self.layout.count {
            return None;
        }
        let run = self.layout.runs.partition_point(|run| run.row <= row);
        let run = self.layout.runs.get(run.checked_sub(1)?)?;
        let listing = self.listing(run.folder)?;
        let position = run.start + (row - run.row);
        let index = listing.index_at(position);
        Some(Placed {
            spot: Spot {
                folder: run.folder,
                key: listing.key(index),
            },
            index,
            position,
            depth: run.depth,
        })
    }

    pub fn row_of(&self, spot: Spot) -> Option<usize> {
        let position = self.listing(spot.folder)?.position_of(spot.key)?;
        self.layout
            .runs
            .iter()
            .find(|run| {
                run.folder == spot.folder && (run.start..run.start + run.len).contains(&position)
            })
            .map(|run| run.row + (position - run.start))
    }

    /// The row that stands for a folder. The base has none.
    pub fn row_for(&self, folder: RowKey) -> Option<Spot> {
        Some(Spot {
            folder: self.folders.get(&folder)?.parent?,
            key: folder,
        })
    }

    /// Name a listed file for a checked Open.
    pub fn file(&self, spot: Spot) -> Option<ListedFile> {
        if self.item(spot)?.kind != EntryKind::File {
            return None;
        }
        self.root.file(self.names_to(spot)?)
    }

    fn names_to(&self, spot: Spot) -> Option<Vec<OsString>> {
        let mut names = self.names_of(spot.folder)?;
        names.push(self.item(spot)?.name.clone());
        Some(names)
    }

    fn names_of(&self, mut folder: RowKey) -> Option<Vec<OsString>> {
        let mut below = Vec::new();
        while folder != self.base {
            let entry = self.folders.get(&folder)?;
            below.push(entry.name.clone());
            folder = entry.parent?;
        }
        below.reverse();
        Some(self.names.iter().cloned().chain(below).collect())
    }

    /// Show a folder's children. The caller requests a listing.
    pub fn expand(&mut self, spot: Spot, serial: u32) -> bool {
        let Some(item) = self.item(spot) else {
            return false;
        };
        if item.kind != EntryKind::Folder {
            return false;
        }
        let name = item.name.clone();
        self.folders
            .entry(spot.key)
            .or_insert_with(|| Folder::new(Some(spot.folder), name, serial))
            .expanded = true;
        self.arrange_rows();
        true
    }

    /// Hide a folder's children and stop every listing hidden with them.
    pub fn collapse(&mut self, folder: RowKey) {
        let before = mem::take(&mut self.layout.open);
        if let Some(folder) = self.folders.get_mut(&folder) {
            folder.expanded = false;
        }
        self.arrange_rows();
        let open: HashSet<_> = self.layout.open.iter().copied().collect();
        for key in before {
            if !open.contains(&key)
                && let Some(folder) = self.folders.get_mut(&key)
            {
                folder.halt();
            }
        }
        self.reveal_focus();
    }

    pub fn stop(&mut self) {
        for folder in self.folders.values_mut() {
            folder.halt();
        }
    }

    /// Replace any earlier request. Rows that are already listed stay until the
    /// new listing is complete.
    pub fn request(&mut self, key: RowKey, serial: u32) -> Option<Load> {
        let names = self.names_of(key)?;
        let folder = self.folders.get_mut(&key)?;
        folder.halt();
        let cancel = Arc::new(AtomicBool::new(false));
        folder.request = Some(Request {
            serial,
            cancel: cancel.clone(),
        });
        let listing = Listing::new(serial);
        let previous = (folder.listing.len() > 0).then(|| folder.listing.clone());
        if previous.is_none() || folder.state != FolderState::Ready {
            folder.state = FolderState::Loading;
        }
        Some(Load {
            ticket: Ticket {
                base: self.base,
                folder: key,
                serial,
            },
            cancel,
            source: LoadSource::Open(self.root.clone(), names),
            listing,
            previous,
        })
    }

    /// `filtering` keeps focus on a match inside a collapsed folder.
    pub fn deliver(&mut self, reply: LoadReply, filtering: bool) -> Delivered {
        let ticket = reply.ticket;
        let current = ticket.base == self.base
            && self.folders.get(&ticket.folder).is_some_and(|folder| {
                folder
                    .request
                    .as_ref()
                    .is_some_and(|request| request.serial == ticket.serial)
            });
        if !current {
            return match reply {
                LoadReply {
                    ticket,
                    cancel,
                    listing,
                    previous,
                    step: Step::More(rest),
                } => {
                    cancel.store(true, Ordering::Relaxed);
                    Delivered::Closing(Load {
                        ticket,
                        cancel,
                        source: LoadSource::Continue(rest),
                        listing,
                        previous,
                    })
                }
                reply => Delivered::Stale(reply),
            };
        }
        let focus_row = self.focus.and_then(|spot| self.row_of(spot));
        let Some(folder) = self.folders.get_mut(&ticket.folder) else {
            return Delivered::Stale(reply);
        };
        let LoadReply {
            ticket,
            cancel,
            listing,
            previous,
            step,
        } = reply;
        let mut garbage: Garbage = Vec::new();
        match step {
            Step::More(rest) => {
                if previous.is_none() {
                    folder.listing = listing.clone();
                    self.arrange_rows();
                }
                return Delivered::More(Load {
                    ticket,
                    cancel,
                    source: LoadSource::Continue(rest),
                    listing,
                    previous,
                });
            }
            Step::Complete => {
                folder.request = None;
                folder.state = FolderState::Ready;
                let replaced = mem::replace(&mut folder.listing, listing);
                if previous.is_some() {
                    garbage.push(Box::new((replaced, previous)));
                }
            }
            Step::Failed(error) => {
                folder.request = None;
                folder.state = FolderState::Failed(error);
                // A failed refresh leaves the rows it meant to replace.
                if previous.is_none() {
                    folder.listing = listing;
                } else {
                    garbage.push(Box::new((listing, previous)));
                }
            }
            Step::Cancelled => folder.halt(),
        }
        self.prune(ticket.folder, &mut garbage);
        self.arrange_rows();
        self.repair_focus(focus_row, filtering);
        Delivered::Settled(garbage)
    }

    /// Drop the folders that a new listing no longer contains, with everything
    /// below them.
    fn prune(&mut self, changed: RowKey, garbage: &mut Garbage) {
        let mut children: HashMap<RowKey, Vec<RowKey>> = HashMap::new();
        for (&key, folder) in &self.folders {
            if let Some(parent) = folder.parent {
                children.entry(parent).or_default().push(key);
            }
        }
        let mut gone = children.remove(&changed).unwrap_or_default();
        let listing = self.listing(changed);
        gone.retain(|key| listing.is_none_or(|listing| listing.index_of(*key).is_none()));
        while let Some(key) = gone.pop() {
            gone.extend(children.remove(&key).into_iter().flatten());
            if let Some(mut folder) = self.folders.remove(&key) {
                folder.halt();
                garbage.push(Box::new(folder.listing));
            }
        }
        if self.selected.is_some_and(|spot| self.item(spot).is_none()) {
            self.selected = None;
        }
    }

    fn arrange_rows(&mut self) {
        let mut children = Children::new();
        for (&key, folder) in &self.folders {
            if folder.expanded
                && let Some(parent) = folder.parent
                && let Some(position) = self
                    .listing(parent)
                    .and_then(|listing| listing.position_of(key))
            {
                children.entry(parent).or_default().push((position, key));
            }
        }
        for siblings in children.values_mut() {
            siblings.sort_unstable_by_key(|(position, _)| *position);
        }
        let mut layout = Layout::default();
        layout.place(&self.folders, &children, self.base, 0);
        self.layout = layout;
    }

    /// Move focus from a hidden row to the closest folder around it.
    pub fn reveal_focus(&mut self) {
        let mut spot = self.focus;
        while let Some(hidden) = spot
            && self.row_of(hidden).is_none()
        {
            spot = self.row_for(hidden.folder);
        }
        self.focus = spot;
    }

    /// The row that took a vanished row's place receives its focus.
    fn repair_focus(&mut self, row: Option<usize>, filtering: bool) {
        let Some(spot) = self.focus else {
            return;
        };
        if self.item(spot).is_none() {
            self.focus = row.and_then(|row| {
                let last = self.count().checked_sub(1)?;
                self.at(row.min(last)).map(|placed| placed.spot)
            });
        } else if !filtering {
            self.reveal_focus();
        }
    }
}
