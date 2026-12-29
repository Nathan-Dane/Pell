//! Portable projections of the window shell. They describe open documents and
//! listings without owning a session, a path or any disk authority.
use super::{
    CloseRequest, Model,
    files::{FileDetails, labels},
};
use crate::{file_type::FileType, window::Screen};
use pell_actions::OpenId;
/// Where a short label can be cut without splitting a visible character.
pub use pell_navigation::grapheme::indices as graphemes;
use std::{
    collections::HashMap,
    path::{Component, MAIN_SEPARATOR_STR, Path, PathBuf},
    sync::Arc,
};

/// The dot is shared by edited documents and clean ones that need checking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabStatus {
    #[default]
    Clean,
    Modified,
    CheckSave,
}

impl TabStatus {
    fn new(modified: bool, marked: bool) -> Self {
        if modified {
            Self::Modified
        } else if marked {
            Self::CheckSave
        } else {
            Self::Clean
        }
    }

    fn from_details(details: &FileDetails<'_>) -> Self {
        Self::new(details.identity.modified, details.needs_confirmation())
    }

    pub fn label(self, title: &str) -> String {
        match self {
            Self::CheckSave => labels::save_reason(title, labels::CHECK_SAVE),
            _ => labels::tab_name(title, self == Self::Modified),
        }
    }
}

/// One open document, addressed by its identity and never by its position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: OpenId,
    pub active: bool,
    pub modified: bool,
    pub status: TabStatus,
    name: String,
    /// The nearest folder. A duplicate adds the outer ones it needs.
    parent: Option<String>,
    duplicate: bool,
}

/// What tab labels depend on. Comparing it allocates nothing, so a frame that
/// changed no document need not prepare every name and location again.
#[derive(Default)]
pub struct OpenState(Vec<SeenDocument>);

struct SeenDocument {
    id: OpenId,
    active: bool,
    status: TabStatus,
    untitled: bool,
    path: Option<PathBuf>,
}

impl OpenState {
    /// Record the current documents. Return whether any label may differ.
    pub fn changed<'a>(
        &mut self,
        items: impl Iterator<Item = (OpenId, &'a Screen)>,
        active: OpenId,
    ) -> bool {
        let mut changed = false;
        let mut count = 0;
        for (id, screen) in items {
            let active = id == active;
            // An inspection keeps its path for as long as its identity.
            let (path, status, untitled) = match screen {
                Screen::Example(presenter) => match &presenter.0 {
                    Model::Editor(e) => (
                        presenter.destination(),
                        TabStatus::new(e.modified(), e.needs_confirmation()),
                        e.session.is_untitled(),
                    ),
                    Model::Gallery(_) => (None, TabStatus::Clean, false),
                },
                Screen::Inspection(_) => (None, TabStatus::Clean, false),
            };
            let same = self.0.get(count).is_some_and(|seen| {
                seen.id == id
                    && seen.active == active
                    && seen.status == status
                    && seen.untitled == untitled
                    && seen.path.as_deref() == path
            });
            if !same {
                self.0.truncate(count);
                self.0.push(SeenDocument {
                    id,
                    active,
                    status,
                    untitled,
                    path: path.map(Path::to_owned),
                });
                changed = true;
            }
            count += 1;
        }
        changed |= self.0.len() > count;
        self.0.truncate(count);
        changed
    }
}

/// Project open documents in their supplied order. Only duplicates look past
/// their nearest folder.
pub fn tabs<'a>(
    items: impl Iterator<Item = (OpenId, Option<FileDetails<'a>>)>,
    active: OpenId,
) -> Vec<Tab> {
    let items: Vec<_> = items.collect();
    let mut tabs: Vec<_> = items
        .iter()
        .map(|(id, details)| Tab {
            id: *id,
            active: *id == active,
            modified: details
                .as_ref()
                .is_some_and(FileDetails::needs_confirmation),
            status: details
                .as_ref()
                .map(TabStatus::from_details)
                .unwrap_or_default(),
            parent: details.as_ref().and_then(FileDetails::origin),
            name: details
                .as_ref()
                .map_or_else(|| labels::TITLE.into(), |d| d.identity.name.clone()),
            duplicate: false,
        })
        .collect();
    let mut names = HashMap::<_, Vec<usize>>::new();
    for (index, tab) in tabs.iter().enumerate() {
        names.entry(tab.name.as_str()).or_default().push(index);
    }
    let duplicates: Vec<_> = names
        .into_values()
        .filter(|group| group.len() > 1)
        .collect();
    let mut folders = vec![Vec::new(); tabs.len()];
    for group in duplicates {
        for &index in &group {
            tabs[index].duplicate = true;
            let path = items[index].1.as_ref().and_then(FileDetails::path);
            folders[index] = path.map(parent_folders).unwrap_or_default();
        }
        // Drafts and repeated paths keep the same title. The tab list numbers them.
        tell_apart(&folders, group, |index, near, _| {
            if !near.is_empty() {
                tabs[index].parent = Some(join_folders(near));
            }
        });
    }
    tabs
}

impl Tab {
    pub fn file_type(&self) -> FileType {
        FileType::of(&self.name)
    }

    /// The compact title. Its folder appears only when another tab shares the
    /// name, with the outer folders that tell them apart.
    pub fn label(&self) -> String {
        self.compose(self.duplicate)
    }

    /// The title for lists with room to show every known parent.
    pub fn located_label(&self) -> String {
        self.compose(true)
    }

    fn compose(&self, located: bool) -> String {
        let mut label = self.name.clone();
        if located && let Some(parent) = &self.parent {
            label.push_str(" · ");
            label.push_str(parent);
        }
        if self.modified {
            label.push_str(" •");
        }
        label
    }
}

/// One row of the open tab list. Rows with the same name have different locations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTab {
    pub id: OpenId,
    pub active: bool,
    pub modified: bool,
    pub status: TabStatus,
    pub name: String,
    pub location: Option<String>,
    /// The complete path, or the lack of a saved destination.
    pub full_path: Option<Arc<str>>,
    /// Lowercase name and location, prepared once per change.
    search: String,
}

impl OpenTab {
    pub fn label(&self) -> String {
        match &self.location {
            Some(location) => format!("{} · {location}", self.name),
            None => self.name.clone(),
        }
    }
}

/// Every open document, filtered by the words in a query. Supply documents
/// when they change, not once per frame. Painting reads rows by position.
#[derive(Default)]
pub struct OpenTabs {
    tabs: Vec<OpenTab>,
    unsaved_only: bool,
    query: String,
    matches: Vec<usize>,
}

impl OpenTabs {
    /// Install the current documents and keep the query. Return whether any
    /// row changed.
    pub fn replace<'a>(
        &mut self,
        items: impl Iterator<Item = (OpenId, Option<FileDetails<'a>>)>,
        active: OpenId,
    ) -> bool {
        let tabs = open_tabs(items, active);
        if self.tabs == tabs {
            return false;
        }
        self.tabs = tabs;
        self.refresh();
        true
    }

    /// List only documents with unsaved changes, or every document again.
    pub fn set_unsaved_only(&mut self, unsaved_only: bool) {
        if self.unsaved_only != unsaved_only {
            self.unsaved_only = unsaved_only;
            self.refresh();
        }
    }

    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            self.query = query.to_owned();
            self.refresh();
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Every document in tab order, including those the query hides.
    pub fn ids(&self) -> impl Iterator<Item = OpenId> {
        self.tabs.iter().map(|tab| tab.id)
    }

    /// The number of rows that match.
    pub fn count(&self) -> usize {
        self.matches.len()
    }

    pub fn row(&self, position: usize) -> Option<&OpenTab> {
        Some(&self.tabs[*self.matches.get(position)?])
    }

    pub fn rows(&self) -> impl Iterator<Item = &OpenTab> {
        self.matches.iter().map(|&index| &self.tabs[index])
    }

    /// The row Enter chooses from the query. Without one it is the active tab.
    pub fn lead(&self) -> Option<usize> {
        if self.query.trim().is_empty() {
            self.rows().position(|tab| tab.active)
        } else {
            (!self.matches.is_empty()).then_some(0)
        }
    }

    fn refresh(&mut self) {
        let query = self.query.to_lowercase();
        self.matches = (0..self.tabs.len())
            .filter(|&index| {
                let tab = &self.tabs[index];
                (tab.modified || !self.unsaved_only) && has_words(&tab.search, &query)
            })
            .collect();
    }
}

/// Whether every word of a lowercase query appears in the prepared text.
fn has_words(search: &str, query: &str) -> bool {
    query.split_whitespace().all(|word| search.contains(word))
}

/// A file opened or saved in this window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentFile {
    pub path: Arc<Path>,
    pub name: String,
    /// The folder that contains it.
    pub location: Option<String>,
    /// The complete path in readable form.
    pub full_path: Arc<str>,
    search: String,
}

impl RecentFile {
    fn new(path: &Path) -> Self {
        let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
        let location = parent_folders(path).into_iter().next();
        let search = match &location {
            Some(location) => format!("{name} {location}"),
            None => name.clone(),
        }
        .to_lowercase();
        Self {
            path: path.into(),
            name,
            location,
            full_path: CloseRequest::native_label(path.as_os_str()).into(),
            search,
        }
    }

    pub fn label(&self) -> String {
        match &self.location {
            Some(location) => format!("{} · {location}", self.name),
            None => self.name.clone(),
        }
    }
}

/// Recent files in the supplied order, filtered like the open tabs.
#[derive(Default)]
pub struct RecentFiles {
    files: Vec<RecentFile>,
    query: String,
    matches: Vec<usize>,
}

impl RecentFiles {
    /// Install the current paths and keep the query. Return whether they changed.
    pub fn replace(&mut self, paths: &[PathBuf]) -> bool {
        let unchanged = self.files.len() == paths.len()
            && self
                .files
                .iter()
                .zip(paths)
                .all(|(f, path)| *f.path == **path);
        if unchanged {
            return false;
        }
        self.files = paths.iter().map(|path| RecentFile::new(path)).collect();
        self.refresh();
        true
    }

    pub fn set_query(&mut self, query: &str) {
        if self.query != query {
            self.query = query.to_owned();
            self.refresh();
        }
    }

    /// Every path, including those the query hides.
    pub fn paths(&self) -> impl Iterator<Item = &Arc<Path>> {
        self.files.iter().map(|file| &file.path)
    }

    pub fn count(&self) -> usize {
        self.matches.len()
    }

    pub fn row(&self, position: usize) -> Option<&RecentFile> {
        Some(&self.files[*self.matches.get(position)?])
    }

    /// The row Enter opens. Without a query it must not open anything.
    pub fn lead(&self) -> Option<usize> {
        (!self.query.trim().is_empty() && !self.matches.is_empty()).then_some(0)
    }

    fn refresh(&mut self) {
        let query = self.query.to_lowercase();
        self.matches = (0..self.files.len())
            .filter(|&index| has_words(&self.files[index].search, &query))
            .collect();
    }
}

fn open_tabs<'a>(
    items: impl Iterator<Item = (OpenId, Option<FileDetails<'a>>)>,
    active: OpenId,
) -> Vec<OpenTab> {
    let mut tabs = Vec::new();
    let mut folders = Vec::new();
    for (id, details) in items {
        folders.push(
            details
                .as_ref()
                .and_then(FileDetails::path)
                .map(parent_folders)
                .unwrap_or_default(),
        );
        tabs.push(OpenTab {
            id,
            active: id == active,
            modified: details
                .as_ref()
                .is_some_and(FileDetails::needs_confirmation),
            status: details
                .as_ref()
                .map(TabStatus::from_details)
                .unwrap_or_default(),
            full_path: details.as_ref().map(|d| d.destination_label().into()),
            name: details.map_or_else(|| labels::TITLE.into(), |d| d.identity.name),
            location: None,
            search: String::new(),
        });
    }
    let mut groups = HashMap::<_, Vec<usize>>::new();
    for (index, tab) in tabs.iter().enumerate() {
        groups.entry(tab.name.clone()).or_default().push(index);
    }
    for group in groups.into_values() {
        locate(&mut tabs, &folders, group);
    }
    for tab in &mut tabs {
        tab.search = tab.label().to_lowercase();
    }
    tabs
}

/// Containing folders from the nearest outwards.
fn parent_folders(path: &Path) -> Vec<String> {
    path.parent()
        .into_iter()
        .flat_map(|parent| parent.components().rev())
        .filter(|part| matches!(part, Component::Normal(_) | Component::Prefix(_)))
        .map(|part| CloseRequest::native_label(part.as_os_str()))
        .collect()
}

/// Locate the rows that share a name. Drafts and repeated paths have nothing
/// more to add, so they show their position.
fn locate(tabs: &mut [OpenTab], folders: &[Vec<String>], group: Vec<usize>) {
    let shared = group.len() > 1;
    tell_apart(folders, group, |index, near, repeated| {
        let mut parts = Vec::new();
        if !near.is_empty() {
            parts.push(join_folders(near));
        }
        if shared && (repeated || near.is_empty()) {
            parts.push(labels::tab_position(index + 1));
        }
        tabs[index].location = (!parts.is_empty()).then(|| parts.join(" · "));
    });
}

/// Add outer folders to a group that shares a name until each differs. Report
/// the folders each needs, and whether another still has the same ones.
fn tell_apart(
    folders: &[Vec<String>],
    mut group: Vec<usize>,
    mut found: impl FnMut(usize, &[String], bool),
) {
    let mut depth = 1;
    while !group.is_empty() {
        let mut uses = HashMap::<&[String], usize>::new();
        for &index in &group {
            *uses.entry(nearest(&folders[index], depth)).or_default() += 1;
        }
        let exhausted = group.iter().all(|&index| folders[index].len() <= depth);
        group.retain(|&index| {
            let near = nearest(&folders[index], depth);
            let repeated = uses[near] > 1;
            if repeated && !exhausted {
                return true;
            }
            found(index, near, repeated);
            false
        });
        depth += 1;
    }
}

/// Nearest folders in reading order, from the outermost inwards.
fn join_folders(near: &[String]) -> String {
    let outermost_first: Vec<_> = near.iter().rev().map(String::as_str).collect();
    outermost_first.join(MAIN_SEPARATOR_STR)
}

fn nearest(folders: &[String], depth: usize) -> &[String] {
    &folders[..depth.min(folders.len())]
}

/// One appearance in the tree, assigned by the listing's owner. A document
/// shown in its folder and through a reference has two keys and one `OpenId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeKey(u64);

impl NodeKey {
    pub fn new(key: u64) -> Self {
        Self(key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Folder,
    Collection,
    Note,
    Table,
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    Ready,
    Loading,
    Missing,
    Denied,
    Offline,
    Failed,
}

/// A supplied entry. Nodes arrive in display order, each parent before its children.
#[derive(Clone, Debug)]
pub struct Node {
    pub key: NodeKey,
    pub open: Option<OpenId>,
    pub label: Arc<str>,
    /// A location that distinguishes this entry from others with its name.
    pub detail: Option<Arc<str>>,
    pub kind: NodeKind,
    pub depth: u16,
    /// Absent for entries that cannot contain others.
    pub expanded: Option<bool>,
    pub reference: bool,
    pub state: NodeState,
    pub unsaved: bool,
}

/// A displayed row. Callbacks keep it and resolve it again before acting.
#[derive(Clone, Debug)]
pub struct Target {
    index: usize,
    generation: Arc<()>,
    key: NodeKey,
}

pub struct TreeRow<'a> {
    pub node: &'a Node,
    /// Expansion as displayed. Filtering reveals matches inside closed folders.
    pub expanded: Option<bool>,
    pub target: Target,
}

struct Visible {
    index: usize,
    expanded: Option<bool>,
}

/// Name filtering over a supplied listing, with targets for its current rows.
#[derive(Default)]
pub struct Tree {
    nodes: Vec<Node>,
    filter: String,
    visible: Vec<Visible>,
    generation: Arc<()>,
}

impl Tree {
    /// Install a new listing. The filter stays and earlier targets retire.
    pub fn replace(&mut self, nodes: Vec<Node>) {
        self.nodes = nodes;
        self.refresh();
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Clearing the filter returns to the expansion the listing supplied.
    pub fn set_filter(&mut self, value: &str) {
        if self.filter != value {
            self.filter = value.to_owned();
            self.refresh();
        }
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = TreeRow<'_>> {
        self.visible.iter().map(|row| {
            let node = &self.nodes[row.index];
            TreeRow {
                node,
                expanded: row.expanded,
                target: Target {
                    index: row.index,
                    generation: self.generation.clone(),
                    key: node.key,
                },
            }
        })
    }

    /// Refuse a row from an earlier listing or filter.
    pub fn resolve(&self, target: &Target) -> Option<&Node> {
        if !Arc::ptr_eq(&self.generation, &target.generation) {
            return None;
        }
        self.nodes
            .get(target.index)
            .filter(|node| node.key == target.key)
    }

    fn refresh(&mut self) {
        self.generation = Arc::new(());
        self.visible = if self.filter.is_empty() {
            expanded_rows(&self.nodes)
        } else {
            matching_rows(&self.nodes, &self.filter.to_lowercase())
        };
    }
}

fn expanded_rows(nodes: &[Node]) -> Vec<Visible> {
    let mut closed = None;
    let mut rows = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        if closed.is_some_and(|depth| node.depth > depth) {
            continue;
        }
        closed = (node.expanded == Some(false)).then_some(node.depth);
        rows.push(Visible {
            index,
            expanded: node.expanded,
        });
    }
    rows
}

/// Keep each match and the parents that lead to it.
fn matching_rows(nodes: &[Node], query: &str) -> Vec<Visible> {
    let mut rows = Vec::new();
    // Walking backwards, a deeper row kept just before this one is inside it.
    let mut kept = None;
    for (index, node) in nodes.iter().enumerate().rev() {
        let leads = kept.is_some_and(|depth| depth > node.depth);
        if leads || node.label.to_lowercase().contains(query) {
            kept = Some(node.depth);
            rows.push(Visible {
                index,
                expanded: node.expanded.map(|_| leads),
            });
        }
    }
    rows.reverse();
    rows
}

#[cfg(test)]
mod tests;
