use pell_storage::history::{Plan, Record, Refusal, Retention};
use std::num::NonZeroU64;

const A: [u8; 16] = [1; 16];
const B: [u8; 16] = [2; 16];

fn charge(bytes: u64) -> NonZeroU64 {
    NonZeroU64::new(bytes).expect("fixture includes overhead")
}

fn record(lineage: [u8; 16], saved_seconds: u64, bytes: u64) -> Record {
    Record {
        lineage,
        saved_seconds,
        charge: charge(bytes),
    }
}

#[test]
fn defaults_keep_twenty_per_file_even_with_tied_times() {
    let policy = Retention::default();
    assert_eq!(policy.bytes.get(), 256 * 1024 * 1024);
    let mut records = vec![record(A, 1, 1); 21];
    records.insert(0, record(B, 1, 1));
    let plan = policy.cleanup(&records, 1);
    assert!(!plan.append);
    assert_eq!(
        plan.keep,
        std::iter::once(0).chain(2..22).collect::<Vec<_>>()
    );
}

#[test]
fn age_is_independent_of_commit_order_and_clock_rollback() {
    let now = 30 * 86_400;
    let records = [record(A, now + 1, 1), record(A, 0, 1), record(A, 1, 1)];
    let policy = Retention::default();
    assert_eq!(policy.cleanup(&records, now).keep, [0, 2]);
    assert!(policy.cleanup(&records, u64::MAX).keep.is_empty());
}

#[test]
fn remove_excess_per_file_before_charging_the_global_budget() {
    let policy = Retention {
        per_file: 1usize.try_into().expect("positive"),
        bytes: charge(4),
        ..Retention::default()
    };
    let records = [record(B, 0, 2), record(A, 1, 4), record(A, 2, 2)];
    assert_eq!(policy.cleanup(&records, 2).keep, [0, 2]);
    let plan = policy
        .capture(&records, 3, A, charge(3), b"ab", |i| {
            assert_eq!(i, 2);
            Ok::<_, ()>(b"a")
        })
        .expect("new snapshot");
    assert_eq!(
        plan,
        Plan {
            keep: vec![],
            append: true
        }
    );
}

#[test]
fn global_eviction_never_skips_an_older_large_record_to_fill_a_gap() {
    let policy = Retention {
        bytes: charge(u64::MAX),
        ..Retention::default()
    };
    let records = [record(A, 1, 1), record(B, 2, u64::MAX), record(A, 3, 1)];
    assert_eq!(policy.cleanup(&records, 3).keep, [2]);
    assert_eq!(policy.cleanup(&records[..2], 3).keep, [1]);
}

#[test]
fn compare_exact_consecutive_bytes_per_lineage_without_refreshing() {
    let mut records = Vec::new();
    let mut contents: Vec<&[u8]> = Vec::new();
    let policy = Retention::default();
    for (time, (lineage, text, append)) in [
        (A, "a", true),
        (B, "a", true),
        (A, "a", false),
        (A, "b", true),
        (A, "a", true),
        (A, "\u{feff}a", true),
        (A, "a\r\n", true),
        (A, "a\n", true),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = text.as_bytes();
        let entry = record(lineage, time as u64, 1 + bytes.len() as u64);
        let plan = policy
            .capture(
                &records,
                entry.saved_seconds,
                lineage,
                entry.charge,
                bytes,
                |i| Ok::<_, ()>(contents[i]),
            )
            .expect("fixture fits");
        assert_eq!(plan.append, append);
        assert_eq!(plan.keep.len(), records.len());
        if plan.append {
            records.push(entry);
            contents.push(bytes);
        }
    }
    assert_eq!(
        policy.cleanup(&records, 30 * 86_400).keep,
        [1, 2, 3, 4, 5, 6]
    );
}

#[test]
fn expired_duplicate_is_not_read_and_empty_text_still_costs_space() {
    let policy = Retention {
        bytes: charge(1),
        ..Retention::default()
    };
    let now = 30 * 86_400;
    let records = [record(A, 0, 1), record(B, now, 1)];
    let plan = policy.capture(
        &records,
        now,
        A,
        charge(1),
        b"",
        |_| -> Result<Vec<u8>, ()> { panic!("no live predecessor") },
    );
    assert_eq!(
        plan,
        Ok(Plan {
            keep: vec![],
            append: true
        })
    );
}

#[test]
fn failed_comparison_or_oversized_capture_returns_no_eviction_plan() {
    let policy = Retention {
        bytes: charge(4),
        ..Retention::default()
    };
    let records = [record(A, 1, 2)];
    let read = |_| Err::<Vec<u8>, _>("unavailable");
    assert_eq!(
        policy.capture(&records, 2, A, charge(2), b"x", read),
        Err(Refusal::Read("unavailable"))
    );
    assert_eq!(
        policy.capture(&records, 2, A, charge(5), b"abcd", read),
        Err(Refusal::TooLarge)
    );
}

#[test]
fn a_duplicate_evicted_by_a_lower_budget_is_captured_again() {
    let policy = Retention {
        bytes: charge(4),
        ..Retention::default()
    };
    let records = [record(A, 1, 3), record(B, 2, 3)];
    assert_eq!(policy.cleanup(&records, 3).keep, [1]);
    let plan = policy.capture(&records, 3, A, charge(3), b"aa", |i| {
        Ok::<_, ()>([b"aa", b"bb"][i])
    });
    assert_eq!(
        plan,
        Ok(Plan {
            keep: vec![],
            append: true
        })
    );
}

#[test]
fn replacing_a_large_entry_does_not_revive_an_evicted_older_one() {
    let policy = Retention {
        per_file: 1usize.try_into().expect("positive"),
        bytes: charge(4),
        ..Retention::default()
    };
    let records = [record(B, 1, 2), record(A, 2, 4)];
    assert_eq!(policy.cleanup(&records, 3).keep, [1]);
    let plan = policy.capture(&records, 3, A, charge(2), b"x", |i| {
        assert_eq!(i, 1);
        Ok::<_, ()>(b"abc")
    });
    assert_eq!(
        plan,
        Ok(Plan {
            keep: vec![],
            append: true
        })
    );
}
