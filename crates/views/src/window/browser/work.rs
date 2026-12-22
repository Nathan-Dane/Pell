//! Jobs that must not run on the input thread: reading folders, sorting,
//! filtering and releasing large listings.
use super::{listing::Listing, path::FolderPath};
use crate::presentation::sidebar::{BrowseError, EntryKind, RowKey};
use pell_actions::browse::{BrowseFiles, BrowseRoot, FolderBatch, FolderReader};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Values whose release can be slow or can close a folder.
pub(super) type Garbage = Vec<Box<dyn Send>>;

/// One bounded job. Run every job on a worker and deliver its reply, even
/// after the window has moved on. Its slot stays taken until then.
#[must_use]
pub struct Work {
    pub(super) id: u64,
    pub(super) job: Job,
}

pub struct Reply {
    pub(super) id: u64,
    pub(super) done: Done,
}

pub(super) enum Job {
    Choose(Choose),
    Load(Load),
    Filter(Filter),
    Release(Garbage),
}

pub(super) enum Done {
    Chosen(u32, Result<BrowseRoot, BrowseError>),
    Loaded(LoadReply),
    /// None if the filter was cancelled.
    Filtered(Option<Projection>),
    Released,
}

impl Work {
    pub fn run(self) -> Reply {
        let done = match self.job {
            Job::Choose(choose) => Done::Chosen(choose.serial, choose.files.open(choose.picked)),
            Job::Load(load) => Done::Loaded(load.run()),
            Job::Filter(filter) => Done::Filtered(filter.run()),
            Job::Release(garbage) => {
                drop(garbage);
                Done::Released
            }
        };
        Reply { id: self.id, done }
    }
}

pub(super) struct Choose {
    pub serial: u32,
    pub files: BrowseFiles,
    pub picked: PathBuf,
}

/// The one request allowed to change a folder.
#[derive(Clone, Copy)]
pub(super) struct Ticket {
    pub base: RowKey,
    pub folder: RowKey,
    pub serial: u32,
}

/// One batch of a listing. The entries read so far travel with it, so the last
/// step can sort them without returning to the window first.
pub(super) struct Load {
    pub ticket: Ticket,
    pub cancel: Arc<AtomicBool>,
    pub source: LoadSource,
    pub listing: Listing,
    /// The listing a refresh replaces once it is complete.
    pub previous: Option<Listing>,
}

pub(super) enum LoadSource {
    Open(BrowseRoot, FolderPath),
    Continue(FolderReader),
}

pub(super) struct LoadReply {
    pub ticket: Ticket,
    pub cancel: Arc<AtomicBool>,
    pub listing: Listing,
    pub previous: Option<Listing>,
    pub step: Step,
}

pub(super) enum Step {
    More(FolderReader),
    Complete,
    Failed(BrowseError),
    Cancelled,
}

impl Load {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn run(self) -> LoadReply {
        let Self {
            ticket,
            cancel,
            source,
            mut listing,
            previous,
        } = self;
        let step = read(&cancel, source, &mut listing, previous.as_ref());
        LoadReply {
            ticket,
            cancel,
            listing,
            previous,
            step,
        }
    }
}

fn read(
    cancel: &AtomicBool,
    source: LoadSource,
    listing: &mut Listing,
    previous: Option<&Listing>,
) -> Step {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Step::Cancelled;
    }
    let reader = match source {
        LoadSource::Continue(reader) => reader,
        LoadSource::Open(root, path) => match root.list(&path.components()) {
            Ok(reader) => reader,
            Err(error) => return Step::Failed(error),
        },
    };
    match reader.next_batch(cancelled) {
        FolderBatch::Partial { entries, rest } => {
            // Close the folder here if nobody waits for the rest.
            if cancelled() {
                return Step::Cancelled;
            }
            listing.append(entries);
            Step::More(rest)
        }
        FolderBatch::Complete(entries) => {
            listing.append(entries);
            listing.arrange(previous);
            Step::Complete
        }
        FolderBatch::Failed { entries, error } => {
            // A failed refresh keeps the rows it meant to replace.
            if previous.is_none() {
                listing.append(entries);
                listing.arrange(None);
            }
            Step::Failed(error)
        }
        FolderBatch::Cancelled => Step::Cancelled,
    }
}

/// Match loaded names. The listings are shared, so rows stay readable even if
/// the window's own listings change in the meantime.
pub(super) struct Filter {
    pub base: RowKey,
    /// Lowercase and never blank.
    pub query: String,
    pub listings: HashMap<RowKey, Listing>,
    pub cancel: Arc<AtomicBool>,
}

pub(super) struct Projection {
    pub base: RowKey,
    pub query: String,
    pub listings: HashMap<RowKey, Listing>,
    pub hits: Vec<Hit>,
    /// The folders that list at least one hit.
    pub folders: Vec<RowKey>,
    pub rows: HashMap<RowKey, usize>,
}

/// A match, or a folder that leads to one.
#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub folder: RowKey,
    pub key: RowKey,
    pub index: usize,
    pub depth: u16,
    pub expanded: Option<bool>,
    pub place: usize,
    pub siblings: usize,
}

/// Ask for cancellation on the first of every 1,024 steps. All passes of a job
/// share one count, so many short folders cannot postpone the next check.
fn paced(cancelled: impl Fn() -> bool) -> impl FnMut() -> bool {
    const CHECK_EVERY: usize = 1024;
    let mut steps: usize = 0;
    move || {
        let due = steps.is_multiple_of(CHECK_EVERY);
        steps += 1;
        due && cancelled()
    }
}

/// A folder whose entries are being matched.
struct Matching<'a> {
    folder: RowKey,
    listing: &'a Listing,
    depth: u16,
    position: usize,
    /// The hit that stands for this folder. The base has none.
    row: Option<usize>,
    /// Kept hits directly in this folder.
    siblings: Vec<usize>,
}

impl<'a> Matching<'a> {
    fn new(folder: RowKey, listing: &'a Listing, depth: u16, row: Option<usize>) -> Self {
        Self {
            folder,
            listing,
            depth,
            position: 0,
            row,
            siblings: Vec::new(),
        }
    }

    /// Keep the hit at `row` if it leads to a later one or matches itself.
    /// Otherwise it is the last hit and goes away.
    fn settle(&mut self, row: usize, hits: &mut Vec<Hit>, query: &str) {
        if hits.len() > row + 1 {
            hits[row].expanded = Some(true);
        } else if !self.listing.item(hits[row].index).search.contains(query) {
            hits.pop();
            return;
        }
        self.siblings.push(row);
    }
}

impl Filter {
    fn run(self) -> Option<Projection> {
        let cancel = self.cancel.clone();
        self.run_unless(|| cancel.load(Ordering::Relaxed))
    }

    pub fn run_unless(self, cancelled: impl Fn() -> bool) -> Option<Projection> {
        let mut stopped = paced(cancelled);
        let (hits, folders) = self.matches(&mut stopped)?;
        let mut rows = HashMap::with_capacity(hits.len());
        for (row, hit) in hits.iter().enumerate() {
            if stopped() {
                return None;
            }
            rows.insert(hit.key, row);
        }
        Some(Projection {
            base: self.base,
            query: self.query,
            hits,
            folders,
            rows,
            listings: self.listings,
        })
    }

    /// Return the hits in display order and the folders that list them, or
    /// nothing once cancelled. Depth has no limit, so the open levels live on
    /// the heap.
    fn matches(&self, stopped: &mut impl FnMut() -> bool) -> Option<(Vec<Hit>, Vec<RowKey>)> {
        let mut hits: Vec<Hit> = Vec::new();
        let mut folders = Vec::new();
        let mut levels: Vec<_> = self
            .listings
            .get(&self.base)
            .map(|listing| Matching::new(self.base, listing, 0, None))
            .into_iter()
            .collect();
        while let Some(level) = levels.last_mut() {
            if stopped() {
                return None;
            }
            if level.position == level.listing.len() {
                for (place, &row) in level.siblings.iter().enumerate() {
                    if stopped() {
                        return None;
                    }
                    hits[row].place = place;
                    hits[row].siblings = level.siblings.len();
                }
                if !level.siblings.is_empty() {
                    folders.push(level.folder);
                }
                let row = level.row;
                levels.pop();
                if let (Some(row), Some(parent)) = (row, levels.last_mut()) {
                    parent.settle(row, &mut hits, &self.query);
                }
                continue;
            }
            let index = level.listing.index_at(level.position);
            level.position += 1;
            let key = level.listing.key(index);
            let is_folder = level.listing.item(index).kind() == EntryKind::Folder;
            let row = hits.len();
            hits.push(Hit {
                folder: level.folder,
                key,
                index,
                depth: level.depth,
                expanded: is_folder.then_some(false),
                place: 0,
                siblings: 0,
            });
            if is_folder && let Some(listing) = self.listings.get(&key) {
                // Settled once everything below it was matched.
                let depth = level.depth.saturating_add(1);
                levels.push(Matching::new(key, listing, depth, Some(row)));
            } else {
                level.settle(row, &mut hits, &self.query);
            }
        }
        Some((hits, folders))
    }
}
