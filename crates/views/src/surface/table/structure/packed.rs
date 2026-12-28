//! Only forward ranks belong in undo metadata. The weak interner never
//! extends their lifetime and can be dropped without invalidating history.
use super::super::order::{Order, Stale};
use super::{Arc, Projection};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Weak,
};

const CACHE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<u64, Weak<Vec<u32>>>,
    charged: usize,
}

pub(super) struct Packed {
    order: Arc<Order>,
    stale: Stale,
    rows: usize,
    ranks: Arc<Vec<u32>>,
}

// Record ids fit comfortably below the run marker by the editable byte bound.
// A run stores its start and length. Singletons need just one word.
const RUN: u32 = 1 << 31;
const _: () = assert!(pell_actions::EDITABLE_LIMIT < RUN as usize - 1);

impl Cache {
    fn intern(&mut self, words: Vec<u32>, limit: usize) -> Arc<Vec<u32>> {
        let mut hash = DefaultHasher::new();
        words.hash(&mut hash);
        let key = hash.finish();
        if let Some(old) = self.entries.get(&key).and_then(Weak::upgrade)
            && *old == words[..]
        {
            return old;
        }
        let ranks: Arc<Vec<u32>> = words.into();
        // Charge the entire indexed payload plus conservative per-entry overhead.
        let charge = ranks.capacity() * 4 + 128;
        if self.charged + charge > limit {
            *self = Self::default();
        }
        if charge <= limit {
            self.entries.insert(key, Arc::downgrade(&ranks));
            self.charged += charge;
        }
        ranks
    }

    pub(super) fn pack(&mut self, p: Projection) -> Packed {
        let mut words = Vec::new();
        let mut ids = p.records.into_iter().peekable();
        while let Some(first) = ids.next() {
            let mut end = first + 1;
            while ids.next_if_eq(&end).is_some() {
                end += 1;
            }
            if end == first + 1 {
                words.push(first as u32);
            } else {
                words.extend([RUN | first as u32, (end - first) as u32]);
            }
        }
        Packed {
            order: p.order,
            stale: p.stale,
            rows: p.rows.len(),
            ranks: self.intern(words, CACHE_BYTES),
        }
    }
}

impl Packed {
    pub(super) fn restore(self) -> Projection {
        let mut rows = vec![None; self.rows];
        let mut records = Vec::new();
        let mut words = self.ranks.iter().copied();
        while let Some(word) = words.next() {
            let start = (word & !RUN) as usize;
            let len = if word & RUN == 0 {
                1
            } else {
                words.next().expect("paired rank run") as usize
            };
            for id in start..start + len {
                records.push(id);
            }
        }
        for (rank, &id) in records.iter().enumerate() {
            rows[id] = Some(rank);
        }
        Projection {
            rows,
            records,
            order: self.order,
            stale: self.stale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_filtered_ranks_outlive_eviction_but_not_history() {
        let mut cache = Cache::default();
        let make = || Projection {
            rows: vec![None; 8],
            records: vec![6, 2, 3, 4, 0],
            order: Arc::new(Order {
                filter: Some((1, "x".into())),
                sort: Some((0, super::super::super::Direction::Descending)),
            }),
            stale: Stale::Data,
        };
        let a = cache.pack(make());
        let b = cache.pack(make());
        assert!(Arc::ptr_eq(&a.ranks, &b.ranks));
        let weak = Arc::downgrade(&a.ranks);
        cache.intern(vec![42], 1);
        assert!(cache.entries.is_empty());
        let p = a.restore();
        assert_eq!(p.records, make().records);
        assert_eq!(
            p.rows,
            [
                Some(4),
                None,
                Some(1),
                Some(2),
                Some(3),
                None,
                Some(0),
                None
            ]
        );
        assert_eq!(p.order, make().order);
        assert!(matches!(p.stale, Stale::Data));
        drop(b);
        assert!(weak.upgrade().is_none());
    }
}
