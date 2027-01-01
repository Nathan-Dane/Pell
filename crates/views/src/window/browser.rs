//! The folder one window browses. This owner keeps location, expansion, focus,
//! selection and filter, and decides which background replies still apply.
//!
//! After any call, take jobs from [`Browser::next_work`] until it has none, run
//! each on a worker and pass its reply to [`Browser::deliver`]. Nothing here
//! reads a disk, sorts or filters on the calling thread.
mod listing;
pub mod organize;
mod place;
mod show;
mod tree;
mod work;

#[cfg(test)]
mod tests;

use crate::presentation::{
    CloseRequest,
    sidebar::{
        ActiveState, BrowseError, Destination, EntryKind, FolderState, ListedFile, Location, Move,
        Operation, Preview, Reason, Row, RowKey, Spot, Target, validate_name,
    },
};
use listing::Item;
use pell_actions::{
    OpenId,
    browse::{
        BrowseFiles, FolderPage, FolderWalk, FolderWalkError, ListedFolder, ListedPath,
        organize::{MoveEvidence, MoveRequest},
    },
};
use place::PlaceFolder;
pub use place::{Place, PlaceTarget};
pub use show::{ShowState, ShowToken};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsStr,
    mem,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
};
use tree::{Delivered, Tree};
use work::{Choose, Done, Filter, Garbage, Job, Load, Projection};
pub use work::{Reply, Work};

/// Storage jobs and open folders in one window, and those that one picked
/// location can hold. A folder keeps its place between batches and until a
/// worker has closed it. A blocked share must leave room for another location.
const STORAGE_JOBS: usize = 4;
const ROOT_JOBS: usize = 2;
/// Earlier locations keep their listings, so their number is bounded.
const HISTORY: usize = 8;

/// One use of the folder picker. A newer one retires it, and no other browser
/// accepts it.
#[must_use]
pub struct FolderPicker(u32);

/// A path menu's entry or location, bound to this visit. Returning with Back
/// can restore row keys but does not restore a menu's authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathTarget {
    visit: u32,
    item: Destination<Target>,
}

impl PathTarget {
    pub fn entry(self) -> Option<Target> {
        match self.item {
            Destination::Entry(entry) => Some(entry),
            _ => None,
        }
    }
}

pub struct Browser {
    files: BrowseFiles,
    tree: Option<Tree>,
    visit_id: Option<u32>,
    // Only the browser holds a strong reference. Workers observe retirement
    // without borrowing the window or extending its lifetime.
    listing_generation: Arc<()>,
    // Only listings along active source paths need separate generations.
    gesture_listings: HashMap<RowKey, Arc<()>>,
    history: Vec<Tree>,
    picker: Option<u32>,
    opening: Option<u32>,
    choice_error: Option<BrowseError>,
    filter: NameFilter,
    show: show::Show,
    folders_first: bool,
    opened: HashMap<RowKey, OpenId>,
    queue: VecDeque<Queued>,
    /// Folders open between two batches. They run before anything new starts,
    /// so the running jobs alone decide whether there is room.
    held: VecDeque<(Arc<Path>, Load)>,
    running: Vec<Running>,
    /// Never holds a folder this browser opened.
    garbage: Garbage,
}

#[derive(Default)]
struct NameFilter {
    text: String,
    /// Trimmed lowercase text. Empty when nothing is filtered.
    query: String,
    shown: Option<Projection>,
    running: Option<Arc<AtomicBool>>,
    /// The displayed rows do not cover the latest query or entries yet.
    outdated: bool,
}

struct Queued {
    lane: Arc<Path>,
    job: StorageJob,
}

enum StorageJob {
    Choose(Choose),
    Load(Load),
}

struct Running {
    id: u64,
    slot: Slot,
}

#[derive(PartialEq)]
enum Slot {
    /// The picked location a storage job can block on. Picking the same one
    /// again shares its limit.
    Storage(Arc<Path>),
    Filter,
    Release,
}

/// A displayed row from either the tree or the filter.
struct Shown<'a> {
    spot: Spot,
    item: &'a Item,
    depth: u16,
    expanded: Option<bool>,
    place: usize,
    siblings: usize,
}

/// Capture on drag start or when opening the rename field or chooser.
/// Reused row keys are insufficient after a refresh or a return via Back.
#[derive(Clone)]
pub struct MoveGesture {
    visit: u32,
    source: Target,
    generations: Vec<Weak<()>>,
}

impl MoveGesture {
    pub fn live(&self) -> bool {
        self.generations
            .iter()
            .all(|generation| generation.strong_count() != 0)
    }
}

/// A fresh pointer hit in Files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragHit {
    /// Folder header or empty list space, even below the picked root.
    Current,
    Row(Target),
}

/// Display identity only. A non-folder row resolves to its container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragReceiver {
    Current,
    Folder(RowKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragVerdict {
    /// Only this verdict can highlight the receiver.
    NoKnownConflict,
    Unchanged,
    Refused(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPreview {
    /// End the drag.
    StaleSource,
    /// Clear feedback and continue tracking the original gesture.
    StaleHit,
    Resolved {
        receiver: DragReceiver,
        verdict: DragVerdict,
    },
}

pub struct MovePinWork {
    gesture: MoveGesture,
    request: MoveRequest,
}

pub struct MovePinReply {
    gesture: MoveGesture,
    evidence: Result<MoveEvidence, Reason>,
}

impl MovePinWork {
    /// Worker only, after checking authority. Recheck on delivery as well.
    pub fn run(self) -> MovePinReply {
        let evidence = if self.gesture.live() {
            self.request.pin()
        } else {
            Err(Reason::Stale)
        };
        MovePinReply {
            gesture: self.gesture,
            evidence,
        }
    }
}

/// One native Move To search. Keep this with its chooser and release it on a
/// worker when dismissed. It can hold an unfinished directory reader.
pub struct MoveWalk {
    visit: u32,
    source: Target,
    folders: FolderWalk<Weak<()>>,
    listing_generation: Weak<()>,
}

/// Only the issuing browser can expose a worker page after checking its source.
#[must_use]
pub struct MovePage {
    walk: MoveWalk,
    page: FolderPage,
}

impl MoveWalk {
    /// Run on a worker. Cancellation and a retired listing stop further reads.
    pub fn next_page(mut self, cancelled: impl Fn() -> bool) -> Result<MovePage, FolderWalkError> {
        let page = self
            .folders
            .next_page(|generation| generation.strong_count() != 0, cancelled)?;
        Ok(MovePage { walk: self, page })
    }

    fn source<'a>(&self, browser: &'a Browser) -> Result<&'a Item, Reason> {
        if browser.visit_id != Some(self.visit)
            || !self
                .listing_generation
                .ptr_eq(&Arc::downgrade(&browser.listing_generation))
        {
            return Err(Reason::Stale);
        }
        browser.checked_item(&self.source)
    }
}

impl Default for Browser {
    fn default() -> Self {
        Self::new(BrowseFiles::Native)
    }
}

impl Browser {
    pub fn new(files: BrowseFiles) -> Self {
        Self {
            files,
            tree: None,
            visit_id: None,
            listing_generation: Arc::new(()),
            gesture_listings: HashMap::new(),
            history: Vec::new(),
            picker: None,
            opening: None,
            choice_error: None,
            filter: NameFilter::default(),
            show: show::Show::default(),
            folders_first: false,
            opened: HashMap::new(),
            queue: VecDeque::new(),
            held: VecDeque::new(),
            running: Vec::new(),
            garbage: Garbage::new(),
        }
    }

    // Location

    fn retire_choice(&mut self) {
        self.picker = None;
        self.opening = None;
    }

    /// Retire the previous picker or root open as soon as the new picker starts.
    pub fn begin_choice(&mut self) -> FolderPicker {
        self.cancel_show();
        let serial = mint();
        self.retire_choice();
        self.picker = Some(serial);
        FolderPicker(serial)
    }

    /// Check before reporting a native picker failure, then finish with `None`.
    pub fn is_current_picker(&self, picker: &FolderPicker) -> bool {
        self.picker == Some(picker.0)
    }

    /// Accept the picker's answer. This is the only way to authorize a root.
    /// The current location stays until the new one has opened.
    pub fn finish_choice(&mut self, picker: FolderPicker, picked: Option<PathBuf>) -> bool {
        if !self.is_current_picker(&picker) {
            return false;
        }
        self.picker = None;
        let Some(picked) = picked else {
            return false;
        };
        self.cancel_show();
        self.choice_error = None;
        self.opening = Some(picker.0);
        self.queue.push_back(Queued {
            lane: picked.as_path().into(),
            job: StorageJob::Choose(Choose {
                serial: picker.0,
                files: self.files.clone(),
                picked,
            }),
        });
        true
    }

    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// Why the last picked folder could not be opened.
    pub fn choice_error(&self) -> Option<BrowseError> {
        self.choice_error
    }

    pub fn location(&self) -> Option<Location> {
        let tree = self.tree.as_ref()?;
        let mut path = tree.root().path().to_owned();
        path.extend(tree.names());
        Some(describe(&path))
    }

    /// Whether the location is inside the picked folder. Earlier locations are
    /// limited, so there may be none to go back to from here.
    pub fn is_below_picked(&self) -> bool {
        self.tree.as_ref().is_some_and(Tree::is_below_root)
    }

    /// The picked folder, then the current one when it is inside that. Earlier
    /// locations and other picks are never listed. Empty before the first pick.
    pub fn places(&self) -> Vec<Place> {
        let (Some(tree), Some(location)) = (&self.tree, self.location()) else {
            return Vec::new();
        };
        let place = |folder, location, current| Place {
            target: PlaceTarget {
                base: tree.base,
                folder,
            },
            location,
            current,
        };
        if !tree.is_below_root() {
            return vec![place(PlaceFolder::Picked, location, true)];
        }
        let picked = describe(tree.root().path());
        vec![
            place(PlaceFolder::Picked, picked, false),
            place(PlaceFolder::Current, location, true),
        ]
    }

    /// Browse the picked folder again under the authority it already has. Back
    /// returns from it. This clears the filter and retires a pending pick. The
    /// current place, or a target from another location, changes nothing.
    pub fn visit_place(&mut self, target: &PlaceTarget) -> bool {
        let Some(tree) = self.tree.as_ref().filter(|tree| {
            tree.base == target.base && target.folder == PlaceFolder::Picked && tree.is_below_root()
        }) else {
            return false;
        };
        let tree = tree.at_root(mint());
        self.retire_choice();
        self.visit(tree);
        true
    }

    /// The state of the browsed folder itself, which has no row.
    pub fn state(&self) -> Option<FolderState> {
        self.tree.as_ref().map(|tree| tree.state(tree.base))
    }

    /// Browse a listed folder as the new location. This clears the filter.
    pub fn enter(&mut self, target: &Target) -> bool {
        let Some(spot) = self.resolve(target) else {
            return false;
        };
        let serial = mint();
        let Some(tree) = self.tree.as_ref().and_then(|t| t.below(spot, serial)) else {
            return false;
        };
        self.retire_choice();
        self.visit(tree);
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.history.is_empty()
    }

    /// Return to the previous location with its expansion, focus and rows, and
    /// refresh it. This clears the filter.
    pub fn back(&mut self) -> bool {
        let Some(mut tree) = self.history.pop() else {
            return false;
        };
        self.cancel_show();
        self.retire_choice();
        self.clear_filter();
        tree.set_folders_first(self.folders_first);
        self.gesture_listings.clear();
        self.visit_id = Some(mint());
        if let Some(mut left) = self.tree.replace(tree) {
            left.stop();
            self.garbage.push(Box::new(left));
        }
        self.refresh();
        true
    }

    // Back restores an older tree, but never its authorization.
    pub(super) fn visit_id(&self) -> Option<u32> {
        self.visit_id
    }

    // Refresh can preserve both the visit and every row key.
    pub(super) fn collapse_listing(&self) -> Weak<()> {
        Arc::downgrade(&self.listing_generation)
    }

    fn visit(&mut self, tree: Tree) {
        self.cancel_show();
        self.gesture_listings.clear();
        self.visit_id = Some(mint());
        self.clear_filter();
        let base = tree.base;
        if let Some(mut left) = self.tree.replace(tree) {
            left.stop();
            self.history.push(left);
            if self.history.len() > HISTORY {
                self.garbage.push(Box::new(self.history.remove(0)));
            }
        }
        self.request(base);
    }

    // Listings

    /// Group folders ahead of other entries, retaining name order within each
    /// group. Off by default. As with set_filter, drain next_work afterwards.
    pub fn set_folders_first(&mut self, enabled: bool) {
        if self.folders_first == enabled {
            return;
        }
        self.folders_first = enabled;
        if let Some(tree) = &mut self.tree {
            tree.set_folders_first(enabled);
        }
        self.filter.cancel();
        self.filter.invalidate();
    }

    /// List the location and every displayed open folder again, including those
    /// that only a filter holds open. Current rows stay until each new listing
    /// is complete.
    pub fn refresh(&mut self) {
        let Some(tree) = &self.tree else {
            return;
        };
        let mut folders = tree.open_folders().to_vec();
        if let Some(shown) = &self.filter.shown {
            let open: HashSet<_> = folders.iter().copied().collect();
            folders.extend(
                shown
                    .folders
                    .iter()
                    .copied()
                    .filter(|folder| !open.contains(folder)),
            );
        }
        for folder in folders {
            self.request(folder);
        }
    }

    /// A window returning to the foreground must not restart slow storage work.
    pub fn refresh_if_idle(&mut self) {
        if self.queue.is_empty()
            && self.held.is_empty()
            && !self
                .running
                .iter()
                .any(|r| matches!(r.slot, Slot::Storage(_)))
        {
            self.refresh();
        }
    }

    pub(crate) fn release(&mut self, pin: impl Send + 'static) {
        self.garbage.push(Box::new(pin));
    }

    pub(crate) fn current_location(&self, target: Target) -> bool {
        self.tree
            .as_ref()
            .is_some_and(|tree| tree.base == target.base)
    }

    /// List one open folder again, for example after a failure. A folder that
    /// only a filter holds open counts as well.
    pub fn retry(&mut self, target: &Target) -> bool {
        let Some(spot) = self.resolve(target) else {
            return false;
        };
        let expanded = self.tree.as_ref().is_some_and(|t| t.is_expanded(spot.key));
        let shown_open = self.shown_at(spot).and_then(|shown| shown.expanded) == Some(true);
        if !expanded && !shown_open {
            return false;
        }
        self.request(spot.key);
        true
    }

    /// Cancel every listing here. Rows that were read stay. Use `refresh` to
    /// start again.
    pub fn stop(&mut self) {
        self.cancel_show();
        self.retire_moves();
        self.opening = None;
        if let Some(tree) = &mut self.tree {
            tree.stop();
        }
    }

    /// Open a closed folder or close an open one. A filter keeps the folders
    /// around its matches open.
    pub fn toggle(&mut self, target: &Target) -> bool {
        let Some(spot) = self.resolve(target) else {
            return false;
        };
        match self.shown_at(spot).and_then(|shown| shown.expanded) {
            Some(false) => self.expand(spot),
            Some(true) => self.collapse(spot),
            None => false,
        }
    }

    fn expand(&mut self, spot: Spot) -> bool {
        let serial = mint();
        let Some(tree) = &mut self.tree else {
            return false;
        };
        let before: HashSet<_> = tree.open_folders().iter().copied().collect();
        if !tree.expand(spot, serial) {
            return false;
        }
        // Folders that were open inside it are displayed again as well.
        let revealed: Vec<_> = tree
            .open_folders()
            .iter()
            .copied()
            .filter(|folder| *folder != spot.key && !before.contains(folder))
            .collect();
        self.request(spot.key);
        for folder in revealed {
            self.request(folder);
        }
        self.filter.invalidate();
        true
    }

    fn collapse(&mut self, spot: Spot) -> bool {
        if self.is_filtering() {
            return false;
        }
        if let Some(tree) = &mut self.tree {
            if self.show.below(tree, spot.key) {
                self.show = show::Show::default();
            }
            tree.collapse(spot.key);
            self.retire_listing(spot.key);
        }
        true
    }

    /// Collapse the saved expansion, including branches hidden by search.
    /// Search still shows the ancestors of its matches until cleared.
    pub(super) fn collapse_all(&mut self) -> bool {
        self.cancel_show();
        self.retire_moves();
        let filtered = self.filter.shown.is_some();
        self.tree
            .as_mut()
            .is_some_and(|tree| tree.collapse_all(filtered))
    }

    // A refresh can retain every row key. Retire walks as soon as a new
    // listing is requested and again when it replaces the previous rows.
    fn retire_walks(&mut self) {
        if Arc::weak_count(&self.listing_generation) != 0 {
            self.listing_generation = Arc::new(());
        }
    }

    fn retire_moves(&mut self) {
        self.gesture_listings.clear();
        self.retire_walks();
    }

    fn retire_listing(&mut self, folder: RowKey) {
        self.gesture_listings.remove(&folder);
        self.retire_walks();
    }

    fn request(&mut self, folder: RowKey) {
        self.retire_listing(folder);
        let serial = mint();
        let Some(tree) = &mut self.tree else {
            return;
        };
        if let Some(load) = tree.request(folder, serial) {
            self.queue.push_back(Queued {
                lane: tree.lane.clone(),
                job: StorageJob::Load(load),
            });
        }
    }

    // Background work

    /// The next job to run now, within the limits for storage work.
    pub fn next_work(&mut self) -> Option<Work> {
        self.drop_cancelled();
        let (slot, job) = self.next_job()?;
        let id = next_job_id();
        self.running.push(Running { id, slot });
        Some(Work { id, job })
    }

    fn next_job(&mut self) -> Option<(Slot, Job)> {
        if let Some((lane, load)) = self.held.pop_front() {
            // A cancelled one only closes its folder.
            return Some((Slot::Storage(lane), Job::Load(load)));
        }
        if !self.garbage.is_empty() && !self.running.iter().any(|r| r.slot == Slot::Release) {
            return Some((Slot::Release, Job::Release(mem::take(&mut self.garbage))));
        }
        if self.filter.outdated
            && self.filter.running.is_none()
            && let Some(tree) = &self.tree
        {
            let cancel = Arc::new(AtomicBool::new(false));
            self.filter.running = Some(cancel.clone());
            self.filter.outdated = false;
            let filter = Filter {
                base: tree.base,
                query: self.filter.query.clone(),
                listings: tree.listings(),
                cancel,
            };
            return Some((Slot::Filter, Job::Filter(filter)));
        }
        let busy: Vec<&Arc<Path>> = self
            .running
            .iter()
            .filter_map(|running| match &running.slot {
                Slot::Storage(lane) => Some(lane),
                Slot::Filter | Slot::Release => None,
            })
            .collect();
        if busy.len() >= STORAGE_JOBS {
            return None;
        }
        let index = self.queue.iter().position(|queued| {
            busy.iter().filter(|lane| ***lane == queued.lane).count() < ROOT_JOBS
        })?;
        let Queued { lane, job } = self.queue.remove(index)?;
        let job = match job {
            StorageJob::Choose(choose) => Job::Choose(choose),
            StorageJob::Load(load) => Job::Load(load),
        };
        Some((Slot::Storage(lane), job))
    }

    /// Drop cancelled jobs that have not started. They hold no open folder, but
    /// can share a large listing, so a worker releases them.
    fn drop_cancelled(&mut self) {
        let opening = self.opening;
        let cancelled = |queued: &Queued| match &queued.job {
            StorageJob::Choose(choose) => opening != Some(choose.serial),
            StorageJob::Load(load) => load.cancelled(),
        };
        if self.queue.iter().any(cancelled) {
            let (dropped, kept): (VecDeque<_>, VecDeque<_>) =
                mem::take(&mut self.queue).into_iter().partition(cancelled);
            self.queue = kept;
            self.garbage.push(Box::new(dropped));
        }
    }

    /// Apply a reply if its request is still current. Return whether anything
    /// displayed can differ. Take new work afterwards either way.
    pub fn deliver(&mut self, reply: Reply) -> bool {
        let Some(job) = self.running.iter().position(|job| job.id == reply.id) else {
            // Another browser started this job. It can still be large or hold
            // a folder open, so release it on a worker.
            self.garbage.push(Box::new(reply));
            return false;
        };
        let Running { slot, .. } = self.running.swap_remove(job);
        match reply.done {
            Done::Released => false,
            Done::Chosen(serial, result) => {
                if self.opening != Some(serial) {
                    return false;
                }
                self.opening = None;
                match result {
                    Ok(root) => {
                        let folder = root.folder();
                        self.visit(Tree::new(root, folder, mint()));
                    }
                    Err(error) => self.choice_error = Some(error),
                }
                true
            }
            Done::Loaded(mut reply) => {
                let Some(tree) = &mut self.tree else {
                    self.garbage.push(Box::new(reply));
                    return false;
                };
                // A job may predate the change. Choose its order at delivery.
                reply.listing.folders_first = self.folders_first;
                let folder = reply.ticket.folder;
                match tree.deliver(reply) {
                    Delivered::Stale(reply) => {
                        self.garbage.push(Box::new(reply));
                        return false;
                    }
                    Delivered::Closing(load) => {
                        if let Slot::Storage(lane) = slot {
                            self.held.push_back((lane, load));
                        }
                        return false;
                    }
                    Delivered::More(load) => {
                        if let Slot::Storage(lane) = slot {
                            self.held.push_back((lane, load));
                        }
                    }
                    Delivered::Settled(garbage) => self.garbage.extend(garbage),
                }
                let settled = !tree.pending(folder);
                self.retire_listing(folder);
                self.filter.invalidate();
                if settled {
                    self.advance_show(Some(folder));
                }
                true
            }
            Done::Filtered(projection) => {
                self.filter.running = None;
                let Some(projection) = projection else {
                    return false;
                };
                let tree = self.tree.as_ref().filter(|tree| {
                    projection.query == self.filter.query && tree.base == projection.base
                });
                // A refresh can have replaced a listing since the match began.
                let current = tree.is_some_and(|tree| tree.still_lists(&projection.listings));
                if tree.is_some() && !current {
                    self.filter.outdated = true;
                }
                let unused = if current {
                    // Loading a hover destination also recomputes matches.
                    // Source ancestors have separate guards and delivery still
                    // checks visibility. Only a new filter replaces the gesture.
                    if self
                        .filter
                        .shown
                        .as_ref()
                        .is_some_and(|shown| shown.query == projection.query)
                    {
                        self.retire_walks();
                    } else {
                        self.retire_moves();
                    }
                    self.filter.shown.replace(projection)
                } else {
                    Some(projection)
                };
                if let Some(unused) = unused {
                    self.garbage.push(Box::new(unused));
                }
                if current {
                    self.advance_show(None);
                }
                current
            }
        }
    }

    // Filter

    pub fn filter(&self) -> &str {
        &self.filter.text
    }

    /// Match the names loaded so far and keep the folders that lead to them.
    /// The earlier rows stay until the matches are ready. Clearing the text
    /// restores the expansion at once.
    pub fn set_filter(&mut self, text: &str) {
        if self.filter.text != text {
            self.cancel_show();
        }
        let query = text.trim().to_lowercase();
        self.filter.text = text.to_owned();
        if query == self.filter.query {
            return;
        }
        self.retire_moves();
        if query.is_empty() {
            self.clear_filter();
            self.filter.text = text.to_owned();
            return;
        }
        self.filter.cancel();
        self.filter.query = query;
        self.filter.invalidate();
    }

    pub fn is_filtering(&self) -> bool {
        !self.filter.query.is_empty()
    }

    /// Whether the displayed rows still wait for the latest matches.
    pub fn is_filter_pending(&self) -> bool {
        self.is_filtering() && (self.filter.outdated || self.filter.running.is_some())
    }

    fn clear_filter(&mut self) {
        self.filter.cancel();
        self.filter.text.clear();
        self.filter.query.clear();
        self.filter.outdated = false;
        if let Some(shown) = self.filter.shown.take() {
            self.retire_moves();
            self.garbage.push(Box::new(shown));
        }
        if let Some(tree) = &mut self.tree {
            tree.reveal_focus();
        }
    }

    // Rows

    /// The number of rows to scroll through.
    pub fn count(&self) -> usize {
        match (&self.filter.shown, &self.tree) {
            (Some(shown), _) => shown.hits.len(),
            (None, Some(tree)) => tree.count(),
            (None, None) => 0,
        }
    }

    /// The rows in a range. The cost depends on the range, not on the folder.
    pub fn rows(&self, range: Range<usize>) -> impl Iterator<Item = Row<'_>> {
        (range.start..range.end.min(self.count())).filter_map(move |row| self.row(row))
    }

    /// An older filter can still display entries removed by a refresh.
    pub(super) fn current_rows(&self, range: Range<usize>) -> impl Iterator<Item = Row<'_>> {
        self.rows(range)
            .filter(|row| self.resolve(&row.target).is_some())
    }

    pub fn row(&self, row: usize) -> Option<Row<'_>> {
        let tree = self.tree.as_ref()?;
        let shown = self.shown(row)?;
        let key = shown.spot.key;
        let is_folder = shown.item.kind() == EntryKind::Folder;
        let state = is_folder.then(|| tree.state(key));
        Some(Row {
            target: Target {
                base: tree.base,
                spot: shown.spot,
            },
            label: &shown.item.label,
            kind: shown.item.kind(),
            depth: shown.depth,
            expanded: shown.expanded,
            state,
            children: match state {
                Some(FolderState::Ready) => tree.listing(key).map(|listing| listing.len()),
                _ => None,
            },
            place: shown.place,
            siblings: shown.siblings,
            focused: tree.focus == Some(shown.spot),
            selected: tree.selected == Some(shown.spot),
            open: self.opened.get(&key).copied(),
        })
    }

    fn shown(&self, row: usize) -> Option<Shown<'_>> {
        if let Some(shown) = &self.filter.shown {
            let hit = shown.hits.get(row)?;
            return Some(Shown {
                spot: Spot {
                    folder: hit.folder,
                    key: hit.key,
                },
                item: shown.listings.get(&hit.folder)?.item(hit.index),
                depth: hit.depth,
                expanded: hit.expanded,
                place: hit.place,
                siblings: hit.siblings,
            });
        }
        let tree = self.tree.as_ref()?;
        let placed = tree.at(row)?;
        let listing = tree.listing(placed.spot.folder)?;
        let item = listing.item(placed.index);
        Some(Shown {
            spot: placed.spot,
            item,
            depth: placed.depth,
            expanded: (item.kind() == EntryKind::Folder).then(|| tree.is_expanded(placed.spot.key)),
            place: placed.position,
            siblings: listing.len(),
        })
    }

    fn shown_at(&self, spot: Spot) -> Option<Shown<'_>> {
        self.shown(self.row_of(spot)?)
    }

    fn row_of(&self, spot: Spot) -> Option<usize> {
        match &self.filter.shown {
            Some(shown) => shown.rows.get(&spot.key).copied(),
            None => self.tree.as_ref()?.row_of(spot),
        }
    }

    /// Refuse a target whose location, entry or displayed row is gone.
    fn resolve(&self, target: &Target) -> Option<Spot> {
        let tree = self.tree.as_ref()?;
        let current = tree.base == target.base && tree.item(target.spot).is_some();
        if !current {
            return None;
        }
        let visible = match &self.filter.shown {
            Some(shown) => shown.rows.contains_key(&target.key()),
            None => tree.visible(target.spot),
        };
        visible.then_some(target.spot)
    }

    /// Project a document spelling onto the displayed tree for highlighting
    /// only. This neither proves file identity nor grants access to a path.
    pub fn active_state(&self, path: &Path) -> ActiveState {
        let Some(tree) = &self.tree else {
            return ActiveState::Outside;
        };
        let Ok(relative) = path.strip_prefix(tree.root().path()) else {
            return ActiveState::Outside;
        };
        if relative
            .components()
            .any(|part| part == std::path::Component::ParentDir)
        {
            return ActiveState::Outside;
        }
        let mut names = relative.iter().peekable();
        for name in tree.names() {
            if names.next() != Some(name) {
                return ActiveState::Outside;
            }
        }
        let mut folder = tree.base;
        while let Some(name) = names.next() {
            let Some(spot) = tree.named(folder, name) else {
                return ActiveState::Missing;
            };
            let target = Target {
                base: tree.base,
                spot,
            };
            let Some(item) = tree.item(spot) else {
                return ActiveState::Missing;
            };
            if self
                .filter
                .shown
                .as_ref()
                .is_some_and(|shown| !shown.rows.contains_key(&spot.key))
            {
                return ActiveState::Filtered;
            }
            match (item.kind(), names.peek()) {
                (EntryKind::File, None) => return ActiveState::Listed(target),
                (EntryKind::Folder, Some(_)) => {
                    if self.filter.shown.is_none() && !tree.is_expanded(spot.key) {
                        return ActiveState::Collapsed(target);
                    }
                    folder = spot.key;
                }
                _ => return ActiveState::Missing,
            }
        }
        ActiveState::Missing
    }

    /// Every non-folder row stands for its containing folder. Never substitute
    /// the picked root for the current location when browsing below it.
    pub fn drop_destination(&self, target: &Target) -> Option<Destination<Target>> {
        let tree = self.tree.as_ref()?;
        let spot = self.resolve(target)?;
        match tree.item(spot)?.kind() {
            EntryKind::Folder => Some(Destination::Entry(*target)),
            _ if spot.folder == tree.base => Some(Destination::Current),
            _ => Some(Destination::Entry(Target {
                base: tree.base,
                spot: tree.row_for(spot.folder)?,
            })),
        }
    }

    fn displayed_item(&self, target: &Target) -> Result<&Item, Reason> {
        let spot = self.resolve(target).ok_or(Reason::Stale)?;
        let item = self
            .tree
            .as_ref()
            .and_then(|tree| tree.item(spot))
            .ok_or(Reason::Stale)?;
        if item.kind() == EntryKind::Unavailable {
            return Err(Reason::Unsupported);
        }
        Ok(item)
    }

    fn checked_item(&self, target: &Target) -> Result<&Item, Reason> {
        let item = self.displayed_item(target)?;
        if item.kind() == EntryKind::Link {
            Err(Reason::Link)
        } else {
            Ok(item)
        }
    }

    /// Name a displayed entry or the current location for a path action.
    pub fn path_target(&self, item: Destination<Target>) -> Option<PathTarget> {
        self.check(&Operation::CopyPath { item }).ok()?;
        Some(PathTarget {
            visit: self.visit_id?,
            item,
        })
    }

    pub fn is_path_target(&self, target: PathTarget) -> bool {
        self.path_target(target.item) == Some(target)
    }

    /// Build the native name from the current listing. The older filter
    /// projection supplies visibility, never the spelling or the kind.
    pub fn listed_path(&self, target: PathTarget) -> Option<ListedPath> {
        if !self.is_path_target(target) {
            return None;
        }
        let tree = self.tree.as_ref()?;
        let mut below = Vec::new();
        let kind = match target.item {
            Destination::Entry(entry) => {
                let mut spot = entry.spot;
                let kind = tree.item(spot)?.kind();
                loop {
                    below.push(tree.item(spot)?.name());
                    if spot.folder == tree.base {
                        break;
                    }
                    spot = tree.row_for(spot.folder)?;
                }
                below.reverse();
                kind
            }
            _ => EntryKind::Folder,
        };
        let mut names = match target.item {
            Destination::Root => Vec::new(),
            _ => tree.names(),
        };
        names.extend(below);
        tree.root().listed_path(&names, kind)
    }

    /// The picked root above a nested location has no listing in this tree.
    fn destination_folder(&self, at: &Destination<Target>) -> Result<Option<RowKey>, Reason> {
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        match at {
            Destination::Folder(_) => Err(Reason::Stale),
            Destination::Root if tree.is_below_root() => Ok(None),
            Destination::Root | Destination::Current => Ok(Some(tree.base)),
            Destination::Entry(target) => {
                if self.checked_item(target)?.kind() != EntryKind::Folder {
                    return Err(Reason::Unsupported);
                }
                Ok(Some(target.key()))
            }
        }
    }

    /// Hover can reveal a destination without replacing the dragged source.
    /// Watch only the listings that establish the source and its ancestors.
    pub fn move_gesture(&mut self, source: Target) -> Result<MoveGesture, Reason> {
        self.checked_item(&source)?;
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        self.gesture_listings
            .retain(|_, generation| Arc::weak_count(generation) != 0);
        let mut generations = Vec::new();
        let mut folder = source.spot.folder;
        loop {
            let generation = self.gesture_listings.entry(folder).or_default();
            generations.push(Arc::downgrade(generation));
            if folder == tree.base {
                break;
            }
            folder = tree.row_for(folder).ok_or(Reason::Stale)?.folder;
        }
        Ok(MoveGesture {
            source,
            visit: self.visit_id.ok_or(Reason::Stale)?,
            generations,
        })
    }

    fn accepts_gesture(&self, gesture: &MoveGesture) -> bool {
        self.visit_id == Some(gesture.visit)
            && gesture.live()
            && self.checked_item(&gesture.source).is_ok()
    }

    /// Recompute with a fresh hit after every delivery, expansion, scroll,
    /// filter, refresh, location or pointer change. Loaded names alone cannot
    /// establish full name or case availability, permission, platform support,
    /// same-volume placement or tab safety.
    ///
    /// Hover expansion separately follows the actual closed folder under the
    /// pointer, even for refused or unchanged moves. On release hit-test again,
    /// remap the destination and call `move_request`. Never reuse this preview.
    pub fn drag_preview(&self, gesture: &MoveGesture, hit: DragHit) -> DragPreview {
        if !self.accepts_gesture(gesture) {
            return DragPreview::StaleSource;
        }
        let to = match hit {
            DragHit::Current => Destination::Current,
            DragHit::Row(target) => match self.drop_destination(&target) {
                Some(to) => to,
                None => return DragPreview::StaleHit,
            },
        };
        let receiver = match &to {
            Destination::Current => DragReceiver::Current,
            Destination::Entry(folder) => DragReceiver::Folder(folder.key()),
            Destination::Root | Destination::Folder(_) => return DragPreview::StaleHit,
        };
        let verdict = match self.check(&Operation::Move {
            entry: gesture.source,
            to,
        }) {
            Ok(Preview::Ready) => DragVerdict::NoKnownConflict,
            Ok(Preview::Unchanged) => DragVerdict::Unchanged,
            Ok(Preview::ExtensionChange) => DragVerdict::Refused(Reason::Unsupported),
            Err(Reason::Stale) => return DragPreview::StaleHit,
            Err(reason) => DragVerdict::Refused(reason),
        };
        DragPreview::Resolved { receiver, verdict }
    }

    /// Keep the gesture alongside the evidence for the final commit check.
    pub fn deliver_move_pin(
        &mut self,
        reply: MovePinReply,
    ) -> Result<(MoveGesture, MoveEvidence), Reason> {
        if !self.accepts_gesture(&reply.gesture) {
            self.release(reply);
            return Err(Reason::Stale);
        }
        Ok((reply.gesture, reply.evidence?))
    }

    /// Turn a live native drag, chooser selection or rename into a worker
    /// request. An unchanged operation ends here. This performs no I/O and
    /// carries no grant. Deliver the worker result through deliver_move_pin.
    pub fn move_request(
        &self,
        gesture: &MoveGesture,
        operation: &Operation<Target>,
        walk: Option<&mut MoveWalk>,
    ) -> Result<Option<MovePinWork>, Reason> {
        if !self.accepts_gesture(gesture)
            || !matches!(operation, Operation::Rename{entry,..}|Operation::Move{entry,..} if *entry==gesture.source)
        {
            return Err(Reason::Stale);
        }
        let work = |request| {
            // The drop now depends on the destination too. Keep this
            // generation through worker delivery and the final check.
            let mut gesture = gesture.clone();
            gesture
                .generations
                .push(Arc::downgrade(&self.listing_generation));
            Some(MovePinWork { gesture, request })
        };
        let (preview, chosen) = match walk {
            Some(walk) => {
                let (preview, folder) = self.resolve_move(walk, operation)?;
                (preview, Some(folder))
            }
            None => (self.check(operation)?, None),
        };
        if preview == Preview::Unchanged {
            return Ok(None);
        }
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        match operation {
            Operation::Rename { entry, name } => {
                MoveRequest::rename(self.checked_item(entry)?.listed(), name).map(work)
            }
            Operation::Move { entry, to } => {
                let destination = match to {
                    Destination::Folder(_) => chosen.ok_or(Reason::Stale)?,
                    Destination::Root => tree.root().folder(),
                    Destination::Current => {
                        tree.folder_path(tree.base).ok_or(Reason::Stale)?.clone()
                    }
                    Destination::Entry(target) => {
                        self.checked_item(target)?.folder().ok_or(Reason::Stale)?
                    }
                };
                MoveRequest::move_to(self.checked_item(entry)?.listed(), destination).map(work)
            }
            _ => Err(Reason::Unsupported),
        }
    }

    /// Native chooser only. A client with a narrower grant must start its
    /// own authorized subtree walk. Here Now marks the actual source parent.
    pub fn move_walk(&self, source: Target, query: &str) -> Result<MoveWalk, FolderWalkError> {
        let visit = self.visit_id.ok_or(FolderWalkError::Stale)?;
        self.checked_item(&source)
            .map_err(|_| FolderWalkError::Stale)?;
        let tree = self.tree.as_ref().ok_or(FolderWalkError::Stale)?;
        let parent = tree
            .folder_path(source.spot.folder)
            .ok_or(FolderWalkError::Stale)?;
        let listing_generation = Arc::downgrade(&self.listing_generation);
        let folders = FolderWalk::with_labels(
            listing_generation.clone(),
            tree.root().folder(),
            parent.clone(),
            query,
            CloseRequest::native_label,
        )?;
        Ok(MoveWalk {
            visit,
            source,
            folders,
            listing_generation,
        })
    }

    pub fn deliver_move_page(
        &mut self,
        reply: MovePage,
    ) -> Result<(MoveWalk, FolderPage), FolderWalkError> {
        if reply.walk.source(self).is_err() {
            self.release(reply);
            return Err(FolderWalkError::Stale);
        }
        Ok((reply.walk, reply.page))
    }

    /// Resolve exactly the source and destination of this native Move To.
    /// No disk access or write authority. Preparation must still check both
    /// entries, including conflicts outside the cached listings.
    pub fn resolve_move(
        &self,
        walk: &mut MoveWalk,
        operation: &Operation<Target>,
    ) -> Result<(Preview, ListedFolder), Reason> {
        let Operation::Move {
            entry,
            to: Destination::Folder(token),
        } = operation
        else {
            return Err(Reason::Stale);
        };
        if *entry != walk.source {
            return Err(Reason::Stale);
        }
        let item = walk.source(self)?;
        let folder = walk
            .folders
            .resolve(*token, |generation| {
                generation.ptr_eq(&Arc::downgrade(&self.listing_generation))
            })
            .map_err(|_| Reason::Stale)?;
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        let parent = tree
            .folder_path(entry.spot.folder)
            .ok_or(Reason::Stale)?
            .components();
        let names = folder.components();
        if names == parent {
            return Ok((Preview::Unchanged, folder));
        }
        if item.kind() == EntryKind::Folder
            && names
                .strip_prefix(parent.as_slice())
                .and_then(|tail| tail.first())
                .copied()
                == Some(item.name())
        {
            return Err(Reason::Cycle);
        }
        if tree
            .cached_folder(&names)
            .and_then(|key| tree.named(key, item.name()))
            .is_some()
        {
            return Err(Reason::Exists);
        }
        Ok((Preview::Ready, folder))
    }

    pub fn check_move(
        &self,
        walk: &mut MoveWalk,
        operation: &Operation<Target>,
    ) -> Result<Preview, Reason> {
        self.resolve_move(walk, operation)
            .map(|(preview, _)| preview)
    }

    /// Preview only the constraints known from displayed tokens and loaded
    /// names. Preparation must still verify authority, identity and conflicts.
    pub fn check(&self, operation: &Operation<Target>) -> Result<Preview, Reason> {
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        let available = |folder: Option<RowKey>, name: &OsStr| {
            if folder.and_then(|key| tree.named(key, name)).is_some() {
                Err(Reason::Exists)
            } else {
                Ok(Preview::Ready)
            }
        };
        match operation {
            Operation::NewFile { at, name } | Operation::NewFolder { at, name } => {
                let folder = self.destination_folder(at)?;
                validate_name(name)?;
                available(folder, name.as_ref())
            }
            Operation::Rename { entry, name } | Operation::Duplicate { entry, name } => {
                let item = self.checked_item(entry)?;
                let rename = matches!(operation, Operation::Rename { .. });
                if !rename && item.kind() != EntryKind::File {
                    return Err(Reason::Unsupported);
                }
                if rename && item.name().to_str().is_none() {
                    return Err(Reason::InvalidName);
                }
                validate_name(name)?;
                if rename && item.name() == OsStr::new(name) {
                    return Ok(Preview::Unchanged);
                }
                available(Some(entry.spot.folder), name.as_ref())?;
                if rename
                    && item.kind() == EntryKind::File
                    && Path::new(item.name()).extension() != Path::new(name).extension()
                {
                    return Ok(Preview::ExtensionChange);
                }
                Ok(Preview::Ready)
            }
            Operation::Move { entry, to } => {
                let item = self.checked_item(entry)?;
                let folder = self.destination_folder(to)?;
                if folder == Some(entry.spot.folder) {
                    return Ok(Preview::Unchanged);
                }
                if item.kind() == EntryKind::Folder
                    && let Destination::Entry(target) = to
                {
                    // A never-expanded destination has a row but no cached folder.
                    let mut ancestor = Some(target.spot);
                    while let Some(spot) = ancestor {
                        if spot.key == entry.key() {
                            return Err(Reason::Cycle);
                        }
                        ancestor = tree.row_for(spot.folder);
                    }
                }
                available(folder, item.name())
            }
            Operation::Trash { entry } => {
                self.checked_item(entry)?;
                Ok(Preview::Ready)
            }
            Operation::Reveal { item }
            | Operation::CopyPath { item }
            | Operation::CopyRelativePath { item } => {
                match item {
                    Destination::Folder(_) => return Err(Reason::Stale),
                    Destination::Entry(entry) => {
                        self.displayed_item(entry)?;
                    }
                    Destination::Current | Destination::Root => {}
                }
                Ok(Preview::Ready)
            }
        }
    }

    /// Suggest a sibling spelling without probing disk or parsing a label.
    pub fn suggest_duplicate(&self, entry: &Target) -> Result<String, Reason> {
        let item = self.checked_item(entry)?;
        if item.kind() != EntryKind::File {
            return Err(Reason::Unsupported);
        }
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        let name = item.name().to_str().ok_or(Reason::InvalidName)?;
        let stem = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or(Reason::InvalidName)?;
        let suffix = &name[stem.len()..];
        // Bound repeated probes even for a directory full of numbered copies.
        for number in 1..=100 {
            let candidate = if number == 1 {
                format!("{stem} copy{suffix}")
            } else {
                format!("{stem} copy {number}{suffix}")
            };
            validate_name(&candidate)?;
            if tree.named(entry.spot.folder, candidate.as_ref()).is_none() {
                return Ok(candidate);
            }
        }
        Err(Reason::Exists)
    }

    // Focus and selection

    /// Focus a row without selecting or opening it.
    pub fn focus(&mut self, target: &Target) -> bool {
        let spot = self.resolve(target);
        match &mut self.tree {
            Some(tree) if spot.is_some() => {
                tree.focus = spot;
                true
            }
            _ => false,
        }
    }

    /// The focused row, unless there is none or the filter hides it.
    pub fn focused_row(&self) -> Option<usize> {
        self.row_of(self.tree.as_ref()?.focus?)
    }

    /// Select a row. The selection follows the entry, even while it is hidden.
    pub fn select(&mut self, target: &Target) -> bool {
        let spot = self.resolve(target);
        match &mut self.tree {
            Some(tree) if spot.is_some() => {
                tree.selected = spot;
                true
            }
            _ => false,
        }
    }

    pub fn selected_row(&self) -> Option<usize> {
        self.row_of(self.tree.as_ref()?.selected?)
    }

    /// Handle a tree key and return the focused row to scroll into view.
    /// Without a focused row, focus starts at the nearest end. Focus stays put
    /// if a filtered row is gone and the new matches are not ready.
    pub fn move_focus(&mut self, step: Move) -> Option<usize> {
        let last = self.count().checked_sub(1)?;
        let row = match (step, self.focused_row()) {
            (Move::First, _) => 0,
            (Move::Last, _) => last,
            (Move::Previous, Some(row)) => row.saturating_sub(1),
            (Move::Previous, None) => last,
            (Move::Next, Some(row)) => (row + 1).min(last),
            (Move::Next | Move::Into | Move::Out, None) => 0,
            (Move::Into, Some(row)) => self.step_into(row)?,
            (Move::Out, Some(row)) => self.step_out(row)?,
        };
        let spot = self.shown(row)?.spot;
        let tree = self.tree.as_mut()?;
        tree.item(spot)?;
        tree.focus = Some(spot);
        Some(row)
    }

    fn step_into(&mut self, row: usize) -> Option<usize> {
        let Shown { spot, expanded, .. } = self.shown(row)?;
        match expanded {
            Some(false) => {
                self.expand(spot);
            }
            Some(true) => {
                let child = self.shown(row + 1);
                if child.is_some_and(|child| child.spot.folder == spot.key) {
                    return Some(row + 1);
                }
            }
            None => {}
        }
        Some(row)
    }

    fn step_out(&mut self, row: usize) -> Option<usize> {
        let Shown { spot, expanded, .. } = self.shown(row)?;
        if expanded == Some(true) && self.collapse(spot) {
            return Some(row);
        }
        let parent = self.tree.as_ref()?.row_for(spot.folder);
        Some(parent.and_then(|parent| self.row_of(parent)).unwrap_or(row))
    }

    // Open handoff

    /// Name the file behind a displayed row for a checked Open, from the entry
    /// its folder reported. Folders, links and special files are refused. The
    /// result does not show that the file is still there.
    pub fn resolve_file(&self, target: &Target) -> Option<ListedFile> {
        let spot = self.resolve(target)?;
        self.tree.as_ref()?.item(spot)?.file()
    }

    /// Mark the document that a checked Open returned for a row. The row can be
    /// hidden or belong to an earlier location by then. A row that is gone or
    /// comes from another browser is refused.
    pub fn mark_open(&mut self, target: &Target, document: OpenId) -> bool {
        let known = self
            .tree
            .iter()
            .chain(&self.history)
            .any(|tree| tree.base == target.base && tree.item(target.spot).is_some());
        if known {
            self.opened.insert(target.key(), document);
        }
        known
    }

    /// Forget a closed document.
    pub fn forget_open(&mut self, document: OpenId) {
        self.opened.retain(|_, open| *open != document);
    }
}

fn describe(path: &Path) -> Location {
    Location {
        label: CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str())),
        full_path: CloseRequest::native_label(path.as_os_str()),
    }
}

/// Identify a picker, location or listing. Values are unique in this process,
/// so nothing from another browser, open or closed, can match one here.
fn mint() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("browser identifiers exhausted")
}

/// Jobs are far more frequent than listings, so they count separately.
fn next_job_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("browser job identifiers exhausted")
}

impl NameFilter {
    fn cancel(&self) {
        if let Some(cancel) = &self.running {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Match again if a filter is in use.
    fn invalidate(&mut self) {
        self.outdated = !self.query.is_empty();
    }
}
