use super::{work::LoadSource, *};
use pell_actions::browse::{FolderReader, ListedEntry};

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
    // Every folder holds one folder, and the deepest holds one file.
    let mut browser = Browser::new(BrowseFiles::fixture(|names| {
        let (name, kind) = if names.len() == DEPTH {
            ("last.md", EntryKind::File)
        } else {
            ("deeper", EntryKind::Folder)
        };
        Ok(FolderReader::fixture(std::iter::once(Ok(ListedEntry {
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
                source: LoadSource::Open(_, path),
                ..
            }) => path,
            _ => panic!("a refresh only opens folders"),
        })
        .collect();
    assert_eq!(paths.len(), DEPTH + 1);
    for pair in paths.windows(2) {
        assert!(pair[1].shares(pair[0]), "names were copied");
    }
    assert_eq!(paths[DEPTH].components().len(), DEPTH);
    settle(&mut browser);
    assert_eq!(browser.count(), DEPTH + 1);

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
