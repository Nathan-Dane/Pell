use super::{listing::Listing, work::LoadSource, *};
use pell_actions::browse::{FixtureEntry, FixtureFolder, FolderBatch};
use std::cell::Cell;

const DEPTH: usize = 2000;

/// The stack leaves about 130 bytes for each level, so one call per level
/// would overflow it.
#[test]
fn a_deep_tree_refreshes_and_filters_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(deep_tree)
        .expect("start a thread")
        .join()
        .expect("deep tree");
}

fn settle(browser: &mut Browser) {
    while let Some(work) = browser.next_work() {
        browser.deliver(work.run());
    }
}

fn deep_tree() {
    // Every folder holds one folder, and the deepest holds one file. Whole
    // paths of these names would take about 500 MB if every listing kept one.
    let long = format!("deeper{}", "x".repeat(249));
    let mut browser = Browser::new(BrowseFiles::fixture(move |names| {
        let (name, kind) = if names.len() == DEPTH {
            ("last.md", EntryKind::File)
        } else {
            (long.as_str(), EntryKind::Folder)
        };
        Ok(FixtureFolder::new(std::iter::once(Ok(FixtureEntry {
            name: name.into(),
            kind,
        }))))
    }));
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some("/Engadin".into())));
    settle(&mut browser);
    for depth in 0..DEPTH {
        let target = browser.row(depth).expect("deepest folder").target;
        assert!(browser.toggle(&target));
        settle(&mut browser);
    }

    browser.refresh();
    let paths: Vec<_> = browser
        .queue
        .iter()
        .map(|queued| match &queued.job {
            StorageJob::Load(Load {
                source: LoadSource::Open(path),
                ..
            }) => path.clone(),
            _ => panic!("a refresh only opens folders"),
        })
        .collect();
    assert_eq!(paths.len(), DEPTH + 1);
    for pair in paths.windows(2) {
        assert!(pair[1].shares(&pair[0]), "names were copied");
    }
    assert_eq!(paths[DEPTH].components().len(), DEPTH);
    settle(&mut browser);
    assert_eq!(browser.count(), DEPTH + 1);
    // The entries of every retained listing share those names as well.
    let tree = browser.tree.as_ref().expect("location");
    for (depth, path) in paths[..DEPTH].iter().enumerate() {
        let spot = browser.row(depth).expect("folder").target.spot;
        let listed = tree.item(spot).and_then(Item::folder);
        assert!(listed.expect("listed folder").shares(path));
    }
    drop(paths);

    // A replaced query stops its job, and only the folders match the next one.
    browser.set_filter("last");
    let replaced = browser.next_work().expect("filter");
    browser.set_filter("deeper");
    let replaced = replaced.run();
    assert!(matches!(replaced.done, Done::Filtered(None)));
    assert!(!browser.deliver(replaced));
    settle(&mut browser);
    assert_eq!(browser.count(), DEPTH);
    let deepest = browser.row(DEPTH - 1).expect("deepest folder");
    assert_eq!(deepest.expanded, Some(false));

    // The file keeps every folder that leads to it, even inside a closed one.
    browser.set_filter("");
    let top = browser.row(0).expect("top folder").target;
    assert!(browser.toggle(&top));
    assert_eq!(browser.count(), 1);
    browser.set_filter("last");
    settle(&mut browser);
    assert_eq!(browser.count(), DEPTH + 1);
    for (depth, row) in browser.rows(0..DEPTH).enumerate() {
        assert_eq!(usize::from(row.depth), depth);
        assert_eq!(row.expanded, Some(true));
        assert_eq!((row.place, row.siblings), (0, 1));
    }
    let last = browser.row(DEPTH).expect("last match");
    assert_eq!((last.label, usize::from(last.depth)), ("last.md", DEPTH));
    assert_eq!((last.place, last.siblings), (0, 1));
    let file = browser.resolve_file(&last.target).expect("listed file");
    assert_eq!(file.components().len(), DEPTH + 1);

    // Clearing restores the closed folder, and opening it shows every level.
    browser.set_filter("");
    assert_eq!(browser.count(), 1);
    assert!(browser.toggle(&top));
    assert_eq!(browser.count(), DEPTH + 1);
}

const BASE: RowKey = RowKey {
    listing: 0,
    entry: 0,
};
const ENTRIES: usize = 3000;

fn listed(serial: usize, entries: Vec<FixtureEntry>) -> Listing {
    let mut listing = Listing::new(serial.try_into().expect("small serial"));
    let files =
        BrowseFiles::fixture(move |_| Ok(FixtureFolder::new(entries.clone().into_iter().map(Ok))));
    let root = files.open("/Engadin".into()).expect("scripted root");
    let mut reader = root.folder().list().expect("scripted folder");
    loop {
        match reader.next_batch(|| false) {
            FolderBatch::Partial { entries, rest } => {
                listing.append(entries);
                reader = rest;
            }
            FolderBatch::Complete(entries) => {
                listing.append(entries);
                break;
            }
            _ => panic!("the script reads to its end"),
        }
    }
    listing.arrange(None);
    listing
}

/// One folder of matches that arrive out of order.
fn wide() -> Filter {
    let entries = (0..ENTRIES)
        .map(|entry| FixtureEntry {
            name: format!("note {:04}", entry * 7 % ENTRIES).into(),
            kind: EntryKind::File,
        })
        .collect();
    Filter {
        base: BASE,
        query: "note".into(),
        listings: HashMap::from([(BASE, listed(1, entries))]),
        cancel: Arc::default(),
    }
}

/// Folders inside each other, where only the innermost entry matches.
fn deep() -> Filter {
    let mut listings = HashMap::new();
    let mut folder = BASE;
    for level in 1..=ENTRIES {
        let (name, kind) = if level == ENTRIES {
            ("note", EntryKind::File)
        } else {
            ("folder", EntryKind::Folder)
        };
        let name = name.into();
        let listing = listed(level, vec![FixtureEntry { name, kind }]);
        let inside = listing.key(0);
        listings.insert(folder, listing);
        folder = inside;
    }
    Filter {
        base: BASE,
        query: "note".into(),
        listings,
        cancel: Arc::default(),
    }
}

/// Run a filter that is cancelled at one of its checks, and count the checks.
fn cancel_at(filter: Filter, check: usize) -> (Option<Projection>, usize) {
    let checks = Cell::new(0);
    let result = filter.run_unless(|| {
        checks.set(checks.get() + 1);
        checks.get() == check
    });
    (result, checks.get())
}

#[test]
fn a_filter_stops_in_the_middle_of_every_pass() {
    // A wide folder is matched, numbered and indexed. A deep tree is also left
    // again level by level. Each pass takes one step for every entry.
    for (make, passes) in [(wide as fn() -> Filter, 3), (deep as fn() -> Filter, 4)] {
        let (complete, checks) = cancel_at(make(), usize::MAX);
        assert_eq!(complete.expect("not cancelled").hits.len(), ENTRIES);
        assert!(
            checks >= (passes * ENTRIES).div_ceil(1024),
            "{checks} checks"
        );
        for check in 1..=checks {
            let (stopped, seen) = cancel_at(make(), check);
            assert!(stopped.is_none(), "check {check} was ignored");
            assert_eq!(seen, check);
        }
    }

    // Checking changes neither the order nor the numbering.
    let filter = wide();
    let listing = filter.listings[&BASE].clone();
    let shown = filter.run_unless(|| false).expect("not cancelled");
    assert_eq!(shown.folders, [BASE]);
    for (place, hit) in shown.hits.iter().enumerate() {
        assert_eq!(listing.item(hit.index).label, format!("note {place:04}"));
        assert_eq!((hit.place, hit.siblings), (place, ENTRIES));
        assert_eq!(shown.rows[&hit.key], place);
    }
}

fn mixed_browser() -> Browser {
    use EntryKind::{File, Folder, Link};
    let mut browser = Browser::new(BrowseFiles::fixture(|names| {
        let entries = if names.is_empty() {
            vec![("zX", Folder), ("Ax", File), ("cx", Link), ("Bx", Folder)]
        } else {
            vec![("ex", File), ("Fx", Folder), ("Dx", File)]
        };
        Ok(FixtureFolder::new(entries.into_iter().map(
            |(name, kind)| {
                Ok(FixtureEntry {
                    name: name.into(),
                    kind,
                })
            },
        )))
    }));
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some("/Engadin".into())));
    settle(&mut browser);
    browser
}

fn labels(browser: &Browser) -> Vec<&str> {
    browser
        .rows(0..browser.count())
        .map(|row| row.label)
        .collect()
}

#[test]
fn folders_first_preserves_expansion_and_identity_across_a_pending_load_and_back() {
    let mut browser = mixed_browser();
    assert_eq!(labels(&browser), ["Ax", "Bx", "cx", "zX"]);
    let file = browser.row(0).expect("Ax").target;
    let folder = browser.row(1).expect("Bx").target;
    assert!(browser.toggle(&folder));
    let pending = browser.next_work().expect("listing").run();
    browser.set_folders_first(true);
    assert!(browser.deliver(pending));
    assert_eq!(labels(&browser), ["Bx", "Fx", "Dx", "ex", "zX", "Ax", "cx"]);
    let child = browser.row(2).expect("Dx").target;
    assert!(browser.focus(&child) && browser.select(&file));
    browser.set_folders_first(false);
    assert_eq!(labels(&browser), ["Ax", "Bx", "Dx", "ex", "Fx", "cx", "zX"]);
    assert_eq!(browser.focused_row(), Some(2));
    assert_eq!(browser.selected_row(), Some(0));
    assert!(browser.next_work().is_none());

    assert!(browser.enter(&folder));
    settle(&mut browser);
    browser.set_folders_first(true);
    assert!(browser.back());
    let check_restored = |browser: &Browser| {
        assert_eq!(labels(browser), ["Bx", "Fx", "Dx", "ex", "zX", "Ax", "cx"]);
        assert_eq!(browser.focused_row(), Some(2));
        assert_eq!(browser.selected_row(), Some(5));
        assert!(browser.resolve_file(&child).is_some());
        assert!(browser.resolve_file(&file).is_some());
    };
    check_restored(&browser);
    settle(&mut browser);
    check_restored(&browser);
}

#[test]
fn folders_first_rematches_closed_folders_and_rejects_late_filter_results() {
    let mut browser = mixed_browser();
    let folder = browser.row(1).expect("Bx").target;
    assert!(browser.toggle(&folder));
    settle(&mut browser);
    assert!(browser.toggle(&folder));
    browser.set_filter("x");
    settle(&mut browser);
    let child = browser.row(4).expect("Fx").target;
    assert!(browser.focus(&child) && browser.select(&child));
    browser.set_folders_first(true);
    assert!(browser.is_filter_pending());
    let late = browser.next_work().expect("filter").run();
    browser.set_folders_first(false);
    assert!(!browser.deliver(late));
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Ax", "Bx", "Dx", "ex", "Fx", "cx", "zX"]);
    browser.set_folders_first(true);
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Bx", "Fx", "Dx", "ex", "zX", "Ax", "cx"]);
    assert_eq!(browser.focused_row(), Some(1));
    assert_eq!(browser.selected_row(), Some(1));
    assert!(browser.focus(&child));
    browser.set_filter("");
    assert_eq!(labels(&browser), ["Bx", "zX", "Ax", "cx"]);
}

#[test]
fn restored_grouping_skips_rebuilding_unchanged_rows() {
    let mut browser = mixed_browser();
    let tree = browser.tree.as_mut().expect("picked folder");
    assert!(!tree.set_folders_first(false));
    assert!(tree.set_folders_first(true));
    assert!(!tree.set_folders_first(true));
}
