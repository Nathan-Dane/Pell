//! One folder's entries. Clones share the entries, so a worker can read a
//! listing while the window displays it.
use crate::presentation::{
    CloseRequest,
    sidebar::{EntryKind, RowKey},
};
use pell_actions::browse::{ListedEntry, ListedFile, ListedFolder};
use std::{collections::HashMap, ffi::OsStr, sync::Arc};

pub(super) struct Item {
    /// What the folder reported. Only this can name the file or folder.
    entry: ListedEntry,
    pub label: String,
    /// Lowercase label for sorting and filtering.
    pub search: String,
}

impl Item {
    pub fn name(&self) -> &OsStr {
        self.entry.name()
    }

    pub fn kind(&self) -> EntryKind {
        self.entry.kind()
    }

    pub fn file(&self) -> Option<ListedFile> {
        self.entry.file()
    }

    pub fn folder(&self) -> Option<ListedFolder> {
        self.entry.folder()
    }
}

impl From<ListedEntry> for Item {
    fn from(entry: ListedEntry) -> Self {
        let label = CloseRequest::native_label(entry.name());
        Self {
            search: label.to_lowercase(),
            label,
            entry,
        }
    }
}

/// Entries keep their arrival index. Sorting only adds an order over it.
#[derive(Clone)]
pub(super) struct Listing {
    serial: u32,
    batches: Vec<(usize, Arc<[Item]>)>,
    len: usize,
    order: Option<Arc<Order>>,
    keys: Option<Arc<Keys>>,
}

struct Order {
    /// Arrival index by position, and its inverse.
    indices: Vec<u32>,
    positions: Vec<u32>,
}

/// Keys of a refreshed listing, where known entries keep their earlier key.
struct Keys {
    by_index: Vec<RowKey>,
    indices: HashMap<RowKey, u32>,
}

impl Listing {
    pub fn new(serial: u32) -> Self {
        Self {
            serial,
            batches: Vec::new(),
            len: 0,
            order: None,
            keys: None,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether both come from one reading of the folder, at any point of it.
    /// Arrival indices and keys then agree.
    pub fn same_observation(&self, other: &Self) -> bool {
        self.serial == other.serial
    }

    pub fn append(&mut self, entries: Vec<ListedEntry>) {
        if entries.is_empty() {
            return;
        }
        let items: Arc<[Item]> = entries.into_iter().map(Item::from).collect();
        let start = self.len;
        self.len += items.len();
        self.batches.push((start, items));
    }

    /// Sort by name and carry keys over from the listing this one replaces.
    /// This visits every entry, so only a worker calls it.
    pub fn arrange(&mut self, previous: Option<&Listing>) {
        let items: Vec<&Item> = self.items().collect();
        let mut indices: Vec<u32> = (0..items.len()).map(narrow).collect();
        indices.sort_unstable_by(|&a, &b| {
            let (a, b) = (items[a as usize], items[b as usize]);
            a.search.cmp(&b.search).then_with(|| a.name().cmp(b.name()))
        });
        let mut positions = vec![0; indices.len()];
        for (position, &index) in indices.iter().enumerate() {
            positions[index as usize] = narrow(position);
        }
        let keys = previous.map(|previous| {
            let mut known: HashMap<&OsStr, (RowKey, EntryKind)> = previous
                .items()
                .enumerate()
                .map(|(index, item)| (item.name(), (previous.key(index), item.kind())))
                .collect();
            let by_index: Vec<RowKey> = items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    // Removal keeps keys unique if a changing folder reports
                    // one name twice.
                    match known.remove(item.name()) {
                        Some((key, kind)) if kind == item.kind() => key,
                        _ => self.own_key(index),
                    }
                })
                .collect();
            let indices = by_index
                .iter()
                .enumerate()
                .map(|(index, &key)| (key, narrow(index)))
                .collect();
            Arc::new(Keys { by_index, indices })
        });
        self.order = Some(Arc::new(Order { indices, positions }));
        self.keys = keys;
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        self.batches.iter().flat_map(|(_, items)| items.iter())
    }

    /// The entry at an arrival index below `len`.
    pub fn item(&self, index: usize) -> &Item {
        let batch = self.batches.partition_point(|(start, _)| *start <= index) - 1;
        let (start, items) = &self.batches[batch];
        &items[index - start]
    }

    pub fn key(&self, index: usize) -> RowKey {
        match &self.keys {
            Some(keys) => keys.by_index[index],
            None => self.own_key(index),
        }
    }

    fn own_key(&self, index: usize) -> RowKey {
        RowKey {
            listing: self.serial,
            entry: narrow(index),
        }
    }

    /// The arrival index displayed at a position below `len`.
    pub fn index_at(&self, position: usize) -> usize {
        match &self.order {
            Some(order) => order.indices[position] as usize,
            None => position,
        }
    }

    pub fn index_of(&self, key: RowKey) -> Option<usize> {
        match &self.keys {
            Some(keys) => keys.indices.get(&key).map(|&index| index as usize),
            None => (key.listing == self.serial && (key.entry as usize) < self.len)
                .then_some(key.entry as usize),
        }
    }

    pub fn position_of(&self, key: RowKey) -> Option<usize> {
        let index = self.index_of(key)?;
        Some(match &self.order {
            Some(order) => order.positions[index] as usize,
            None => index,
        })
    }
}

fn narrow(index: usize) -> u32 {
    u32::try_from(index).expect("a folder holds fewer than 2^32 entries")
}
