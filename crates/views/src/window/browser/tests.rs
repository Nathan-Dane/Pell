use super::{work::LoadSource, *};
use pell_actions::browse::{FolderReader, ListedEntry};

#[test]
fn a_deep_refresh_queues_shared_paths() {
    const DEPTH: usize = 500;
    // Every folder holds one folder, whatever its path.
    let mut browser = Browser::new(BrowseFiles::fixture(|_| {
        Ok(FolderReader::fixture(std::iter::once(Ok(ListedEntry {
            name: "deeper".into(),
            kind: EntryKind::Folder,
        }))))
    }));
    let settle = |browser: &mut Browser| {
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
    };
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
}
