use pell_views::presentation::gallery_find::{
    Focus, Summary,
    progress::{Example, Phase, Presentation},
};

fn open(example: &mut Example) {
    let intent = example.view().open_from_reading();
    assert_eq!(
        example.activate(intent).expect("open Find").focus,
        Some(Focus::QuickQuery)
    );
}

fn query(example: &mut Example, input: &str) {
    let target = example.view().target();
    assert!(example.set_query(&target, input));
}

fn finish(example: &mut Example) {
    for _ in 0..12 {
        let Some(work) = example.work() else {
            break;
        };
        assert!(example.deliver(work.scan()));
    }
    assert!(example.work().is_none());
}

#[test]
fn partial_matches_cross_chunks_and_remain_navigable_at_the_cap() {
    let mut example = Example::default();
    open(&mut example);
    query(&mut example, " TIDE ");
    assert_eq!(example.progress().phase, Phase::Searching);
    assert_eq!(example.progress().scanned, 0);

    let work = example.work().expect("first batch");
    let duplicate = example.work().expect("same batch").scan();
    assert!(example.deliver(work.scan()));
    assert!(!example.deliver(duplicate));
    let boundary = example.progress().scanned;
    let view = example.view();
    assert!(view.partial());
    let ranges: Vec<_> = view.hits().map(|hit| hit.range).collect();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[1], boundary - 2..boundary + 2);
    let previous = view.previous().expect("last available match");
    let reveal = example.activate(previous).expect("select").reveal;
    assert_eq!(reveal, Some(boundary - 2));
    let results = example.view().results().expect("show results");
    assert_eq!(
        example.activate(results).expect("show results").focus,
        Some(Focus::ResultsQuery)
    );

    finish(&mut example);
    assert_eq!(example.progress().phase, Phase::Limited);
    assert!(example.progress().scanned < example.progress().total);
    assert_eq!(example.view().query(), " TIDE ");
    assert_eq!(
        example.view().summary(),
        Summary::Matches {
            count: 80,
            current: Some(2),
        }
    );
    assert!(example.view().partial());
    let view = example.view();
    let ranges: Vec<_> = view.hits().map(|hit| hit.range).collect();
    assert!(ranges.windows(2).all(|pair| pair[0].end <= pair[1].start));
}

#[test]
fn cancelled_replaced_and_foreign_work_cannot_update_the_visible_query() {
    let mut example = Example::default();
    open(&mut example);
    query(&mut example, "tide");
    let first = example.work().expect("first batch").scan();
    assert!(example.deliver(first));
    let late = example.work().expect("next batch").scan();
    assert!(example.cancel());
    assert_eq!(example.progress().phase, Phase::Cancelled);
    assert_eq!(example.view().hits().count(), 2);
    assert!(example.work().is_none());
    assert!(!example.deliver(late));

    query(&mut example, "tide");
    let stale = example.work().expect("restarted batch").scan();
    query(&mut example, "station closed");
    assert!(!example.deliver(stale));
    let mut other = Example::default();
    open(&mut other);
    query(&mut other, "station closed");
    assert!(!example.deliver(other.work().expect("other example").scan()));
    finish(&mut example);
    assert_eq!(example.progress().phase, Phase::Complete);
    assert_eq!(example.progress().scanned, example.progress().total);
    assert_eq!(example.view().hits().count(), 1);
    assert!(!example.view().partial());

    query(&mut example, "missing");
    finish(&mut example);
    assert_eq!(example.view().summary(), Summary::NoMatches);
    query(&mut example, "tide");
    let late = example.work().expect("batch before closing").scan();
    let close = example.view().close().expect("close Find");
    assert!(example.activate(close).is_some());
    assert!(!example.deliver(late));
}

#[test]
fn raw_inspection_and_unwrapped_text_share_bytes_and_reading_position() {
    let mut example = Example::default();
    open(&mut example);
    query(&mut example, "sensor");
    let first = example.work().expect("first batch").scan();
    assert!(example.deliver(first));
    let next = example.view().next().expect("sensor match");
    let anchor = example
        .activate(next)
        .expect("reveal")
        .reveal
        .expect("offset");
    let original = example.view().text();
    assert!(original.lines().any(|line| line.len() > 32 * 1024));

    let old_report = example.begin_viewport_report();
    assert_eq!(example.set_presentation(Presentation::Raw), anchor);
    assert!(!example.record_anchor(&old_report, 0));
    let (start, bytes) = example.raw_page();
    assert!((start..start + bytes.len()).contains(&anchor));
    assert_eq!(bytes, &original.as_bytes()[start..start + bytes.len()]);
    assert!(bytes.windows(2).any(|pair| pair == b"\r\n"));
    assert_eq!(example.set_presentation(Presentation::Unwrapped), anchor);
    assert_eq!(example.view().anchor(), anchor);
    assert_eq!(example.view().text().as_bytes(), original.as_bytes());
    assert_eq!(example.view().query(), "sensor");
    assert!(example.view().hits().any(|hit| hit.current));
    finish(&mut example);
    assert_eq!(example.view().anchor(), anchor);
    assert!(example.view().hits().any(|hit| hit.current));
}

#[test]
fn restarting_from_the_cancelled_control_reuses_the_query_and_retires_old_batches() {
    let mut example = Example::default();
    open(&mut example);
    query(&mut example, "tide");
    assert!(!example.restart());
    assert!(example.deliver(example.work().expect("first batch").scan()));
    let late = example.work().expect("second batch").scan();
    assert!(example.cancel());
    let results = example.view().results().expect("open Results");
    assert!(example.activate(results).is_some());
    assert_eq!(example.view().hits().count(), 2);

    assert!(example.restart());
    assert_eq!(example.view().query(), "tide");
    assert_eq!(example.progress().phase, Phase::Searching);
    assert_eq!(example.progress().scanned, 0);
    assert_eq!(example.view().hits().count(), 0);
    assert!(!example.deliver(late));
    assert!(example.deliver(example.work().expect("new first batch").scan()));
    assert_eq!(example.view().hits().count(), 2);

    let close = example.view().close().expect("close Find");
    assert!(example.activate(close).is_some());
    assert!(!example.restart());
    assert!(example.work().is_none());
}
