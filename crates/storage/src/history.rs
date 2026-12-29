//! Retention for verified, immutable snapshots in ordinary version history.
//!
//! The caller supplies one bounded inventory in commit order, oldest first.
//! Unknown objects, drafts, displaced originals and unresolved attempts never
//! enter this inventory. A plan describes only this inventory and grants no
//! authority to remove files.

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod store;

use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroU64, NonZeroUsize};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Retention {
    pub per_file: NonZeroUsize,
    pub days: NonZeroU32,
    pub bytes: NonZeroU64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            per_file: NonZeroUsize::new(20).expect("positive version count"),
            days: NonZeroU32::new(30).expect("positive day count"),
            bytes: NonZeroU64::new(256 * 1024 * 1024).expect("positive byte budget"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    /// Opaque file history identity, independent of the current path.
    pub lineage: [u8; 16],
    pub saved_seconds: u64,
    /// Total storage charge including record overhead, even for empty text.
    pub charge: NonZeroU64,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Plan {
    /// Indices into the supplied inventory in commit order.
    pub keep: Vec<usize>,
    /// False for cleanup and for a duplicate of the latest surviving snapshot.
    pub append: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Refusal<E> {
    TooLarge,
    Read(E),
}

impl Retention {
    fn expired(self, record: &Record, now: u64) -> bool {
        now.saturating_sub(record.saved_seconds) >= u64::from(self.days.get()) * 86_400
    }

    pub fn cleanup(self, records: &[Record], now: u64) -> Plan {
        self.plan(
            records,
            (0..records.len())
                .rev()
                .filter(|&i| !self.expired(&records[i], now)),
            None,
        )
    }

    /// Compare only the newest surviving snapshot of this lineage. Read its
    /// verified bytes on demand so the rest of the inventory needs no text.
    /// A duplicate keeps its original age and position.
    pub fn capture<B: AsRef<[u8]>, E>(
        self,
        records: &[Record],
        now: u64,
        lineage: [u8; 16],
        charge: NonZeroU64,
        bytes: &[u8],
        read: impl FnOnce(usize) -> Result<B, E>,
    ) -> Result<Plan, Refusal<E>> {
        if charge > self.bytes {
            return Err(Refusal::TooLarge);
        }
        // A reduced budget can evict an otherwise identical snapshot.
        // Capture must give the same result as cleaning up first.
        let survivors = self.cleanup(records, now);
        let latest = survivors
            .keep
            .iter()
            .copied()
            .rfind(|&i| records[i].lineage == lineage);
        if let Some(index) = latest
            && read(index).map_err(Refusal::Read)?.as_ref() == bytes
        {
            return Ok(survivors);
        }
        Ok(self.plan(
            records,
            survivors.keep.into_iter().rev(),
            Some((lineage, charge)),
        ))
    }

    fn plan(
        self,
        records: &[Record],
        newest_first: impl Iterator<Item = usize>,
        incoming: Option<([u8; 16], NonZeroU64)>,
    ) -> Plan {
        let mut counts = HashMap::new();
        let mut remaining = self.bytes.get();
        if let Some((lineage, charge)) = incoming {
            remaining -= charge.get();
            counts.insert(lineage, 1);
        }

        let mut keep = Vec::new();
        for index in newest_first {
            let record = &records[index];
            let count = counts.entry(record.lineage).or_insert(0);
            if *count == self.per_file.get() {
                continue;
            }
            // Evict oldest first. Skipping a large record to keep older small
            // ones would change that order.
            let Some(left) = remaining.checked_sub(record.charge.get()) else {
                break;
            };
            remaining = left;
            *count += 1;
            keep.push(index);
        }
        keep.reverse();
        Plan {
            keep,
            append: incoming.is_some(),
        }
    }
}
