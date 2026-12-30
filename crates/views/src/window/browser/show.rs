//! Explicit navigation to a document spelling. A match describes a listed
//! row only. It grants no access and says nothing about file identity.
use super::*;
use std::path::Component;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShowToken(u32);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ShowState {
    #[default]
    Idle,
    Listed(Target),
    Filtered(ShowToken),
    Outside(ShowToken),
    Waiting,
    /// The folder whose listing did not contain the expected entry.
    Missing(String),
    Failed(String, BrowseError),
}

#[derive(Default)]
pub(super) struct Show {
    state: ShowState,
    request: Option<Request>,
}

struct Request {
    /// Native components relative to the picked root, across a change of place.
    path: PathBuf,
    /// A pending or newly requested listing already counts as the one retry.
    fresh: HashSet<RowKey>,
}

impl Show {
    pub(super) fn below(&self, tree: &Tree, folder: RowKey) -> bool {
        let (Some(request), Some(path)) = (&self.request, tree.folder_path(folder)) else {
            return false;
        };
        let mut names = request.path.iter();
        path.components()
            .into_iter()
            .all(|name| names.next() == Some(name))
            && names.next().is_some()
    }
}

fn folder_label(tree: &Tree, folder: RowKey) -> String {
    let path = tree.root().path();
    let name = tree
        .folder_path(folder)
        .and_then(|folder| folder.components().last().copied())
        .or_else(|| path.file_name())
        .unwrap_or(path.as_os_str());
    CloseRequest::native_label(name)
}

impl Browser {
    fn show_relative<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        let relative = path.strip_prefix(self.tree.as_ref()?.root().path()).ok()?;
        (!relative.as_os_str().is_empty()
            && relative
                .components()
                .all(|part| matches!(part, Component::Normal(_))))
        .then_some(relative)
    }

    /// Lexical availability only, independent of expansion and search.
    pub fn can_show(&self, path: &Path) -> bool {
        self.show_relative(path).is_some()
    }

    pub fn show(&mut self, path: &Path) -> ShowState {
        self.cancel_show();
        if let Some(path) = self.show_relative(path) {
            self.run_show(Request {
                path: path.to_owned(),
                fresh: HashSet::new(),
            });
        }
        self.show.state.clone()
    }

    pub fn show_state(&self) -> &ShowState {
        &self.show.state
    }

    /// The host also cancels on user input or a change of document or path.
    /// Listings already requested remain ordinary browser work.
    pub fn cancel_show(&mut self) {
        self.show = Show::default();
    }

    pub fn continue_show(&mut self, token: ShowToken) -> bool {
        let outside = match self.show.state {
            ShowState::Outside(current) if current == token => true,
            ShowState::Filtered(current) if current == token => false,
            _ => return false,
        };
        let Some(request) = self.show.request.take() else {
            return false;
        };
        if outside {
            let Some(tree) = &self.tree else { return false };
            if !self.visit_place(&PlaceTarget {
                base: tree.base,
                folder: PlaceFolder::Picked,
            }) {
                self.cancel_show();
                return false;
            }
        } else {
            self.set_filter("");
        }
        self.run_show(request);
        true
    }

    pub(super) fn advance_show(&mut self, settled: Option<RowKey>) {
        // Count a child refresh even while waiting for its parent or for
        // permission to clear search. Only consent can resume a prompt.
        if matches!(self.show.state, ShowState::Waiting | ShowState::Filtered(_))
            && let (Some(folder), Some(tree)) = (settled, &self.tree)
            && self.show.below(tree, folder)
            && let Some(request) = &mut self.show.request
        {
            request.fresh.insert(folder);
        }
        if self.show.state == ShowState::Waiting
            && let Some(request) = self.show.request.take()
        {
            self.run_show(request);
        }
    }

    fn run_show(&mut self, mut request: Request) {
        let state = self.follow(&mut request);
        let keep_path = matches!(
            state,
            ShowState::Listed(_)
                | ShowState::Waiting
                | ShowState::Outside(_)
                | ShowState::Filtered(_)
        );
        self.show = Show {
            state,
            request: keep_path.then_some(request),
        };
    }

    // Recheck the chain from the current base after delivery. A parent
    // refresh can replace a child while its own listing is still running.
    fn follow(&mut self, request: &mut Request) -> ShowState {
        let filtering = self.is_filtering();
        let pending_filter = self.is_filter_pending();
        let Some(tree) = &mut self.tree else {
            return ShowState::Idle;
        };
        let mut names = request.path.iter().peekable();
        if tree
            .names()
            .into_iter()
            .any(|name| names.next() != Some(name))
            || names.peek().is_none()
        {
            return ShowState::Outside(ShowToken(mint()));
        }
        let mut folder = tree.base;
        while let Some(name) = names.next() {
            if tree.pending(folder) {
                return ShowState::Waiting;
            }
            if let FolderState::Failed(error) = tree.state(folder) {
                return ShowState::Failed(folder_label(tree, folder), error);
            }
            if pending_filter {
                return ShowState::Waiting;
            }
            let Some(spot) = tree.named(folder, name) else {
                if !request.fresh.contains(&folder) {
                    self.request(folder);
                    return ShowState::Waiting;
                }
                return ShowState::Missing(folder_label(tree, folder));
            };
            let last = names.peek().is_none();
            let expected = if last {
                EntryKind::File
            } else {
                EntryKind::Folder
            };
            if tree.item(spot).map(Item::kind) != Some(expected) {
                return ShowState::Missing(folder_label(tree, folder));
            }
            if self
                .filter
                .shown
                .as_ref()
                .is_some_and(|shown| !shown.rows.contains_key(&spot.key))
            {
                return ShowState::Filtered(ShowToken(mint()));
            }
            if last {
                return ShowState::Listed(Target {
                    base: tree.base,
                    spot,
                });
            }
            if filtering {
                if tree.state(spot.key) == FolderState::Unlisted {
                    return ShowState::Filtered(ShowToken(mint()));
                }
            } else if !tree.is_expanded(spot.key) && !tree.expand(spot, mint()) {
                return ShowState::Missing(folder_label(tree, folder));
            }
            folder = spot.key;
        }
        ShowState::Idle
    }
}
