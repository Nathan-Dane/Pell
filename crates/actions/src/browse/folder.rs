//! Folders reached from a picked root, one listed name at a time. Every folder
//! shares the names above it, so keeping many listings of a deep tree stores
//! each name once.
use super::{
    BrowseError, BrowseRoot, EntryKind, FolderReader, ListedEntry, RootSource, Source, relative,
};
use std::{
    ffi::{OsStr, OsString},
    iter,
    sync::Arc,
};

/// The picked folder, or one that a listing reported below it. It permits
/// listing that folder and keeps nothing open. Clones share the same names.
#[derive(Clone)]
pub struct ListedFolder(pub(super) Arc<Folder>);

pub(super) struct Folder {
    pub root: BrowseRoot,
    /// The folder that listed this one, and its original name there. The picked
    /// folder has neither.
    listed: Option<(Arc<Folder>, OsString)>,
}

impl ListedFolder {
    pub(super) fn picked(root: BrowseRoot) -> Self {
        Self(Arc::new(Folder { root, listed: None }))
    }

    pub(super) fn child(parent: &Arc<Folder>, name: OsString) -> Self {
        Self(Arc::new(Folder {
            root: parent.root.clone(),
            listed: Some((parent.clone(), name)),
        }))
    }

    /// Original names from the root down to this folder. They describe it and
    /// cannot be used to list one. The cost grows with the depth.
    pub fn components(&self) -> Vec<&OsStr> {
        self.0.names()
    }

    /// Open this folder for listing. Storage checks the root and every step
    /// again. A name that could lead anywhere but to a child is refused.
    pub fn list(&self) -> Result<FolderReader, BrowseError> {
        let names = self.components();
        let relative = relative(&names).ok_or(BrowseError::Failed)?;
        let source = match &self.0.root.0.source {
            RootSource::Native(root) => Source::Native(
                root.list(&relative)
                    .map_err(|error| BrowseError::below_root(&error))?,
            ),
            #[cfg(feature = "test-support")]
            RootSource::Fixture(folders) => {
                let names: Vec<_> = names.into_iter().map(OsStr::to_owned).collect();
                Source::Fixture(folders.list(&names)?)
            }
        };
        Ok(FolderReader {
            folder: self.0.clone(),
            source,
        })
    }

    /// Whether this folder holds only its own name and shares the rest with the
    /// folder that listed it.
    #[cfg(feature = "test-support")]
    pub fn shares(&self, parent: &Self) -> bool {
        let listed = self.0.listed.as_ref();
        listed.is_some_and(|(folder, _)| Arc::ptr_eq(folder, &parent.0))
    }
}

impl Folder {
    pub fn entry(folder: &Arc<Self>, name: OsString, kind: EntryKind) -> ListedEntry {
        ListedEntry {
            folder: folder.clone(),
            name,
            kind,
        }
    }

    pub fn names(&self) -> Vec<&OsStr> {
        let mut names: Vec<_> =
            iter::successors(Some(self), |folder| Some(&*folder.listed.as_ref()?.0))
                .filter_map(|folder| Some(folder.listed.as_ref()?.1.as_os_str()))
                .collect();
        names.reverse();
        names
    }
}

impl Drop for Folder {
    /// Release a long chain in a loop instead of one call inside another.
    fn drop(&mut self) {
        let mut next = self.listed.take();
        while let Some((folder, _)) = next {
            next = Arc::into_inner(folder).and_then(|mut folder| folder.listed.take());
        }
    }
}

/// Only the walk that issued this token can resolve it. It conveys no write
/// authority or evidence about the present occupant of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FolderToken {
    walk: u64,
    index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderWalkError {
    Stale,
    Cancelled,
    /// The walk cannot cover the subtree within its resource limits.
    Limit,
}

#[derive(Debug)]
pub struct FolderRow {
    pub token: FolderToken,
    pub name: OsString,
    /// Relative to the authorized subtree, whose own depth is zero.
    pub depth: usize,
    /// Parent below the authorized subtree, for disambiguating search hits.
    /// This label carries no disk authority. Never include ancestors above scope.
    pub location: std::path::PathBuf,
    /// Opening or reading this folder failed. Some children may still follow.
    pub error: Option<BrowseError>,
    pub here_now: bool,
}

#[derive(Debug)]
pub struct FolderPage {
    pub rows: Vec<FolderRow>,
    /// Even an empty page can have more work, particularly during search.
    pub done: bool,
}

const PAGE_ROWS: usize = 16;
const PAGE_STEPS: usize = 32;
const MAX_DEPTH: usize = 1024;
const MAX_FOLDERS: usize = 65_536;
const MAX_NAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_QUERY_BYTES: usize = 4096;

/// Host-owned worker state. Bind S to the issuing host, grant, visit and
/// subtree. Compare it to live authority on every call and again when
/// delivering an asynchronous reply. Drop abandoned walks on a worker.
pub struct FolderWalk<S> {
    scope: S,
    state: Option<WalkState>,
}

struct WalkState {
    id: u64,
    current: ListedFolder,
    query: String,
    label: fn(&OsStr) -> String,
    base_depth: usize,
    // Each discovered folder is charged once, including unmatched ancestors
    // retained by tokens. No file names survive a storage batch.
    folders_left: usize,
    bytes_left: usize,
    issued: Vec<Option<ListedFolder>>,
    levels: Vec<std::vec::IntoIter<ListedFolder>>,
    reading: Option<Reading>,
}

// Finish the listing before emitting the row so even a late error is visible.
// This also limits the whole walk to one outstanding reader.
struct Reading {
    folder: ListedFolder,
    reader: FolderReader,
    children: Vec<ListedFolder>,
}

impl<S> FolderWalk<S> {
    /// Start at a host-authorized listed folder. Search only affects which
    /// rows are returned, never which descendants are visited.
    pub fn new(
        scope: S,
        subtree: ListedFolder,
        current: ListedFolder,
        query: &str,
    ) -> Result<Self, FolderWalkError> {
        Self::with_labels(scope, subtree, current, query, |name| {
            name.to_string_lossy().into_owned()
        })
    }

    /// Use the host's displayed spelling for matching and sibling order.
    pub fn with_labels(
        scope: S,
        subtree: ListedFolder,
        current: ListedFolder,
        query: &str,
        label: fn(&OsStr) -> String,
    ) -> Result<Self, FolderWalkError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);

        if query.len() > MAX_QUERY_BYTES {
            return Err(FolderWalkError::Limit);
        }
        let mut bytes_left = MAX_NAME_BYTES;
        let base_depth = subtree.checked_depth(&mut bytes_left)?;
        current.checked_depth(&mut bytes_left)?;
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| FolderWalkError::Limit)?;
        Ok(Self {
            scope,
            state: Some(WalkState {
                id,
                current,
                label,
                query: query.trim().to_lowercase(),
                base_depth,
                folders_left: MAX_FOLDERS - 1,
                bytes_left,
                issued: Vec::new(),
                levels: vec![vec![subtree].into_iter()],
                reading: None,
            }),
        })
    }

    /// Fetch at most 16 rows in sorted depth-first order. Each of the 32
    /// steps opens one folder, reads one storage batch or closes one level.
    /// Cancellation, loss of authority and limit errors retire all tokens.
    pub fn next_page(
        &mut self,
        authorized: impl Fn(&S) -> bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<FolderPage, FolderWalkError> {
        let mut state = self.state.take().ok_or(FolderWalkError::Stale)?;
        let check = || {
            if !authorized(&self.scope) {
                Err(FolderWalkError::Stale)
            } else if cancelled() {
                Err(FolderWalkError::Cancelled)
            } else {
                Ok(())
            }
        };
        let mut rows = Vec::new();
        for _ in 0..PAGE_STEPS {
            if state.levels.is_empty() || rows.len() == PAGE_ROWS {
                break;
            }
            check()?;
            state.step(&mut rows, &cancelled)?;
        }
        check()?;
        let done = state.levels.is_empty();
        self.state = Some(state);
        Ok(FolderPage { rows, done })
    }

    /// Recheck live authority before handing the host a listed destination.
    /// A failed scope check permanently invalidates the walk.
    pub fn resolve(
        &mut self,
        token: FolderToken,
        authorized: impl Fn(&S) -> bool,
    ) -> Result<ListedFolder, FolderWalkError> {
        if !authorized(&self.scope) {
            self.state = None;
            return Err(FolderWalkError::Stale);
        }
        self.state
            .as_ref()
            .filter(|state| state.id == token.walk)
            .and_then(|state| state.issued.get(token.index))
            .and_then(Option::as_ref)
            .cloned()
            .ok_or(FolderWalkError::Stale)
    }
}

impl ListedFolder {
    fn checked_depth(&self, bytes_left: &mut usize) -> Result<usize, FolderWalkError> {
        let mut depth = 0;
        let mut folder = &self.0;
        while let Some((parent, name)) = &folder.listed {
            *bytes_left = bytes_left
                .checked_sub(name.len())
                .ok_or(FolderWalkError::Limit)?;
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(FolderWalkError::Limit);
            }
            if !super::is_child_name(name) {
                return Err(FolderWalkError::Stale);
            }
            folder = parent;
        }
        *bytes_left = bytes_left
            .checked_sub(folder.root.path().as_os_str().len())
            .ok_or(FolderWalkError::Limit)?;
        Ok(depth)
    }

    fn same_location(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0.root.0, &other.0.root.0) && self.components() == other.components()
    }

    fn leaf(&self) -> &OsStr {
        match &self.0.listed {
            Some((_, name)) => name,
            None => {
                let path = self.0.root.path();
                // A volume root has no leaf. Never disclose a path as a label.
                path.file_name()
                    .unwrap_or(OsStr::new(std::path::MAIN_SEPARATOR_STR))
            }
        }
    }
}

impl WalkState {
    fn step(
        &mut self,
        rows: &mut Vec<FolderRow>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), FolderWalkError> {
        use super::FolderBatch;
        let Some(Reading {
            folder,
            reader,
            mut children,
        }) = self.reading.take()
        else {
            let Some(folder) = self.levels.last_mut().and_then(Iterator::next) else {
                self.levels.pop();
                return Ok(());
            };
            match folder.list() {
                Ok(reader) => {
                    self.reading = Some(Reading {
                        folder,
                        reader,
                        children: Vec::new(),
                    })
                }
                Err(error) => self.emit(rows, folder, Some(error)),
            }
            return Ok(());
        };

        let (entries, rest, error) = match reader.next_batch(cancelled) {
            FolderBatch::Partial { entries, rest } => (entries, Some(rest), None),
            FolderBatch::Complete(entries) => (entries, None, None),
            FolderBatch::Failed { entries, error } => (entries, None, Some(error)),
            FolderBatch::Cancelled => return Err(FolderWalkError::Cancelled),
        };
        for entry in entries {
            if entry.kind() != EntryKind::Folder || !super::is_child_name(entry.name()) {
                continue;
            }
            if self.base_depth + self.levels.len() > MAX_DEPTH {
                return Err(FolderWalkError::Limit);
            }
            self.folders_left = self
                .folders_left
                .checked_sub(1)
                .ok_or(FolderWalkError::Limit)?;
            self.bytes_left = self
                .bytes_left
                .checked_sub(entry.name().len())
                .ok_or(FolderWalkError::Limit)?;
            if let Some(child) = entry.folder() {
                children.push(child);
            }
        }
        if let Some(reader) = rest {
            self.reading = Some(Reading {
                folder,
                reader,
                children,
            });
        } else {
            self.emit(rows, folder, error);
            if !children.is_empty() {
                // Sort once on the worker, within the walk's folder and name
                // budgets. Break display ties by the untouched native spelling.
                children.sort_by_cached_key(|child| {
                    (
                        (self.label)(child.leaf()).to_lowercase(),
                        child.leaf().to_owned(),
                    )
                });
                self.levels.push(children.into_iter());
            }
        }
        Ok(())
    }

    fn emit(
        &mut self,
        rows: &mut Vec<FolderRow>,
        folder: ListedFolder,
        error: Option<BrowseError>,
    ) {
        let name = folder.leaf();
        if !self.query.is_empty() && !(self.label)(name).to_lowercase().contains(&self.query) {
            return;
        }
        let names = folder.components();
        let location = names
            .iter()
            .skip(self.base_depth)
            .take(self.levels.len().saturating_sub(2))
            .collect();
        rows.push(FolderRow {
            location,
            token: FolderToken {
                walk: self.id,
                index: self.issued.len(),
            },
            name: name.to_owned(),
            depth: self.levels.len() - 1,
            error,
            here_now: folder.same_location(&self.current),
        });
        self.issued.push(error.is_none().then_some(folder));
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::browse::{BrowseFiles, FixtureEntry, FixtureFolder};

    fn child(name: &str) -> FixtureEntry {
        FixtureEntry {
            name: name.into(),
            kind: EntryKind::Folder,
        }
    }

    fn tree() -> BrowseRoot {
        BrowseFiles::fixture(|names| {
            let entries = match names.last().and_then(|name| name.to_str()) {
                None => vec![Ok(child("B")), Ok(child("A"))],
                Some("A") => vec![
                    Ok(FixtureEntry {
                        name: "link".into(),
                        kind: EntryKind::Link,
                    }),
                    Ok(FixtureEntry {
                        name: "file".into(),
                        kind: EntryKind::File,
                    }),
                    Ok(child("../escape")),
                    Ok(child("Deep")),
                    Err(BrowseError::Offline),
                ],
                Some("Deep") => vec![Ok(child("B"))],
                Some("B") => return Err(BrowseError::Denied),
                _ => panic!("unexpected descent"),
            };
            Ok(FixtureFolder::new(entries.into_iter()))
        })
        .open("picked".into())
        .expect("fixture")
    }

    #[test]
    fn sorted_order_partial_errors_and_exact_current_location() {
        let root = tree();
        let a = ListedFolder::child(&root.folder().0, "A".into());
        let deep = ListedFolder::child(&a.0, "Deep".into());
        let current = ListedFolder::child(&deep.0, "B".into());
        let mut walk = FolderWalk::new(1, root.folder(), current.clone(), "").expect("walk");
        let page = walk.next_page(|scope| *scope == 1, || false).expect("page");
        assert!(page.done);
        let actual: Vec<_> = page
            .rows
            .iter()
            .map(|r| (r.name.to_str(), r.depth, r.error, r.here_now))
            .collect();
        assert_eq!(
            actual,
            [
                (Some("picked"), 0, None, false),
                (Some("A"), 1, Some(BrowseError::Offline), false),
                (Some("Deep"), 2, None, false),
                (Some("B"), 3, Some(BrowseError::Denied), true),
                (Some("B"), 1, Some(BrowseError::Denied), false),
            ]
        );
        assert!(matches!(
            walk.resolve(page.rows[3].token, |_| true),
            Err(FolderWalkError::Stale)
        ));
        assert!(
            walk.resolve(page.rows[2].token, |_| true)
                .expect("issued")
                .same_location(&deep)
        );

        let mut search = FolderWalk::new(1, a, tree().folder(), " b ").expect("walk");
        let results = search.next_page(|_| true, || false).expect("search");
        assert!(results.done);
        assert_eq!(results.rows.len(), 1);
        assert_eq!(results.rows[0].depth, 2);
        assert_eq!(results.rows[0].name, "B");
        assert_eq!(results.rows[0].location, std::path::Path::new("Deep"));
        assert_eq!(
            page.rows[3].location,
            std::path::Path::new("A").join("Deep")
        );
        assert!(page.rows[4].location.as_os_str().is_empty());
        assert!(!results.rows[0].here_now);
        assert!(!root.folder().same_location(&tree().folder()));
    }

    #[test]
    fn foreign_tokens_and_authority_loss() {
        let root = tree();
        let start = || FolderWalk::new(7, root.folder(), root.folder(), "").expect("walk");
        let mut first = start();
        let mut other = start();
        let token = first.next_page(|_| true, || false).expect("page").rows[0].token;
        let other_token = other.next_page(|_| true, || false).expect("page").rows[0].token;
        assert!(matches!(
            other.resolve(token, |_| true),
            Err(FolderWalkError::Stale)
        ));
        assert!(matches!(
            other.resolve(other_token, |s| *s == 8),
            Err(FolderWalkError::Stale)
        ));
        assert!(matches!(
            other.resolve(other_token, |_| true),
            Err(FolderWalkError::Stale)
        ));
        assert!(matches!(
            first.next_page(|_| false, || false),
            Err(FolderWalkError::Stale)
        ));
        assert!(matches!(
            first.resolve(token, |_| true),
            Err(FolderWalkError::Stale)
        ));
    }

    #[test]
    fn revocation_during_the_last_batch_suppresses_disclosure() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let live = Arc::new(AtomicBool::new(true));
        let revoke = live.clone();
        let root = BrowseFiles::fixture(move |_| {
            let revoke = revoke.clone();
            Ok(FixtureFolder::new(iter::from_fn(move || {
                revoke.store(false, Ordering::Relaxed);
                None
            })))
        })
        .open("picked".into())
        .expect("fixture");
        let mut walk = FolderWalk::new(live, root.folder(), root.folder(), "").expect("walk");
        assert!(matches!(
            walk.next_page(|scope| scope.load(Ordering::Relaxed), || false),
            Err(FolderWalkError::Stale)
        ));
        assert!(matches!(
            walk.next_page(|_| true, || false),
            Err(FolderWalkError::Stale)
        ));
    }

    #[test]
    fn bounded_pages_continue_through_empty_search_pages() {
        let root = BrowseFiles::fixture(|names| {
            let count = if names.is_empty() { 300 } else { 0 };
            Ok(FixtureFolder::new(
                (0..count).map(|i| Ok(child(&i.to_string()))),
            ))
        })
        .open("picked".into())
        .expect("fixture");
        for (query, expected) in [("", 301), ("299", 1)] {
            let mut walk = FolderWalk::new((), root.folder(), root.folder(), query).expect("walk");
            let mut seen = 0;
            for i in 0..100 {
                let page = walk.next_page(|_| true, || false).expect("page");
                assert!(page.rows.len() <= PAGE_ROWS);
                if i == 0 && !query.is_empty() {
                    assert!(page.rows.is_empty() && !page.done);
                }
                seen += page.rows.len();
                if page.done {
                    break;
                }
                assert!(i < 99);
            }
            assert_eq!(seen, expected);
        }
    }

    #[test]
    fn cancellation_and_limits_retire_the_walk() {
        use std::cell::Cell;
        let root = tree();
        let start = || FolderWalk::new((), root.folder(), root.folder(), "").expect("walk");
        let mut walk = start();
        let polls = Cell::new(0);
        let result = walk.next_page(
            |_| true,
            || {
                polls.set(polls.get() + 1);
                polls.get() == 4
            },
        );
        assert!(matches!(result, Err(FolderWalkError::Cancelled)));
        assert!(matches!(
            walk.next_page(|_| true, || false),
            Err(FolderWalkError::Stale)
        ));

        let mut walk = start();
        walk.state.as_mut().expect("active").bytes_left = 1;
        assert!(matches!(
            walk.next_page(|_| true, || false),
            Err(FolderWalkError::Limit)
        ));
        assert!(matches!(
            walk.next_page(|_| true, || false),
            Err(FolderWalkError::Stale)
        ));
    }
}
