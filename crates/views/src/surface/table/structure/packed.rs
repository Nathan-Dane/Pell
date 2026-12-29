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
        let mut ids = p.records.iter().copied().peekable();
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
            records: Arc::new(records),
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
            records: Arc::new(vec![6, 2, 3, 4, 0]),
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

    #[test]
    fn history_travel_after_eviction_restores_filtered_order_and_cursor() {
        use super::super::{Changes, HistoryCommand, TableEdit, TablePane};
        let mut history = Changes::default();
        let mut pane = TablePane::default();
        pane.set_selected(Some((3, 1)));
        let order = Arc::new(Order {
            sort: Some((0, super::super::super::Direction::Descending)),
            filter: Some((1, "keep".into())),
        });
        pane.projection = Some(Projection {
            order: order.clone(),
            stale: Stale::Data,
            records: Arc::new(vec![3, 1]),
            rows: vec![None, Some(1), None, Some(0)],
        });
        history.advance(&mut pane, Some((&TableEdit::DeleteColumn(0), (1, 0))));
        assert!(pane.projection.is_none());
        history.cache.intern(vec![0], 1);
        history.travel(&mut pane, HistoryCommand::Undo);
        let restored = pane.projection.as_ref().expect("retired projection");
        assert_eq!(restored.order, order);
        assert_eq!(restored.records.as_slice(), [3, 1]);
        assert_eq!(pane.cursor.selected, Some((3, 1)));
        history.travel(&mut pane, HistoryCommand::Redo);
        assert!(pane.projection.is_none());
        assert_eq!(pane.cursor.selected, Some((1, 0)));
        history.travel(&mut pane, HistoryCommand::Undo);
        history.advance(&mut pane, None);
        pane.projection = Some(Projection {
            order,
            stale: Stale::Current,
            records: Arc::new(vec![1, 3]),
            rows: vec![None, Some(0), None, Some(1)],
        });
        history.travel(&mut pane, HistoryCommand::Undo);
        let super::super::Change::Source(Some(saved)) = &history.steps[&1].change else {
            panic!("redo order")
        };
        let redo = Arc::downgrade(&saved.ranks);
        history.advance(&mut pane, None);
        assert!(redo.upgrade().is_none());
        assert_eq!(history.steps.len(), 1);
    }

    #[test]
    fn repeated_identity_orders_share_two_words() {
        let mut cache = Cache::default();
        let steps: Vec<_> = (0..50)
            .map(|_| {
                cache.pack(Projection {
                    rows: vec![None; 120_000],
                    records: Arc::new((0..120_000).collect()),
                    order: Arc::default(),
                    stale: Stale::Current,
                })
            })
            .collect();
        assert_eq!(steps[0].ranks.len(), 2);
        assert!(steps.iter().all(|p| Arc::ptr_eq(&p.ranks, &steps[0].ranks)));
    }
}
