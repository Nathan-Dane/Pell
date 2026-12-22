//! Portable projections of the window shell. They describe open documents and
//! listings without owning a session, a path or any disk authority.
use super::files::{FileDetails, labels};
use pell_actions::OpenId;
use std::{collections::HashMap, sync::Arc};

/// One open document, addressed by its identity and never by its position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: OpenId,
    pub active: bool,
    pub modified: bool,
    name: String,
    parent: Option<String>,
    duplicate: bool,
}

/// Project open documents in their supplied order.
pub fn tabs<'a>(
    items: impl Iterator<Item = (OpenId, Option<FileDetails<'a>>)>,
    active: OpenId,
) -> Vec<Tab> {
    let mut tabs: Vec<_> = items
        .map(|(id, details)| Tab {
            id,
            active: id == active,
            modified: details.as_ref().is_some_and(|d| d.identity.modified),
            parent: details.as_ref().and_then(FileDetails::origin),
            name: details.map_or_else(|| labels::TITLE.into(), |d| d.identity.name),
            duplicate: false,
        })
        .collect();
    let mut names = HashMap::<_, usize>::new();
    for tab in &tabs {
        *names.entry(tab.name.as_str()).or_default() += 1;
    }
    let duplicates: Vec<_> = tabs
        .iter()
        .map(|tab| names[tab.name.as_str()] > 1)
        .collect();
    drop(names);
    for (tab, duplicate) in tabs.iter_mut().zip(duplicates) {
        tab.duplicate = duplicate;
    }
    tabs
}

impl Tab {
    /// The compact title. Its parent appears only when another tab shares the name.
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
