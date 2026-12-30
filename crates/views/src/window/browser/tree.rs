//! Folders below one browsed location. Only expanded folders cost anything
//! here: rows are described by runs of entries, never one by one.
use super::{
    CloseRequest, EntryKind,
    listing::{Item, Listing},
    work::{Garbage, Load, LoadReply, LoadSource, Step, Ticket},
};
use crate::presentation::sidebar::{FolderState, RowKey, Spot};
use pell_actions::browse::{BrowseRoot, ListedFolder};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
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
    pub base: RowKey,
    folders: HashMap<RowKey, Folder>,
    layout: Layout,
    pub focus: Option<Spot>,
    pub selected: Option<Spot>,
}

/// A folder that was expanded at least once. Collapsing keeps its entries.
struct Folder {
    parent: Option<RowKey>,
    /// Shares the names above it with every other folder here.
    path: ListedFolder,
    /// Folders known below this one, in display order.
    children: Vec<RowKey>,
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
    fn new(parent: Option<RowKey>, path: ListedFolder, serial: u32) -> Self {
        Self {
            parent,
            path,
            children: Vec::new(),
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

/// A folder whose rows are being placed.
struct Placing {
    folder: RowKey,
    depth: u16,
    /// The next known subfolder to visit and the next entry without a run.
    child: usize,
    start: usize,
}

impl Placing {
    fn new(folder: RowKey, depth: u16) -> Self {
        Self {
            folder,
            depth,
            child: 0,
            start: 0,
        }
    }
}

impl Layout {
    /// Visit only expanded folders. Their children are already in order. Depth
    /// has no limit, so the open levels live on the heap.
    fn place(&mut self, folders: &HashMap<RowKey, Folder>, base: RowKey) {
        self.open.push(base);
        let mut levels = vec![Placing::new(base, 0)];
        while let Some(level) = levels.last_mut() {
            let (key, depth) = (level.folder, level.depth);
            let Some(folder) = folders.get(&key) else {
                levels.pop();
                continue;
            };
            let Some(&child) = folder.children.get(level.child) else {
                self.push(key, level.start, folder.listing.len(), depth);
                levels.pop();
                continue;
            };
            level.child += 1;
            if folders.get(&child).is_some_and(|child| child.expanded)
                && let Some(position) = folder.listing.position_of(child)
            {
                self.push(key, level.start, position + 1, depth);
                level.start = position + 1;
                self.open.push(child);
                levels.push(Placing::new(child, depth.saturating_add(1)));
            }
        }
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
    pub fn new(root: BrowseRoot, path: ListedFolder, serial: u32) -> Self {
        // No entry can carry this key, as no listing uses the same serial.
        let base = RowKey {
            listing: serial,
            entry: u32::MAX,
        };
        let mut tree = Self {
            lane: root.path().into(),
            root,
            base,
            folders: HashMap::from([(base, Folder::new(None, path, serial))]),
            layout: Layout::default(),
            focus: None,
            selected: None,
        };
        tree.arrange_rows();
        tree
    }

    /// The same root, browsed from one of its listed folders.
    pub fn below(&self, folder: Spot, serial: u32) -> Option<Self> {
        let path = self.item(folder)?.folder()?;
        Some(Self::new(self.root.clone(), path, serial))
    }

    pub fn root(&self) -> &BrowseRoot {
        &self.root
    }

    /// Whether this browses a folder inside the picked one.
    pub fn is_below_root(&self) -> bool {
        !self.names().is_empty()
    }

    /// The picked folder again, with nothing in it opened yet.
    pub fn at_root(&self, serial: u32) -> Self {
        Self::new(self.root.clone(), self.root.folder(), serial)
    }

    /// Names from the root down to the browsed folder.
    pub fn names(&self) -> Vec<&OsStr> {
        self.folders
            .get(&self.base)
            .map_or_else(Vec::new, |base| base.path.components())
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

    /// A refresh can retain a Ready listing until its replacement arrives.
    pub fn pending(&self, folder: RowKey) -> bool {
        self.folders
            .get(&folder)
            .is_some_and(|f| f.request.is_some())
    }

    pub fn is_expanded(&self, folder: RowKey) -> bool {
        self.folders.get(&folder).is_some_and(|f| f.expanded)
    }

    pub fn folder_path(&self, folder: RowKey) -> Option<&ListedFolder> {
        self.folders.get(&folder).map(|f| &f.path)
    }

    /// Only cached listings beneath this location can contribute a conflict.
    pub fn cached_folder(&self, components: &[&OsStr]) -> Option<RowKey> {
        components
            .strip_prefix(self.names().as_slice())?
            .iter()
            .try_fold(self.base, |folder, name| {
                Some(self.named(folder, name)?.key)
            })
    }

    pub fn listing(&self, folder: RowKey) -> Option<&Listing> {
        self.folders.get(&folder).map(|f| &f.listing)
    }

    /// Look up the exact native name in the worker's sorted order. Grouping
    /// splits that order into two sorted ranges. Never scan an arriving batch
    /// on the input thread. A miss is no guarantee of availability on disk.
    pub fn named(&self, folder: RowKey, name: &OsStr) -> Option<Spot> {
        let listing = self.listing(folder)?;
        if !listing.is_sorted() {
            return None;
        }
        let search = CloseRequest::native_label(name).to_lowercase();
        let mut start = 0;
        // The insertion point from the folder search is also a lower
        // bound for the file search, even if the name was absent.
        let groups: &[bool] = if listing.folders_first {
            &[true, false]
        } else {
            &[false]
        };
        for &folders in groups {
            let mut end = listing.len();
            while start < end {
                let mid = start + (end - start) / 2;
                let index = listing.index_at(mid);
                let item = listing.item(index);
                let group = listing.folders_first && item.kind() == EntryKind::Folder;
                let order = folders
                    .cmp(&group)
                    .then_with(|| item.search.cmp(&search))
                    .then_with(|| item.name().cmp(name));
                match order {
                    std::cmp::Ordering::Less => start = mid + 1,
                    std::cmp::Ordering::Greater => end = mid,
                    std::cmp::Ordering::Equal => {
                        return Some(Spot {
                            folder,
                            key: listing.key(index),
                        });
                    }
                }
            }
        }
        None
    }

    /// Only folder positions change, never their order relative to one
    /// another. Rebuild the runs without sorting children or visiting files.
    pub fn set_folders_first(&mut self, enabled: bool) -> bool {
        // The base listing always carries the order of the saved tree. Back
        // normally restores it unchanged, including all its collapsed folders.
        if self.folders[&self.base].listing.folders_first == enabled {
            return false;
        }
        for folder in self.folders.values_mut() {
            folder.listing.folders_first = enabled;
        }
        self.arrange_rows();
        true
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
                    .is_some_and(|current| current.same_order(listing))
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

    /// Membership for a known entry without scanning layout runs on hover.
    pub fn visible(&self, spot: Spot) -> bool {
        let mut folder = spot.folder;
        while folder != self.base {
            if !self.is_expanded(folder) {
                return false;
            }
            let Some(parent) = self.row_for(folder) else {
                return false;
            };
            folder = parent.folder;
        }
        true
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

    /// Show a folder's children. The caller requests a listing.
    pub fn expand(&mut self, spot: Spot, serial: u32) -> bool {
        let Some(path) = self.item(spot).and_then(Item::folder) else {
            return false;
        };
        if let Some(folder) = self.folders.get_mut(&spot.key) {
            folder.expanded = true;
        } else {
            let Some(parent) = self.folders.get_mut(&spot.folder) else {
                return false;
            };
            let position = parent.listing.position_of(spot.key);
            let at = parent
                .children
                .partition_point(|child| parent.listing.position_of(*child) < position);
            parent.children.insert(at, spot.key);
            let folder = Folder::new(Some(spot.folder), path, serial);
            self.folders.insert(spot.key, folder);
        }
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

    /// Include expanded descendants hidden by an earlier single collapse.
    pub fn collapse_all(&mut self, filtered: bool) -> bool {
        let mut changed = false;
        for folder in self.folders.values_mut() {
            if folder.parent.is_some() && (folder.expanded || folder.request.is_some()) {
                folder.expanded = false;
                folder.halt();
                changed = true;
            }
        }
        if changed {
            self.arrange_rows();
            if !filtered {
                self.reveal_focus();
            }
        }
        changed
    }

    pub fn stop(&mut self) {
        for folder in self.folders.values_mut() {
            folder.halt();
        }
    }

    /// Replace any earlier request. Rows that are already listed stay until the
    /// new listing is complete.
    pub fn request(&mut self, key: RowKey, serial: u32) -> Option<Load> {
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
            source: LoadSource::Open(folder.path.clone()),
            listing,
            previous,
        })
    }

    pub fn deliver(&mut self, reply: LoadReply) -> Delivered {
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
                let replaced = self.install(ticket.folder, listing, &mut garbage);
                if previous.is_some() {
                    garbage.push(Box::new((replaced, previous)));
                }
            }
            Step::Failed(error) => {
                folder.request = None;
                folder.state = FolderState::Failed(error);
                // A failed refresh leaves the rows it meant to replace.
                if previous.is_none() {
                    self.install(ticket.folder, listing, &mut garbage);
                } else {
                    garbage.push(Box::new((listing, previous)));
                }
            }
            Step::Cancelled => folder.halt(),
        }
        Delivered::Settled(garbage)
    }

    /// Show a listing that is complete or as far as it got, and return the one
    /// it replaces. The cost depends on the subfolders known here, unless the
    /// displayed rows around them move.
    fn install(&mut self, key: RowKey, listing: Listing, garbage: &mut Garbage) -> Option<Listing> {
        let folder = self.folders.get(&key)?;
        let gone: Vec<RowKey> = folder
            .children
            .iter()
            .copied()
            .filter(|child| listing.index_of(*child).is_none())
            .collect();
        // Rows are runs between subfolders. Equal positions give equal runs.
        let same_rows = gone.is_empty()
            && listing.len() == folder.listing.len()
            && folder
                .children
                .iter()
                .all(|child| listing.position_of(*child) == folder.listing.position_of(*child));
        let may_lose_focus = !gone.is_empty()
            || self
                .focus
                .is_some_and(|spot| spot.folder == key && listing.index_of(spot.key).is_none());
        let focus_row = self
            .focus
            .filter(|_| may_lose_focus)
            .and_then(|spot| self.row_of(spot));

        let folder = self.folders.get_mut(&key)?;
        let replaced = mem::replace(&mut folder.listing, listing);
        if !same_rows {
            let Folder {
                children, listing, ..
            } = folder;
            children.retain(|child| listing.index_of(*child).is_some());
            children.sort_unstable_by_key(|child| listing.position_of(*child));
            self.remove(gone, garbage);
            self.arrange_rows();
        }
        if self.selected.is_some_and(|spot| self.item(spot).is_none()) {
            self.selected = None;
        }
        if self.focus.is_some_and(|spot| self.item(spot).is_none()) {
            // The row that took the vanished row's place receives its focus.
            self.focus = focus_row.and_then(|row| {
                let last = self.count().checked_sub(1)?;
                self.at(row.min(last)).map(|placed| placed.spot)
            });
        }
        Some(replaced)
    }

    /// Drop folders whose row is gone, with everything below them.
    fn remove(&mut self, mut gone: Vec<RowKey>, garbage: &mut Garbage) {
        while let Some(key) = gone.pop() {
            if let Some(mut folder) = self.folders.remove(&key) {
                folder.halt();
                gone.append(&mut folder.children);
                garbage.push(Box::new(folder.listing));
            }
        }
    }

    fn arrange_rows(&mut self) {
        let mut layout = Layout::default();
        layout.place(&self.folders, self.base);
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
}
