//! The folders, collections and references that Files shows in the gallery.
//! Everything is a fixed sample. A reference points at a file and never moves it.

use super::documents::{DocumentId, Revision, Space};
use super::en::documents::ROWS;
use std::collections::{HashMap, HashSet};

pub mod en;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Survey,
    Harbor,
    Island,
    /// A collection holds references instead of files.
    Journal,
    /// A referenced folder on a disk that is not connected.
    Archive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Place(Place),
    File(DocumentId),
    Reference(DocumentId),
    /// A reference whose file is gone.
    Missing,
}

/// Where a row stands. The same file can stand in a folder and a collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Node {
    pub parent: Option<Place>,
    pub slot: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub node: Node,
    pub item: Item,
    pub label: &'static str,
    pub depth: usize,
    /// Present for a place that can open.
    pub expanded: Option<bool>,
    /// One-based among its siblings on screen.
    pub position: usize,
    pub siblings: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Previous,
    Next,
    First,
    Last,
    Into,
    Out,
}

pub struct Tree {
    space: Space,
    expanded: HashSet<Place>,
    /// References repaired in this session, by where they stand.
    repaired: HashMap<Node, DocumentId>,
    filter: String,
    focused: Option<Node>,
    /// Changes with what [`Tree::files`] lists.
    revision: Revision,
}

const SURVEY: &[Item] = &[Item::Place(Place::Harbor), Item::Place(Place::Island)];
const HARBOR: &[Item] = &[
    Item::File(DocumentId::TideLog),
    Item::File(DocumentId::Checklist),
    Item::File(DocumentId::HarborNotes),
];
const ISLAND: &[Item] = &[
    Item::File(DocumentId::IslandNotes),
    Item::File(DocumentId::Inventory),
    Item::File(DocumentId::Survey),
];
const JOURNAL: &[Item] = &[
    Item::Reference(DocumentId::TideLog),
    Item::Reference(DocumentId::Survey),
    Item::Missing,
    Item::Place(Place::Archive),
];
const TOP: &[Item] = &[Item::Place(Place::Survey), Item::Place(Place::Journal)];

impl Place {
    pub fn label(self) -> &'static str {
        en::place(self)
    }

    fn items(self) -> &'static [Item] {
        match self {
            Self::Survey => SURVEY,
            Self::Harbor => HARBOR,
            Self::Island => ISLAND,
            Self::Journal => JOURNAL,
            Self::Archive => &[],
        }
    }

    pub fn offline(self) -> bool {
        self == Self::Archive
    }
}

/// The folder or collection a space browses. Without a space, all of them.
fn root(space: Space) -> Option<Place> {
    match space {
        Space::None => None,
        Space::Survey => Some(Place::Survey),
        Space::Journal => Some(Place::Journal),
    }
}

impl Default for Tree {
    fn default() -> Self {
        Self {
            space: Space::None,
            expanded: HashSet::from([Place::Survey, Place::Harbor, Place::Journal]),
            repaired: HashMap::new(),
            filter: String::new(),
            focused: None,
            revision: Revision::default(),
        }
    }
}

impl Tree {
    /// The name of what the tree shows, for its accessible name.
    pub fn label(&self) -> &'static str {
        root(self.space).map_or(en::ALL_PLACES, Place::label)
    }

    /// Whether the browsed folder is the sample's Git repository.
    pub fn in_repository(&self) -> bool {
        root(self.space) == Some(Place::Survey)
    }

    /// Follow the active space. Open folders and repairs stay.
    /// Returns whether the space changed.
    pub fn browse(&mut self, space: Space) -> bool {
        let changed = self.space != space;
        if changed {
            self.space = space;
            self.filter.clear();
            self.focused = None;
            self.revision = Revision::default();
        }
        changed
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, value: &str) {
        if self.filter != value {
            value.clone_into(&mut self.filter);
        }
    }

    pub fn item(&self, node: Node) -> Option<Item> {
        let items = node.parent.map_or(TOP, Place::items);
        let item = *items.get(node.slot)?;
        Some(
            self.repaired
                .get(&node)
                .map_or(item, |id| Item::Reference(*id)),
        )
    }

    /// The rows on screen. A search also looks inside closed folders and keeps
    /// the folders around each match.
    pub fn rows(&self) -> Vec<Entry> {
        let mut rows = Vec::new();
        self.collect(
            root(self.space),
            0,
            &self.filter.trim().to_lowercase(),
            &mut rows,
        );
        rows
    }

    fn collect(&self, parent: Option<Place>, depth: usize, query: &str, rows: &mut Vec<Entry>) {
        let items = parent.map_or(TOP, Place::items);
        let first = rows.len();
        let mut count = 0;
        for slot in 0..items.len() {
            let node = Node { parent, slot };
            let Some(item) = self.item(node) else {
                continue;
            };
            let place = match item {
                Item::Place(place) => Some(place),
                _ => None,
            };
            let label = item.label();
            let row = rows.len();
            let open = place
                .filter(|place| !place.offline())
                .map(|place| !query.is_empty() || self.expanded.contains(&place));
            rows.push(Entry {
                node,
                item,
                label,
                depth,
                expanded: open,
                position: 0,
                siblings: 0,
            });
            if let Some(place) = place.filter(|_| open == Some(true)) {
                self.collect(Some(place), depth + 1, query, rows);
            }
            let inside = rows.len() > row + 1;
            if !query.is_empty() && !inside && !item.matches(query) {
                rows.truncate(row);
                continue;
            }
            if !query.is_empty() && !inside && open.is_some() {
                // Only its own name matched, so there is nothing to show open.
                rows[row].expanded = None;
            }
            count += 1;
            rows[row].position = count;
        }
        for entry in &mut rows[first..] {
            if entry.depth == depth {
                entry.siblings = count;
            }
        }
    }

    /// The first files in this space, once each, whether or not their folders
    /// are open. The walk stops at the limit.
    pub fn files(&self, limit: usize) -> Vec<DocumentId> {
        let (mut files, mut seen) = (Vec::new(), HashSet::new());
        self.gather(root(self.space), limit, &mut seen, &mut files);
        files
    }

    fn gather(
        &self,
        parent: Option<Place>,
        limit: usize,
        seen: &mut HashSet<DocumentId>,
        files: &mut Vec<DocumentId>,
    ) {
        for slot in 0..parent.map_or(TOP, Place::items).len() {
            if files.len() >= limit {
                return;
            }
            match self.item(Node { parent, slot }) {
                Some(Item::Place(place)) => self.gather(Some(place), limit, seen, files),
                Some(Item::File(id) | Item::Reference(id)) if seen.insert(id) => files.push(id),
                _ => {}
            }
        }
    }

    /// The same for as long as [`Tree::files`] lists the same files. Open
    /// folders and the filter do not matter to it.
    pub fn revision(&self) -> Revision {
        self.revision.clone()
    }

    /// The focused row while it is on screen.
    pub fn focused(&self) -> Option<Node> {
        self.focused
            .filter(|node| self.rows().iter().any(|row| row.node == *node))
    }

    pub fn focus(&mut self, node: Node) -> bool {
        let shown = self.rows().iter().any(|row| row.node == node);
        if shown {
            self.focused = Some(node);
        }
        shown
    }

    /// Open or close a place. An offline one stays as it is.
    pub fn toggle(&mut self, node: Node) -> bool {
        let Some(Item::Place(place)) = self.item(node) else {
            return false;
        };
        if place.offline() || !self.filter.trim().is_empty() {
            return false;
        }
        if self.expanded.remove(&place) {
            // A focused row inside leaves with the folder, which takes over.
            if self.focused.is_some() && self.focused().is_none() {
                self.focused = Some(node);
            }
        } else {
            self.expanded.insert(place);
        }
        true
    }

    /// Move the focused row and return its index. Right opens a folder before
    /// it enters it, and Left closes one before it leaves for its parent.
    pub fn step(&mut self, step: Move) -> Option<usize> {
        let rows = self.rows();
        let last = rows.len().checked_sub(1)?;
        let current = self
            .focused
            .and_then(|node| rows.iter().position(|row| row.node == node));
        let Some(at) = current else {
            let index = if step == Move::Last { last } else { 0 };
            self.focused = Some(rows[index].node);
            return Some(index);
        };
        let row = rows[at];
        let index = match step {
            Move::First => 0,
            Move::Last => last,
            Move::Previous => at.saturating_sub(1),
            Move::Next => (at + 1).min(last),
            Move::Into if row.expanded == Some(true) => (at + 1).min(last),
            Move::Into => {
                self.toggle(row.node);
                at
            }
            Move::Out if row.expanded == Some(true) && self.toggle(row.node) => at,
            Move::Out => rows[..at]
                .iter()
                .rposition(|other| other.depth < row.depth)
                .unwrap_or(at),
        };
        self.focused = Some(rows[index].node);
        Some(index)
    }

    /// Point a missing reference at a file. The file itself does not change.
    pub fn reconnect(&mut self, node: Node, id: DocumentId) -> bool {
        if self.item(node) != Some(Item::Missing) || !ROWS.iter().any(|row| row.id == id) {
            return false;
        }
        self.repaired.insert(node, id);
        self.revision = Revision::default();
        true
    }
}

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Self::Place(place) => place.label(),
            Self::File(id) | Self::Reference(id) => ROWS
                .iter()
                .find(|row| row.id == id)
                .map_or("", |row| row.title),
            Self::Missing => en::MISSING_FILE,
        }
    }

    fn matches(self, query: &str) -> bool {
        self.label().to_lowercase().contains(query)
    }

    pub fn document(self) -> Option<DocumentId> {
        match self {
            Self::File(id) | Self::Reference(id) => Some(id),
            Self::Place(_) | Self::Missing => None,
        }
    }

    /// What the row's icon says, for its tooltip and accessible name.
    pub fn detail(self) -> Option<&'static str> {
        match self {
            Self::Place(Place::Journal) => Some(en::COLLECTION),
            Self::Place(place) if place.offline() => Some(crate::en::file::FOLDER_OFFLINE),
            Self::Reference(_) => Some(en::REFERENCE),
            Self::Missing => Some(en::MISSING),
            Self::Place(_) | Self::File(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(tree: &Tree) -> Vec<(usize, Item)> {
        tree.rows()
            .iter()
            .map(|row| (row.depth, row.item))
            .collect()
    }

    fn find(tree: &Tree, item: Item) -> Node {
        let rows = tree.rows();
        rows.iter().find(|row| row.item == item).expect("row").node
    }

    #[test]
    fn a_space_browses_its_own_place_and_keeps_open_folders() {
        let mut tree = Tree::default();
        assert_eq!(labels(&tree)[0], (0, Item::Place(Place::Survey)));
        assert!(!tree.in_repository());
        tree.browse(Space::Survey);
        assert!(tree.in_repository());
        let harbor = find(&tree, Item::Place(Place::Harbor));
        assert!(tree.toggle(harbor));
        assert_eq!(
            labels(&tree),
            [
                (0, Item::Place(Place::Harbor)),
                (0, Item::Place(Place::Island))
            ]
        );
        tree.browse(Space::Journal);
        assert_eq!(tree.rows().len(), 4);
        assert!(!tree.in_repository());
        tree.browse(Space::Survey);
        assert_eq!(tree.rows().len(), 2);
        let row = tree.rows()[1];
        assert_eq!((row.position, row.siblings), (2, 2));
    }

    #[test]
    fn files_are_listed_once_whatever_the_rows_show() {
        let mut tree = Tree::default();
        let all = tree.files(usize::MAX);
        assert_eq!(all.len(), ROWS.len());
        assert_eq!(tree.files(2), all[..2]);
        assert!(tree.files(0).is_empty());
        tree.set_filter("nothing here");
        assert!(tree.rows().is_empty());
        assert_eq!(tree.files(usize::MAX), all);
        let before = tree.revision();
        let survey = find(&Tree::default(), Item::Place(Place::Survey));
        tree.set_filter("");
        assert!(tree.toggle(survey) && !tree.browse(Space::None));
        assert_eq!(tree.revision(), before);
        tree.browse(Space::Journal);
        assert_ne!(tree.revision(), before);
        assert_eq!(
            tree.files(usize::MAX),
            [DocumentId::TideLog, DocumentId::Survey]
        );
        let missing = find(&tree, Item::Missing);
        let before = tree.revision();
        assert!(tree.reconnect(missing, DocumentId::HarborNotes));
        assert_ne!(tree.revision(), before);
        assert!(tree.files(usize::MAX).contains(&DocumentId::HarborNotes));
    }

    #[test]
    fn search_finds_names_in_closed_folders_and_keeps_their_parents() {
        let mut tree = Tree::default();
        tree.set_filter("  INVENTORY ");
        assert_eq!(
            labels(&tree),
            [
                (0, Item::Place(Place::Survey)),
                (1, Item::Place(Place::Island)),
                (2, Item::File(DocumentId::Inventory)),
            ]
        );
        tree.set_filter("archive");
        assert_eq!(tree.rows().len(), 2);
        tree.set_filter("nothing here");
        assert!(tree.rows().is_empty());
        // Clearing returns to the folders as they were.
        tree.set_filter("");
        let island = find(&tree, Item::Place(Place::Island));
        let rows = tree.rows();
        let row = rows.iter().find(|row| row.node == island).expect("island");
        assert_eq!(row.expanded, Some(false));
    }

    #[test]
    fn a_searched_folder_offers_a_disclosure_only_around_matches() {
        let mut tree = Tree::default();
        for query in ["island", "harbor", "field", "o"] {
            tree.set_filter(query);
            let rows = tree.rows();
            for (index, row) in rows.iter().enumerate() {
                let inside = rows
                    .get(index + 1)
                    .is_some_and(|next| next.depth > row.depth);
                assert_eq!(row.expanded, inside.then_some(true), "{query}");
                assert!(!tree.toggle(row.node), "{query}");
            }
        }
    }

    #[test]
    fn arrows_open_enter_and_leave_folders() {
        let mut tree = Tree::default();
        tree.browse(Space::Survey);
        assert_eq!(tree.step(Move::Next), Some(0));
        assert_eq!(tree.step(Move::Into), Some(1));
        assert_eq!(tree.step(Move::Out), Some(0));
        assert_eq!(tree.step(Move::Out), Some(0));
        assert_eq!(tree.rows().len(), 2);
        assert_eq!(tree.step(Move::Last), Some(1));
        assert_eq!(tree.step(Move::Into), Some(1));
        assert_eq!(tree.rows().len(), 5);
        assert_eq!(tree.step(Move::Into), Some(2));
        assert_eq!(tree.step(Move::First), Some(0));
        assert_eq!(tree.step(Move::Previous), Some(0));
    }

    #[test]
    fn closing_a_folder_takes_focus_from_a_row_inside_it() {
        let mut tree = Tree::default();
        let survey = find(&tree, Item::Place(Place::Survey));
        let file = find(&tree, Item::File(DocumentId::Checklist));
        assert!(tree.focus(file));
        assert!(tree.toggle(survey));
        assert_eq!(tree.focused(), Some(survey));
        assert_eq!(tree.step(Move::Next), Some(1));

        // A row outside the folder keeps it.
        let missing = find(&tree, Item::Missing);
        assert!(tree.focus(missing));
        assert!(tree.toggle(survey));
        assert!(tree.toggle(survey));
        assert_eq!(tree.focused(), Some(missing));
    }

    #[test]
    fn only_a_missing_reference_can_be_reconnected() {
        let mut tree = Tree::default();
        tree.browse(Space::Journal);
        let node = find(&tree, Item::Missing);
        assert_eq!(tree.item(node).and_then(Item::detail), Some(en::MISSING));
        assert!(!tree.reconnect(Node { slot: 0, ..node }, DocumentId::HarborNotes));
        assert!(!tree.reconnect(node, DocumentId::Untitled(1)));
        assert!(tree.reconnect(node, DocumentId::HarborNotes));
        assert_eq!(
            tree.item(node),
            Some(Item::Reference(DocumentId::HarborNotes))
        );
        assert!(!tree.reconnect(node, DocumentId::Survey));
        // The folder still holds the file, once.
        tree.browse(Space::Survey);
        let file = Item::File(DocumentId::HarborNotes);
        let rows = tree.rows();
        assert_eq!(rows.iter().filter(|row| row.item == file).count(), 1);
    }

    #[test]
    fn an_offline_place_keeps_its_row_and_does_not_open() {
        let mut tree = Tree::default();
        tree.browse(Space::Journal);
        let node = find(&tree, Item::Place(Place::Archive));
        assert!(!tree.toggle(node));
        let rows = tree.rows();
        let row = rows.last().expect("offline row");
        assert_eq!((row.node, row.expanded), (node, None));
        assert_eq!(row.item.detail(), Some("Folder is offline"));
    }
}
