use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn large_folder_is_read_one_batch_at_a_time() {
    const TOTAL: usize = 100_000;
    let (mut listing, reads) = synthetic(TOTAL, None);
    assert_eq!(reads.load(Ordering::Relaxed), 0);

    let mut seen = 0;
    loop {
        let (entries, rest) = match listing.next_batch(|| false) {
            Batch::Partial { entries, rest } => {
                assert_eq!(entries.len(), BATCH_LIMIT);
                (entries, Some(rest))
            }
            Batch::Complete(entries) => (entries, None),
            _ => panic!("the source neither fails nor cancels"),
        };
        for entry in entries {
            assert_eq!(entry.name, OsString::from(seen.to_string()));
            seen += 1;
        }
        // Nothing is read ahead of the batch in hand.
        assert_eq!(reads.load(Ordering::Relaxed), seen);
        match rest {
            Some(rest) => listing = rest,
            None => break,
        }
    }
    assert_eq!(seen, TOTAL);
    assert_closed(&reads);
}

#[test]
fn a_full_last_batch_needs_one_more_step_to_complete() {
    let (listing, reads) = synthetic(BATCH_LIMIT, None);
    let Batch::Partial { entries, rest } = listing.next_batch(|| false) else {
        panic!("a full batch cannot know that the folder ended");
    };
    assert_eq!(entries.len(), BATCH_LIMIT);
    assert!(matches!(rest.next_batch(|| false), Batch::Complete(last) if last.is_empty()));
    assert_closed(&reads);
}

#[test]
fn cancellation_stops_before_the_next_read_and_closes_the_folder() {
    for allowed in [0, 3] {
        let (listing, reads) = synthetic(BATCH_LIMIT, None);
        let progress = Arc::clone(&reads);
        let batch = listing.next_batch(|| progress.load(Ordering::Relaxed) == allowed);
        drop(progress);
        assert!(matches!(batch, Batch::Cancelled));
        assert_eq!(reads.load(Ordering::Relaxed), allowed);
        assert_closed(&reads);
    }
}

#[test]
fn failure_keeps_earlier_entries_and_never_looks_complete() {
    let (listing, reads) = synthetic(10, Some(2));
    let Batch::Failed { entries, error } = listing.next_batch(|| false) else {
        panic!("the third read fails");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted);
    assert_eq!(reads.load(Ordering::Relaxed), 3);
    assert_closed(&reads);
}

/// Count reads as they happen. The listing holds the only other reference.
fn synthetic(total: usize, fail_at: Option<usize>) -> (Listing, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&reads);
    let entries = (0..total).map(move |index| {
        counter.fetch_add(1, Ordering::Relaxed);
        if fail_at == Some(index) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        let name = OsString::from(index.to_string());
        Ok(Entry {
            path: Path::new("folder").join(&name),
            name,
            kind: Kind::File,
        })
    });
    let listing = Listing {
        entries: Box::new(entries),
    };
    (listing, reads)
}

fn assert_closed(reads: &Arc<AtomicUsize>) {
    assert_eq!(Arc::strong_count(reads), 1, "the source is still held");
}
