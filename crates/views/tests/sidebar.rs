use pell_actions::browse::{BrowseFiles, FixtureEntry, FixtureFolder};
use pell_views::{
    icon::Icon,
    operations::OpenId,
    presentation::sidebar::{
        ActiveState, BrowseError, Destination, EntryKind, FolderPage, FolderState, Move, Operation,
        Preview, Reason, Row, Target,
    },
    window::browser::{Browser, MoveWalk, PlaceTarget, Reply, Work},
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const FILE: EntryKind = EntryKind::File;
const FOLDER: EntryKind = EntryKind::Folder;

/// A disk that a test can change between listings.
#[derive(Clone, Default)]
struct Disk(Arc<Mutex<HashMap<Vec<OsString>, Script>>>);

#[derive(Clone)]
enum Script {
    Entries(Vec<FixtureEntry>),
    /// Entries, then an error before the end.
    Partial(Vec<FixtureEntry>, BrowseError),
    Refused(BrowseError),
}

impl Disk {
    fn set(&self, folder: &[&str], script: Script) {
        let folder = folder.iter().map(OsString::from).collect();
        self.0.lock().expect("disk").insert(folder, script);
    }

    fn put(&self, folder: &[&str], entries: &[(&str, EntryKind)]) {
        self.set(folder, Script::Entries(listed(entries)));
    }

    /// A browser that has picked this disk and requested nothing else.
    fn browse(&self) -> Browser {
        let disk = self.clone();
        let mut browser = Browser::new(BrowseFiles::fixture(move |names| {
            let script = disk.0.lock().expect("disk").get(names).cloned();
            match script {
                Some(Script::Entries(entries)) => {
                    Ok(FixtureFolder::new(entries.into_iter().map(Ok)))
                }
                Some(Script::Partial(entries, error)) => Ok(FixtureFolder::new(
                    entries.into_iter().map(Ok).chain([Err(error)]),
                )),
                Some(Script::Refused(error)) => Err(error),
                None => Err(BrowseError::Missing),
            }
        }));
        pick(&mut browser, "/Engadin");
        browser
    }
}

fn listed(entries: &[(&str, EntryKind)]) -> Vec<FixtureEntry> {
    entries
        .iter()
        .map(|(name, kind)| FixtureEntry {
            name: name.into(),
            kind: *kind,
        })
        .collect()
}

fn many(count: usize) -> Vec<FixtureEntry> {
    // Descending, so that arrival order and name order differ everywhere.
    (0..count)
        .rev()
        .map(|index| FixtureEntry {
            name: format!("{index:06}.md").into(),
            kind: FILE,
        })
        .collect()
}

fn pick(browser: &mut Browser, path: &str) {
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some(PathBuf::from(path))));
}

/// Run one job, as a worker would.
fn step(browser: &mut Browser) -> bool {
    let Some(work) = browser.next_work() else {
        return false;
    };
    browser.deliver(work.run());
    true
}

fn settle(browser: &mut Browser) {
    while step(browser) {}
}

fn labels(browser: &Browser) -> Vec<&str> {
    browser
        .rows(0..browser.count())
        .map(|row| row.label)
        .collect()
}

fn row<'a>(browser: &'a Browser, label: &str) -> Row<'a> {
    browser
        .rows(0..browser.count())
        .find(|row| row.label == label)
        .expect("displayed row")
}

fn target(browser: &Browser, label: &str) -> Target {
    row(browser, label).target
}

fn toggle(browser: &mut Browser, label: &str) {
    let target = target(browser, label);
    assert!(browser.toggle(&target));
}

fn focused(browser: &Browser) -> Option<&str> {
    Some(browser.row(browser.focused_row()?)?.label)
}

/// Transport holds Route and Timetable.csv. Route holds Pass.md.
fn engadin() -> (Disk, Browser) {
    let disk = Disk::default();
    disk.put(
        &[],
        &[("Transport", FOLDER), ("lake.md", FILE), ("Huts.csv", FILE)],
    );
    disk.put(
        &["Transport"],
        &[("Timetable.csv", FILE), ("Route", FOLDER)],
    );
    disk.put(&["Transport", "Route"], &[("Pass.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    (disk, browser)
}

fn collapse(browser: &mut Browser) -> bool {
    use pell_views::window::{HostInput, WindowSessions};
    let mut window = WindowSessions::empty();
    *window.browser_mut() = std::mem::take(browser);
    let call = window.capture_collapse(1).expect("current folder");
    let summary = window
        .collapse_all(call, 1, Some(HostInput::Idle))
        .expect("live option");
    *browser = std::mem::take(window.browser_mut());
    assert_eq!(
        summary.focused,
        browser
            .focused_row()
            .and_then(|i| browser.row(i))
            .map(|row| row.target.key().id())
    );
    summary.changed
}

#[test]
fn work_and_replies_can_cross_to_a_worker() {
    fn send<T: Send + 'static>() {}
    send::<Work>();
    send::<Reply>();
}

#[test]
fn only_the_latest_picker_answer_authorizes_a_root() {
    let disk = Disk::default();
    disk.put(&[], &[]);
    let mut browser = disk.browse();
    settle(&mut browser);
    assert_eq!(browser.location().expect("location").label, "Engadin");
    assert_eq!(browser.state(), Some(FolderState::Ready));
    assert_eq!(browser.count(), 0);

    let old = browser.begin_choice();
    let new = browser.begin_choice();
    assert!(!browser.is_current_picker(&old));
    assert!(browser.is_current_picker(&new));
    assert!(!browser.finish_choice(old, Some("/Old".into())));
    assert!(!browser.finish_choice(new, None));
    assert!(browser.next_work().is_none());
    assert_eq!(browser.location().expect("location").label, "Engadin");

    // A folder that cannot be opened leaves the current one in place.
    let mut native = Browser::default();
    let missing = std::env::temp_dir().join("pell-no-such-folder/below");
    let picker = native.begin_choice();
    assert!(native.finish_choice(picker, Some(missing)));
    settle(&mut native);
    assert_eq!(native.choice_error(), Some(BrowseError::Missing));
    assert!(native.location().is_none());
    let picker = native.begin_choice();
    assert!(!native.finish_choice(picker, None));
    assert_eq!(native.choice_error(), Some(BrowseError::Missing));
}

#[test]
fn a_new_picker_retires_queued_and_running_opens_even_when_cancelled() {
    fn check(mut browser: Browser, path: PathBuf, held: bool, cancel_first: bool) {
        let before = browser.location().map(|location| location.label);
        let first = browser.begin_choice();
        assert!(browser.finish_choice(first, Some(path)));
        let reply = held.then(|| browser.next_work().expect("open root").run());
        let second = browser.begin_choice();
        assert!(!browser.is_opening());

        let deliver_old = |browser: &mut Browser| {
            if let Some(reply) = reply {
                assert!(!browser.deliver(reply));
            }
            // Queued work may need releasing, but must never change the display.
            while let Some(work) = browser.next_work() {
                assert!(!browser.deliver(work.run()));
            }
        };
        if cancel_first {
            assert!(!browser.finish_choice(second, None));
            deliver_old(&mut browser);
        } else {
            deliver_old(&mut browser);
            assert!(browser.is_current_picker(&second));
            assert!(!browser.finish_choice(second, None));
        }
        assert_eq!(browser.location().map(|location| location.label), before);
        assert_eq!(browser.choice_error(), None);
    }

    for held in [false, true] {
        for cancel_first in [false, true] {
            check(engadin().1, "/Other".into(), held, cancel_first);
            // A regular file cannot open as a folder.
            check(
                Browser::default(),
                std::env::current_exe().expect("test binary"),
                held,
                cancel_first,
            );
        }
    }
}

#[test]
fn cancelling_preserves_the_filtered_tree_and_its_pending_listing() {
    let (disk, mut browser) = engadin();
    let transport = target(&browser, "Transport");
    assert!(browser.enter(&transport));
    settle(&mut browser);
    browser.set_filter("time");
    settle(&mut browser);
    let timetable = target(&browser, "Timetable.csv");
    assert!(browser.focus(&timetable));
    disk.put(
        &["Transport"],
        &[("Timetable.csv", FILE), ("Times.md", FILE)],
    );
    browser.refresh();
    let listing = browser.next_work().expect("refresh").run();
    let picker = browser.begin_choice();
    assert!(!browser.finish_choice(picker, None));
    assert_eq!(browser.filter(), "time");
    assert_eq!(focused(&browser), Some("Timetable.csv"));
    assert_eq!(labels(&browser), ["Timetable.csv"]);
    assert!(browser.deliver(listing));
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Times.md", "Timetable.csv"]);
    assert!(browser.back());
    assert_eq!(browser.location().expect("location").label, "Engadin");
}

#[test]
fn only_successful_navigation_retires_a_picker_or_open() {
    fn navigate(browser: &mut Browser, entering: bool) {
        if entering {
            let folder = target(browser, "Transport");
            assert!(browser.enter(&folder));
        } else {
            assert!(browser.back());
        }
    }

    let (_, mut browser) = engadin();
    for entering in [true, false] {
        let picker = browser.begin_choice();
        if entering {
            let file = target(&browser, "lake.md");
            assert!(!browser.enter(&file));
            assert!(!browser.back());
            assert!(browser.is_current_picker(&picker));
        }
        navigate(&mut browser, entering);
        assert!(!browser.is_current_picker(&picker));
        assert!(!browser.finish_choice(picker, Some("/Other".into())));
        settle(&mut browser);
    }

    for entering in [true, false] {
        pick(&mut browser, "/Other");
        let reply = browser.next_work().expect("open root").run();
        if entering {
            let file = target(&browser, "lake.md");
            assert!(!browser.enter(&file));
            assert!(!browser.back());
            assert!(browser.is_opening());
        }
        navigate(&mut browser, entering);
        assert!(!browser.is_opening());
        assert!(!browser.deliver(reply));
        settle(&mut browser);
        assert_eq!(
            browser.location().expect("location").label,
            if entering { "Transport" } else { "Engadin" }
        );
    }
}

#[test]
fn retired_opens_hold_their_slots_until_delivery() {
    let (_, mut browser) = engadin();
    pick(&mut browser, "/Share");
    let first = browser.next_work().expect("first open").run();
    pick(&mut browser, "/Share");
    let second = browser.next_work().expect("second open").run();
    let picker = browser.begin_choice();
    assert!(!browser.finish_choice(picker, None));
    pick(&mut browser, "/Share");
    assert!(browser.next_work().is_none());
    assert!(!browser.deliver(first));
    let current = browser.next_work().expect("freed slot").run();
    assert!(!browser.deliver(second));
    assert!(browser.deliver(current));
    settle(&mut browser);
    assert_eq!(browser.location().expect("location").label, "Share");
}

#[test]
fn folders_expand_one_level_and_keep_their_rows_when_collapsed() {
    let (_, mut browser) = engadin();
    assert_eq!(labels(&browser), ["Huts.csv", "lake.md", "Transport"]);
    assert_eq!(
        row(&browser, "Transport").state,
        Some(FolderState::Unlisted)
    );

    toggle(&mut browser, "Transport");
    assert_eq!(row(&browser, "Transport").state, Some(FolderState::Loading));
    settle(&mut browser);
    let expanded = ["Huts.csv", "lake.md", "Transport", "Route", "Timetable.csv"];
    assert_eq!(labels(&browser), expanded);
    let route = row(&browser, "Route");
    assert_eq!((route.depth, route.place, route.siblings), (1, 0, 2));
    assert_eq!(route.expanded, Some(false));
    assert_eq!(row(&browser, "Transport").children, Some(2));

    toggle(&mut browser, "Route");
    settle(&mut browser);
    assert_eq!(row(&browser, "Pass.md").depth, 2);
    let pass = target(&browser, "Pass.md");

    // A hidden row refuses its target. The same entry accepts it again.
    toggle(&mut browser, "Transport");
    assert_eq!(browser.count(), 3);
    assert!(browser.resolve_file(&pass).is_none());
    toggle(&mut browser, "Transport");
    assert_eq!(browser.count(), 6);
    assert!(browser.resolve_file(&pass).is_some());
}

#[test]
fn a_large_folder_loads_in_batches_and_sorts_once_complete() {
    const TOTAL: usize = 100_000;
    let disk = Disk::default();
    disk.set(&[], Script::Entries(many(TOTAL)));
    let mut browser = disk.browse();
    assert!(step(&mut browser), "open the root");
    assert!(step(&mut browser), "read the first batch");
    assert_eq!(browser.count(), 256);
    assert_eq!(browser.state(), Some(FolderState::Loading));
    // Rows keep their arrival order until the folder is complete.
    let first = browser.row(0).expect("first arrival");
    assert_eq!(first.label, "099999.md");
    let first = first.target;
    assert!(browser.focus(&first) && browser.select(&first));

    settle(&mut browser);
    assert_eq!(browser.count(), TOTAL);
    assert_eq!(browser.state(), Some(FolderState::Ready));
    let window: Vec<_> = browser.rows(50_000..50_003).map(|r| r.label).collect();
    assert_eq!(window, ["050000.md", "050001.md", "050002.md"]);
    assert_eq!(browser.rows(TOTAL - 1..TOTAL + 40).count(), 1);
    // Sorting moved the row. Its focus, selection and target moved along.
    assert_eq!(browser.focused_row(), Some(TOTAL - 1));
    assert_eq!(browser.selected_row(), Some(TOTAL - 1));
    let file = browser.resolve_file(&first).expect("same file");
    assert_eq!(file.components(), [OsStr::new("099999.md")]);

    // A refresh keeps every row in place until it is complete.
    browser.refresh();
    assert!(step(&mut browser));
    assert_eq!(browser.count(), TOTAL);
    assert_eq!(browser.state(), Some(FolderState::Ready));
    settle(&mut browser);
    assert_eq!(browser.focused_row(), Some(TOTAL - 1));

    browser.set_filter("09999");
    settle(&mut browser);
    // Ten names start with these digits and 009999.md ends with them.
    assert_eq!(browser.count(), 11);
}

#[test]
fn late_and_replaced_replies_change_nothing() {
    let (disk, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    let late = browser.next_work().expect("listing").run();
    toggle(&mut browser, "Transport");
    assert_eq!(row(&browser, "Transport").state, Some(FolderState::Stopped));
    assert!(!browser.deliver(late));
    assert_eq!(browser.count(), 3);

    // Replies in the opposite order keep the newer observation.
    toggle(&mut browser, "Transport");
    let old = browser.next_work().expect("release the late reply");
    browser.deliver(old.run());
    let old = browser.next_work().expect("old listing").run();
    disk.put(&["Transport"], &[("New.md", FILE)]);
    let transport = target(&browser, "Transport");
    assert!(browser.retry(&transport));
    let new = browser.next_work().expect("new listing").run();
    assert!(browser.deliver(new));
    assert!(!browser.deliver(old));
    assert_eq!(
        labels(&browser),
        ["Huts.csv", "lake.md", "Transport", "New.md"]
    );

    // A location that was left cannot deliver into the next one.
    settle(&mut browser);
    browser.refresh();
    let left = browser.next_work().expect("listing").run();
    assert!(browser.enter(&transport));
    assert!(!browser.deliver(left));
    settle(&mut browser);
    assert_eq!(labels(&browser), ["New.md"]);
    assert!(!browser.focus(&transport));
}

#[test]
fn cancelling_keeps_partial_rows_and_a_refresh_completes_them() {
    let disk = Disk::default();
    disk.set(&[], Script::Entries(many(600)));
    let mut browser = disk.browse();
    assert!(step(&mut browser) && step(&mut browser));
    browser.stop();
    settle(&mut browser);
    assert_eq!(browser.state(), Some(FolderState::Stopped));
    assert_eq!(browser.count(), 256);
    let kept = browser.row(3).expect("partial row").target;

    browser.refresh();
    assert_eq!(browser.state(), Some(FolderState::Loading));
    settle(&mut browser);
    assert_eq!(browser.state(), Some(FolderState::Ready));
    assert_eq!(browser.count(), 600);
    assert!(browser.resolve_file(&kept).is_some());
}

#[test]
fn failures_stay_beside_their_folder_and_keep_known_rows() {
    let (disk, mut browser) = engadin();
    disk.set(&["Transport"], Script::Refused(BrowseError::Denied));
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let denied = Some(FolderState::Failed(BrowseError::Denied));
    assert_eq!(row(&browser, "Transport").state, denied);
    assert_eq!(row(&browser, "Transport").icon(), Icon::FolderWarning);
    assert_eq!(browser.count(), 3);

    // A listing that breaks off shows what it read and never looks complete.
    let partial = listed(&[("b.md", FILE), ("a.md", FILE)]);
    disk.set(
        &["Transport"],
        Script::Partial(partial, BrowseError::Offline),
    );
    let transport = target(&browser, "Transport");
    assert!(browser.retry(&transport));
    settle(&mut browser);
    let offline = Some(FolderState::Failed(BrowseError::Offline));
    assert_eq!(row(&browser, "Transport").state, offline);
    assert_eq!(row(&browser, "Transport").children, None);
    let rows = ["Huts.csv", "lake.md", "Transport", "a.md", "b.md"];
    assert_eq!(labels(&browser), rows);

    // A failed refresh does not remove them.
    disk.set(&["Transport"], Script::Refused(BrowseError::Offline));
    assert!(browser.retry(&transport));
    settle(&mut browser);
    assert_eq!(labels(&browser), rows);
    disk.put(&["Transport"], &[]);
    assert!(browser.retry(&transport));
    settle(&mut browser);
    assert_eq!(row(&browser, "Transport").children, Some(0));
    assert_eq!(browser.count(), 3);
}

#[test]
fn a_refresh_keeps_only_entries_with_the_same_name_and_kind() {
    let (disk, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let transport = target(&browser, "Transport");
    let (lake, huts) = (target(&browser, "lake.md"), target(&browser, "Huts.csv"));
    let timetable = target(&browser, "Timetable.csv");
    assert!(browser.select(&huts) && browser.focus(&timetable));

    // An earlier name moves every row. Huts.csv is now a folder.
    disk.put(
        &[],
        &[
            ("Huts.csv", FOLDER),
            ("Transport", FOLDER),
            ("lake.md", FILE),
            ("A.md", FILE),
        ],
    );
    browser.refresh();
    settle(&mut browser);
    assert_eq!(target(&browser, "lake.md"), lake);
    assert!(browser.resolve_file(&lake).is_some());
    assert!(browser.resolve_file(&huts).is_none());
    assert_eq!(browser.selected_row(), None);
    assert_eq!(target(&browser, "Transport"), transport);
    assert_eq!(focused(&browser), Some("Timetable.csv"));

    // Removing the folder removes its rows. Focus stays near their place.
    disk.put(&[], &[("lake.md", FILE)]);
    browser.refresh();
    settle(&mut browser);
    assert_eq!(labels(&browser), ["lake.md"]);
    assert_eq!(focused(&browser), Some("lake.md"));
    assert!(browser.resolve_file(&timetable).is_none());
}

#[test]
fn links_and_special_files_are_leaves_without_a_file() {
    let disk = Disk::default();
    disk.put(
        &[],
        &[
            ("loop", EntryKind::Link),
            ("socket", EntryKind::Unavailable),
        ],
    );
    let mut browser = disk.browse();
    settle(&mut browser);
    for (label, icon) in [("loop", Icon::Link), ("socket", Icon::Unavailable)] {
        let target = target(&browser, label);
        assert_eq!(row(&browser, label).icon(), icon);
        assert_eq!(row(&browser, label).expanded, None);
        assert!(!browser.toggle(&target));
        assert!(!browser.enter(&target));
        assert!(browser.resolve_file(&target).is_none());
        assert!(browser.focus(&target));
        browser.move_focus(Move::Into);
    }
    assert!(browser.next_work().is_none(), "nothing was followed");
}

#[test]
fn path_actions_keep_native_names_relative_to_the_picked_folder() {
    let disk = Disk::default();
    let picked = Path::new("/Engadin");
    let folder = "Field notes";
    let file = "Blå & 100%.md";
    disk.put(&[], &[(folder, FOLDER)]);
    disk.put(
        &[folder],
        &[
            (file, FILE),
            ("Alias", EntryKind::Link),
            ("Socket", EntryKind::Unavailable),
        ],
    );
    let mut browser = disk.browse();
    settle(&mut browser);
    let outer = target(&browser, folder);
    let parent = browser
        .path_target(Destination::Entry(outer))
        .expect("folder target");
    assert_eq!(
        browser.listed_path(parent).expect("folder path").absolute(),
        picked.join(folder)
    );
    assert!(browser.toggle(&outer));
    settle(&mut browser);
    let leaf = browser
        .path_target(Destination::Entry(target(&browser, file)))
        .expect("file target");
    let relative = Path::new(folder).join(file);
    let path = browser.listed_path(leaf).expect("file path");
    assert_eq!(path.relative(), relative);
    assert_eq!(path.absolute(), picked.join(&relative));

    assert!(browser.enter(&outer));
    settle(&mut browser);
    assert!(browser.listed_path(leaf).is_none());
    let leaf_here = browser
        .path_target(Destination::Entry(target(&browser, file)))
        .expect("nested file target");
    assert_eq!(
        browser
            .listed_path(leaf_here)
            .expect("same file")
            .relative(),
        relative
    );
    let current = browser.path_target(Destination::Current).expect("location");
    assert_eq!(
        browser
            .listed_path(current)
            .expect("location path")
            .absolute(),
        picked.join(folder)
    );
    let alias = browser
        .path_target(Destination::Entry(target(&browser, "Alias")))
        .expect("link target");
    let alias = browser.listed_path(alias).expect("link path");
    assert_eq!(alias.kind(), EntryKind::Link);
    assert_eq!(alias.relative(), Path::new(folder).join("Alias"));
    assert!(
        browser
            .path_target(Destination::Entry(target(&browser, "Socket")))
            .is_none()
    );
    assert!(browser.back());
    settle(&mut browser);
    assert!(!browser.is_path_target(parent));
    assert!(!browser.is_path_target(current));
}

#[test]
fn path_actions_refuse_hidden_replaced_and_foreign_rows() {
    let disk = Disk::default();
    disk.put(&[], &[("Harbor.md", FILE), ("Lake.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    let entry = target(&browser, "Harbor.md");
    let path = browser
        .path_target(Destination::Entry(entry))
        .expect("path target");
    let mut other = disk.browse();
    settle(&mut other);
    assert!(other.listed_path(path).is_none());

    browser.set_filter("Lake");
    settle(&mut browser);
    assert!(browser.listed_path(path).is_none());
    browser.set_filter("Harbor");
    settle(&mut browser);
    assert!(browser.listed_path(path).is_some());

    disk.put(&[], &[("Harbor.md", EntryKind::Link), ("Lake.md", FILE)]);
    browser.refresh();
    settle(&mut browser);
    assert!(browser.listed_path(path).is_none());
    assert_eq!(row(&browser, "Harbor.md").kind, EntryKind::Link);
}

#[cfg(unix)]
#[test]
fn path_actions_keep_an_invalid_unicode_name_in_native_form() {
    use std::os::unix::ffi::OsStringExt;
    let disk = Disk::default();
    let name = OsString::from_vec(b"note-\xff.md".to_vec());
    disk.set(
        &[],
        Script::Entries(vec![FixtureEntry {
            name: name.clone(),
            kind: FILE,
        }]),
    );
    let mut browser = disk.browse();
    settle(&mut browser);
    let entry = browser.row(0).expect("row").target;
    let target = browser
        .path_target(Destination::Entry(entry))
        .expect("path target");
    let path = browser.listed_path(target).expect("native path");
    assert_eq!(path.relative().as_os_str(), name.as_os_str());
    assert!(path.relative().to_str().is_none());
}

#[test]
fn a_file_carries_native_names_from_the_picked_root() {
    let disk = Disk::default();
    disk.put(&[], &[("line\nbreak", FOLDER)]);
    disk.put(&["line\nbreak"], &[("a.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    assert_eq!(labels(&browser), [r"\!line\u{A}break"]);
    let folder = browser.row(0).expect("folder").target;
    assert!(browser.resolve_file(&folder).is_none());

    // The names stay the same below a location inside the root.
    assert!(browser.enter(&folder));
    settle(&mut browser);
    let file = browser.resolve_file(&target(&browser, "a.md"));
    let names = [OsStr::new("line\nbreak"), OsStr::new("a.md")];
    assert_eq!(file.expect("file").components(), names);
}

#[test]
fn the_filter_keeps_ancestors_and_restores_the_expansion() {
    let (_, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    toggle(&mut browser, "Route");
    settle(&mut browser);
    for label in ["Transport", "Route"] {
        assert_eq!(row(&browser, label).icon(), Icon::FolderOpen);
    }
    toggle(&mut browser, "Transport");
    assert_eq!(labels(&browser), ["Huts.csv", "lake.md", "Transport"]);
    assert_eq!(row(&browser, "Transport").icon(), Icon::Folder);
    assert_eq!(row(&browser, "Huts.csv").icon(), Icon::Table);
    let huts = target(&browser, "Huts.csv");
    assert!(browser.focus(&huts));

    // The earlier rows stay until a worker has matched the names.
    browser.set_filter("PASS");
    assert!(browser.is_filter_pending());
    assert_eq!(browser.count(), 3);
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Transport", "Route", "Pass.md"]);
    assert_eq!(row(&browser, "Transport").expanded, Some(true));
    assert_eq!(row(&browser, "Pass.md").siblings, 1);
    assert_eq!(browser.focused_row(), None);
    assert!(!browser.focus(&huts), "a filtered row is not displayed");
    let transport = target(&browser, "Transport");
    assert!(!browser.toggle(&transport));

    browser.set_filter("");
    assert_eq!(labels(&browser), ["Huts.csv", "lake.md", "Transport"]);
    assert_eq!(focused(&browser), Some("Huts.csv"));

    browser.set_filter("nothing");
    settle(&mut browser);
    assert_eq!(browser.count(), 0);
    assert_eq!(browser.move_focus(Move::Next), None);
}

#[test]
fn matches_keep_their_order_and_places_around_nested_ones() {
    let disk = Disk::default();
    disk.put(
        &[],
        &[
            ("a x.md", FILE),
            ("b", FOLDER),
            ("c", FOLDER),
            ("d x", FOLDER),
            ("e.md", FILE),
        ],
    );
    disk.put(
        &["b"],
        &[("1.md", FILE), ("2 x.md", FILE), ("3 x.md", FILE)],
    );
    disk.put(&["c"], &[("none.md", FILE)]);
    disk.put(&["d x"], &[("none.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    for name in ["b", "c", "d x"] {
        toggle(&mut browser, name);
        settle(&mut browser);
    }
    browser.set_filter("x");
    settle(&mut browser);
    let rows: Vec<_> = browser
        .rows(0..browser.count())
        .map(|row| (row.label, row.depth, row.expanded, row.place, row.siblings))
        .collect();
    assert_eq!(
        rows,
        [
            ("a x.md", 0, None, 0, 3),
            ("b", 0, Some(true), 1, 3),
            ("2 x.md", 1, None, 0, 2),
            ("3 x.md", 1, None, 1, 2),
            ("d x", 0, Some(false), 2, 3),
        ]
    );
}

#[test]
fn a_superseded_filter_never_replaces_a_newer_one() {
    let (_, mut browser) = engadin();
    browser.set_filter("lake");
    let old = browser.next_work().expect("filter").run();
    browser.set_filter("huts");
    assert!(!browser.deliver(old));
    assert_eq!(browser.count(), 3);
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Huts.csv"]);
}

#[test]
fn keys_walk_the_displayed_rows() {
    let (_, mut browser) = engadin();
    assert_eq!(browser.move_focus(Move::Next), Some(0));
    assert_eq!(browser.move_focus(Move::Previous), Some(0));
    assert_eq!(browser.move_focus(Move::Last), Some(2));
    assert_eq!(browser.move_focus(Move::Next), Some(2));

    // Into opens the folder first and then moves to its first child.
    assert_eq!(browser.move_focus(Move::Into), Some(2));
    assert_eq!(browser.move_focus(Move::Into), Some(2), "still loading");
    settle(&mut browser);
    assert_eq!(browser.move_focus(Move::Into), Some(3));
    assert_eq!(focused(&browser), Some("Route"));
    assert_eq!(browser.move_focus(Move::Last), Some(4));
    assert_eq!(
        browser.move_focus(Move::Into),
        Some(4),
        "a file has no child"
    );

    // Out returns to the parent first and then closes it.
    assert_eq!(browser.move_focus(Move::Out), Some(2));
    assert_eq!(browser.count(), 5);
    assert_eq!(browser.move_focus(Move::Out), Some(2));
    assert_eq!(browser.count(), 3);
    assert_eq!(browser.move_focus(Move::Out), Some(2));
    assert_eq!(browser.move_focus(Move::First), Some(0));

    // Closing a folder around the focused row moves focus to the folder.
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    browser.move_focus(Move::Last);
    toggle(&mut browser, "Transport");
    assert_eq!(focused(&browser), Some("Transport"));
}

#[test]
fn focus_selection_and_the_open_document_are_independent() {
    let (disk, mut browser) = engadin();
    let (lake, huts) = (target(&browser, "lake.md"), target(&browser, "Huts.csv"));
    let document = OpenId::new();
    assert!(browser.select(&lake) && browser.focus(&huts));
    assert!(browser.mark_open(&lake, document));
    browser.move_focus(Move::Last);
    let row = row(&browser, "lake.md");
    assert!(row.selected && !row.focused);
    assert_eq!(row.open, Some(document));

    disk.put(&[], &[("lake.md", FILE)]);
    browser.refresh();
    settle(&mut browser);
    assert_eq!(browser.row(0).expect("lake").open, Some(document));
    browser.forget_open(document);
    assert_eq!(browser.row(0).expect("lake").open, None);
}

#[test]
fn back_restores_the_earlier_location() {
    let (_, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let route = target(&browser, "Route");
    assert!(browser.focus(&route));
    let before: Vec<_> = labels(&browser).into_iter().map(String::from).collect();

    assert!(browser.enter(&route));
    settle(&mut browser);
    assert_eq!(browser.location().expect("location").label, "Route");
    assert_eq!(labels(&browser), ["Pass.md"]);
    pick(&mut browser, "/Reading");
    settle(&mut browser);
    assert_eq!(browser.location().expect("location").label, "Reading");

    assert!(browser.back() && browser.back());
    assert_eq!(labels(&browser), before);
    assert_eq!(focused(&browser), Some("Route"));
    settle(&mut browser);
    assert_eq!(labels(&browser), before);
    assert!(!browser.can_go_back() && !browser.back());
}

/// The names of the places on offer. A star marks the current one.
fn places(browser: &Browser) -> String {
    let mark = |current| if current { "*" } else { "" };
    let names: Vec<String> = browser
        .places()
        .into_iter()
        .map(|place| format!("{}{}", place.location.label, mark(place.current)))
        .collect();
    names.join(", ")
}

fn place(browser: &Browser, index: usize) -> PlaceTarget {
    browser.places()[index].target
}

fn enter(browser: &mut Browser, label: &str) {
    let folder = target(browser, label);
    assert!(browser.enter(&folder));
    settle(browser);
}

fn location(browser: &Browser) -> String {
    browser.location().expect("location").full_path
}

/// Folders 1 to 9, each inside the one before, and a browser at the innermost.
fn nine_deep() -> Browser {
    let disk = Disk::default();
    let names: Vec<String> = (1..=9).map(|level| level.to_string()).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    for level in 0..names.len() {
        disk.put(&names[..level], &[(names[level], FOLDER)]);
    }
    disk.put(&names, &[]);
    let mut browser = disk.browse();
    settle(&mut browser);
    for name in names {
        enter(&mut browser, name);
    }
    browser
}

#[test]
fn places_are_the_picked_folder_and_the_current_one_inside_it() {
    assert!(Browser::default().places().is_empty());
    assert!(!Browser::default().is_below_picked());

    let (_, mut browser) = engadin();
    assert_eq!(places(&browser), "Engadin*");
    let icons = |browser: &Browser| -> Vec<Icon> {
        let places = browser.places();
        places.iter().map(|place| place.icon()).collect()
    };
    assert_eq!(icons(&browser), [Icon::FolderOpen]);
    assert!(!browser.is_below_picked());
    enter(&mut browser, "Transport");
    assert_eq!(places(&browser), "Engadin, Transport*");
    // The folder between the two is not listed.
    enter(&mut browser, "Route");
    let route = "Engadin, Route*";
    assert_eq!(places(&browser), route);
    assert_eq!(icons(&browser), [Icon::Folder, Icon::FolderOpen]);
    assert!(browser.is_below_picked());
    let current = browser.places().remove(1).location;
    assert_eq!(Some(current), browser.location());

    // Another pick replaces both, though Back still leads to them.
    pick(&mut browser, "/Reading");
    assert_eq!(places(&browser), route, "until it has opened");
    settle(&mut browser);
    assert_eq!(places(&browser), "Reading*");
    assert!(browser.back());
    assert_eq!(places(&browser), route);
}

#[test]
fn a_location_can_be_inside_the_picked_folder_with_nothing_to_go_back_to() {
    let mut browser = nine_deep();
    assert_eq!(places(&browser), "Engadin, 9*");
    for _ in 0..8 {
        assert!(browser.back());
        settle(&mut browser);
    }
    // The ninth earlier location, the picked folder, was dropped.
    assert!(!browser.can_go_back() && !browser.back());
    assert!(browser.is_below_picked());
    assert_eq!(places(&browser), "Engadin, 1*");

    let nested = location(&browser);
    let picked = place(&browser, 0);
    assert!(browser.visit_place(&picked));
    settle(&mut browser);
    assert_eq!(labels(&browser), ["1"]);
    assert!(!browser.is_below_picked());
    assert!(browser.back());
    assert_eq!(location(&browser), nested);
}

#[test]
fn back_from_a_visited_place_restores_the_nested_folder() {
    let (_, mut browser) = engadin();
    enter(&mut browser, "Transport");
    toggle(&mut browser, "Route");
    settle(&mut browser);
    let pass = target(&browser, "Pass.md");
    assert!(browser.focus(&pass));
    browser.set_filter("pass");
    settle(&mut browser);

    let picked = place(&browser, 0);
    assert!(browser.visit_place(&picked));
    assert_eq!(browser.filter(), "");
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Huts.csv", "lake.md", "Transport"]);
    assert_eq!(browser.focused_row(), None);

    assert!(browser.back());
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Route", "Pass.md", "Timetable.csv"]);
    assert_eq!(focused(&browser), Some("Pass.md"));
}

#[test]
fn the_current_place_changes_nothing() {
    for nested in [false, true] {
        let (_, mut browser) = engadin();
        if nested {
            enter(&mut browser, "Transport");
        }
        browser.set_filter("t");
        settle(&mut browser);
        let before = (location(&browser), places(&browser), browser.can_go_back());
        let current = place(&browser, usize::from(nested));

        let picker = browser.begin_choice();
        assert!(!browser.visit_place(&current));
        assert!(browser.is_current_picker(&picker));
        assert!(browser.finish_choice(picker, Some("/Reading".into())));
        assert!(!browser.visit_place(&current));
        assert!(browser.is_opening());
        let after = (location(&browser), places(&browser), browser.can_go_back());
        assert_eq!(after, before);
        assert_eq!(browser.filter(), "t");

        // The pick that was pending still opens.
        settle(&mut browser);
        assert_eq!(location(&browser), "/Reading");
    }
}

#[test]
fn a_visited_place_retires_a_pending_pick() {
    // While the picker is open, and while its answer is still opening.
    let (_, mut browser) = engadin();
    enter(&mut browser, "Transport");
    let picker = browser.begin_choice();
    let picked = place(&browser, 0);
    assert!(browser.visit_place(&picked));
    assert!(!browser.finish_choice(picker, Some("/Reading".into())));

    settle(&mut browser);
    enter(&mut browser, "Transport");
    pick(&mut browser, "/Reading");
    let reply = browser.next_work().expect("open root").run();
    let picked = place(&browser, 0);
    assert!(browser.visit_place(&picked));
    assert!(!browser.is_opening());
    assert!(!browser.deliver(reply));
    settle(&mut browser);
    assert_eq!(location(&browser), "/Engadin");
}

#[test]
fn a_place_from_another_location_or_browser_is_refused() {
    let (_, mut browser) = engadin();
    enter(&mut browser, "Transport");
    let transport = place(&browser, 0);
    enter(&mut browser, "Route");
    let (_, mut other) = engadin();
    enter(&mut other, "Transport");
    for stale in [transport, place(&other, 0)] {
        assert!(!browser.visit_place(&stale));
        assert_eq!(places(&browser), "Engadin, Route*");
    }
    // A pick that finished meanwhile is another location too.
    let route = place(&browser, 0);
    pick(&mut browser, "/Reading");
    settle(&mut browser);
    assert!(!browser.visit_place(&route));
    assert_eq!(location(&browser), "/Reading");
}

#[test]
fn a_cancelled_or_failed_pick_keeps_every_place() {
    use std::fs;

    let real = Real::new("places").expect("real folder");
    fs::create_dir(real.0.join("inner")).expect("inner folder");
    let mut browser = real.browse();
    enter(&mut browser, "inner");
    let before = browser.places();
    let picker = browser.begin_choice();
    assert!(!browser.finish_choice(picker, None));
    assert_eq!(browser.places(), before);
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some(real.0.join("nowhere"))));
    settle(&mut browser);
    assert!(browser.choice_error().is_some());
    assert_eq!(browser.places(), before);
    assert!(browser.visit_place(&before[0].target));
}

#[test]
fn a_visit_reports_a_picked_folder_that_was_removed_or_replaced() {
    use std::fs;

    for replaced in [false, true] {
        let real = Real::new("replaced").expect("real folder");
        fs::create_dir(real.0.join("inner")).expect("inner folder");
        let mut browser = real.browse();
        enter(&mut browser, "inner");
        let away = Real(real.0.with_extension("away"));
        fs::rename(&real.0, &away.0).expect("move away");
        if replaced {
            fs::create_dir(&real.0).expect("another folder");
            fs::write(real.0.join("other.md"), "").expect("other file");
        }

        let picked = place(&browser, 0);
        assert!(browser.visit_place(&picked));
        settle(&mut browser);
        let error = if replaced {
            BrowseError::Replaced
        } else {
            BrowseError::Missing
        };
        assert_eq!(browser.state(), Some(FolderState::Failed(error)));
        assert_eq!(browser.count(), 0);
    }
}

#[test]
fn nothing_from_another_browser_is_accepted() {
    // Equal disks and equal steps, as after closing and reopening a window.
    let (_, mut first) = engadin();
    let (_, mut second) = engadin();

    let foreign = first.begin_choice();
    let own = second.begin_choice();
    assert!(!second.is_current_picker(&foreign));
    assert!(!second.finish_choice(foreign, Some("/Foreign".into())));
    assert!(second.is_current_picker(&own));
    assert!(second.finish_choice(own, Some("/Own".into())));
    pick(&mut first, "/Foreign");
    let chosen = first.next_work().expect("open the root").run();
    let own = second.next_work().expect("open the root").run();
    assert!(!second.deliver(chosen));
    assert!(second.is_opening());
    assert!(second.deliver(own));
    settle(&mut second);
    assert_eq!(second.location().expect("location").label, "Own");

    // Equal rows have different keys, so one window cannot act on the other's.
    let (_, mut first) = engadin();
    assert_eq!(labels(&first), labels(&second));
    let lake = target(&first, "lake.md");
    let transport = target(&first, "Transport");
    assert_ne!(lake.key().id(), target(&second, "lake.md").key().id());
    assert!(second.resolve_file(&lake).is_none());
    assert!(!second.focus(&lake) && !second.select(&lake));
    assert!(!second.toggle(&transport) && !second.enter(&transport));
    assert!(!second.mark_open(&lake, OpenId::new()));

    // A foreign filter reply leaves the running filter in place.
    first.set_filter("lake");
    second.set_filter("lake");
    let foreign = first.next_work().expect("filter").run();
    let own = second.next_work().expect("filter").run();
    assert!(!second.deliver(foreign));
    assert!(second.is_filter_pending());
    assert_eq!(second.count(), 3);
    assert!(second.deliver(own));
    assert_eq!(labels(&second), ["lake.md"]);
}

#[test]
fn a_foreign_reply_frees_no_storage_slot() {
    let (_, mut other) = engadin();
    let disk = Disk::default();
    disk.put(&[], &[("a", FOLDER), ("b", FOLDER), ("c", FOLDER)]);
    disk.put(&["c"], &[]);
    let mut browser = disk.browse();
    settle(&mut browser);
    for name in ["a", "b", "c"] {
        toggle(&mut browser, name);
    }
    let _first = browser.next_work().expect("first listing");
    let _second = browser.next_work().expect("second listing");
    other.refresh();
    let foreign = other.next_work().expect("listing").run();
    assert!(!browser.deliver(foreign));
    // Only the release of the foreign reply can run.
    settle(&mut browser);
    assert_eq!(row(&browser, "c").state, Some(FolderState::Loading));
}

#[derive(Default)]
struct Cursors {
    open: AtomicUsize,
    peak: AtomicUsize,
}

/// A scripted folder that counts as open until it is dropped.
struct Cursor {
    entries: std::vec::IntoIter<FixtureEntry>,
    cursors: Arc<Cursors>,
}

impl Cursor {
    fn new(entries: Vec<FixtureEntry>, cursors: &Arc<Cursors>) -> Self {
        let open = cursors.open.fetch_add(1, Ordering::Relaxed) + 1;
        cursors.peak.fetch_max(open, Ordering::Relaxed);
        Self {
            entries: entries.into_iter(),
            cursors: cursors.clone(),
        }
    }
}

impl Iterator for Cursor {
    type Item = Result<FixtureEntry, BrowseError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.entries.next().map(Ok)
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        self.cursors.open.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Run every job the browser allows at one time, then deliver all replies.
fn run_together(browser: &mut Browser) -> Vec<Reply> {
    std::iter::from_fn(|| browser.next_work())
        .collect::<Vec<_>>()
        .into_iter()
        .map(Work::run)
        .collect()
}

#[test]
fn open_folders_stay_within_the_limit_between_batches() {
    let cursors = Arc::new(Cursors::default());
    let names: Vec<_> = (0..8).map(|index| format!("{index}")).collect();
    let mut browser = Browser::new(BrowseFiles::fixture({
        let cursors = cursors.clone();
        let folders: Vec<_> = names.iter().map(|name| (name.as_str(), FOLDER)).collect();
        let root = listed(&folders);
        move |below| {
            let entries = if below.is_empty() {
                root.clone()
            } else {
                many(600)
            };
            Ok(FixtureFolder::new(Cursor::new(entries, &cursors)))
        }
    }));
    let finish = |browser: &mut Browser| loop {
        let replies = run_together(browser);
        if replies.is_empty() {
            break;
        }
        for reply in replies {
            browser.deliver(reply);
        }
    };
    pick(&mut browser, "/Engadin");
    finish(&mut browser);
    for name in &names {
        toggle(&mut browser, name);
    }
    finish(&mut browser);
    assert_eq!(browser.count(), 8 + 8 * 600);
    assert_eq!(cursors.peak.load(Ordering::Relaxed), 2);

    // Replace the requests while two replies still hold open folders. Those
    // keep their places until a worker has closed them.
    browser.refresh();
    let mut late = run_together(&mut browser);
    while cursors.open.load(Ordering::Relaxed) < 2 {
        for reply in late {
            browser.deliver(reply);
        }
        late = run_together(&mut browser);
        assert!(!late.is_empty(), "eight folders need several batches");
    }
    browser.refresh();
    for reply in late {
        assert!(!browser.deliver(reply));
    }
    assert_eq!(cursors.open.load(Ordering::Relaxed), 2);
    finish(&mut browser);
    assert_eq!(cursors.peak.load(Ordering::Relaxed), 2);
    assert_eq!(cursors.open.load(Ordering::Relaxed), 0);
    for name in &names {
        assert_eq!(row(&browser, name).children, Some(600));
    }
}

#[test]
fn repeated_choices_of_a_stalled_share_leave_room_for_another() {
    let disk = Disk::default();
    disk.put(&[], &[("lake.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    // Nothing on this share ever answers.
    let mut stalled = Vec::new();
    for _ in 0..2 {
        pick(&mut browser, "/Share");
        stalled.push(browser.next_work().expect("open the share"));
    }
    // Later attempts wait for one of those instead of taking another slot.
    for _ in 0..4 {
        pick(&mut browser, "/Share");
        settle(&mut browser);
        assert!(browser.is_opening());
    }

    pick(&mut browser, "/Local");
    settle(&mut browser);
    assert_eq!(browser.location().expect("location").label, "Local");
    assert_eq!(labels(&browser), ["lake.md"]);
}

#[test]
fn a_late_match_cannot_restore_or_focus_a_removed_file() {
    let (disk, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    browser.set_filter("timetable");
    let late = browser.next_work().expect("filter").run();
    disk.put(&["Transport"], &[("Route", FOLDER)]);
    browser.refresh();
    // The matching job is still out, so only the listings can finish.
    settle(&mut browser);
    assert!(!browser.deliver(late));
    assert!(browser.is_filter_pending());
    assert!(!labels(&browser).contains(&"Timetable.csv"));
    settle(&mut browser);
    assert_eq!(browser.count(), 0);

    // Matches that are already displayed can outlive their file for a moment.
    browser.set_filter("route");
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Transport", "Route"]);
    disk.put(&["Transport"], &[]);
    let transport = target(&browser, "Transport");
    assert!(browser.focus(&transport) && browser.retry(&transport));
    assert!(step(&mut browser), "list the folder without Route");
    assert_eq!(labels(&browser), ["Transport", "Route"]);
    assert_eq!(browser.move_focus(Move::Last), None);
    assert_eq!(focused(&browser), Some("Transport"));
    settle(&mut browser);
    assert_eq!(browser.count(), 0);
}

#[test]
fn a_refresh_reaches_folders_that_only_the_filter_opens() {
    for retry in [false, true] {
        let (disk, mut browser) = engadin();
        toggle(&mut browser, "Transport");
        settle(&mut browser);
        toggle(&mut browser, "Route");
        settle(&mut browser);
        toggle(&mut browser, "Transport");
        browser.set_filter("pass");
        settle(&mut browser);
        assert_eq!(labels(&browser), ["Transport", "Route", "Pass.md"]);
        let pass = target(&browser, "Pass.md");
        assert!(browser.focus(&pass));

        disk.put(&["Transport", "Route"], &[]);
        if retry {
            let route = target(&browser, "Route");
            assert!(browser.retry(&route));
        } else {
            browser.refresh();
        }
        settle(&mut browser);
        assert_eq!(browser.count(), 0);
        assert!(browser.resolve_file(&pass).is_none());
        assert_eq!(browser.focused_row(), None);

        // The folder that was closed before the filter is still closed.
        browser.set_filter("");
        assert_eq!(labels(&browser), ["Huts.csv", "lake.md", "Transport"]);
    }

    // The closed folder itself can be retried while a match holds it open.
    let (disk, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    toggle(&mut browser, "Transport");
    browser.set_filter("timetable");
    settle(&mut browser);
    disk.put(&["Transport"], &[("New timetable.csv", FILE)]);
    let transport = target(&browser, "Transport");
    assert!(browser.retry(&transport));
    settle(&mut browser);
    assert_eq!(labels(&browser), ["Transport", "New timetable.csv"]);
}

#[test]
fn a_refresh_moves_open_folders_even_if_the_count_is_unchanged() {
    let disk = Disk::default();
    disk.put(&[], &[("a", FOLDER), ("b", FOLDER), ("z.md", FILE)]);
    disk.put(&["a"], &[("in a.md", FILE)]);
    disk.put(&["b"], &[("in b.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    // Expanding in the other order must not change the display order.
    toggle(&mut browser, "b");
    toggle(&mut browser, "a");
    settle(&mut browser);
    assert_eq!(labels(&browser), ["a", "in a.md", "b", "in b.md", "z.md"]);

    disk.put(&[], &[("a", FOLDER), ("b", FOLDER), ("0.md", FILE)]);
    browser.refresh();
    settle(&mut browser);
    assert_eq!(labels(&browser), ["0.md", "a", "in a.md", "b", "in b.md"]);
    disk.put(&[], &[("b", FOLDER), ("0.md", FILE), ("1.md", FILE)]);
    browser.refresh();
    settle(&mut browser);
    assert_eq!(labels(&browser), ["0.md", "1.md", "b", "in b.md"]);
}

#[test]
fn a_blocked_root_leaves_room_for_another_location() {
    let disk = Disk::default();
    let names: Vec<_> = (0..4).map(|index| format!("{index}")).collect();
    let folders: Vec<_> = names.iter().map(|name| (name.as_str(), FOLDER)).collect();
    disk.put(&[], &folders);
    let mut browser = disk.browse();
    settle(&mut browser);
    for name in &names {
        toggle(&mut browser, name);
    }
    // These two never answer, as on a share that stopped responding.
    let _first = browser.next_work().expect("first listing");
    let _second = browser.next_work().expect("second listing");
    assert!(browser.next_work().is_none());

    pick(&mut browser, "/Elsewhere");
    assert!(step(&mut browser), "open the new root");
    settle(&mut browser);
    assert_eq!(browser.location().expect("location").label, "Elsewhere");
    assert_eq!(browser.state(), Some(FolderState::Ready));
}

/// A real folder that removes itself.
struct Real(PathBuf);

impl Real {
    fn new(test: &str) -> std::io::Result<Self> {
        let name = format!("pell-sidebar-{test}-{}", std::process::id());
        let path = std::env::temp_dir().canonicalize()?.join(name);
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn browse(&self) -> Browser {
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(self.0.clone())));
        settle(&mut browser);
        browser
    }
}

impl Drop for Real {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_a_current_row_of_this_window_opens_its_own_file() -> std::io::Result<()> {
    use std::fs;

    let real = Real::new("open")?;
    let note = real.0.join("note.md");
    fs::write(&note, "listed")?;
    fs::write(real.0.join("other.md"), "other")?;
    let mut browser = real.browse();
    let other_window = real.browse();
    fs::write(real.0.join("unlisted.md"), "secret")?;
    assert_eq!(labels(&browser), ["note.md", "other.md"]);

    let row = target(&browser, "note.md");
    let opened = |browser: &Browser, row: &Target| {
        let pinned = browser.resolve_file(row)?.open().expect("listed file");
        let page = pinned.reader().page(0).expect("first page");
        page.copy_body(b"").map(String::from)
    };
    assert_eq!(opened(&browser, &row).as_deref(), Some("listed"));
    let foreign = target(&other_window, "note.md");
    assert!(browser.resolve_file(&foreign).is_none());

    // The row keeps its key and takes its evidence from the newer listing.
    browser.refresh();
    settle(&mut browser);
    assert_eq!(target(&browser, "note.md"), row);
    assert_eq!(opened(&browser, &row).as_deref(), Some("listed"));

    // A folder under the same name is another row, which has no file.
    fs::remove_file(&note)?;
    fs::create_dir(&note)?;
    browser.refresh();
    settle(&mut browser);
    assert!(browser.resolve_file(&row).is_none());
    let folder = target(&browser, "note.md");
    assert!(browser.resolve_file(&folder).is_none());
    Ok(())
}

#[test]
fn returning_does_not_restart_or_queue_behind_an_active_listing() {
    let (disk, mut browser) = engadin();
    settle(&mut browser);
    disk.put(&[], &[("late.txt", FILE)]);
    browser.refresh_if_idle();
    let running = browser.next_work().expect("refresh");
    for _ in 0..4 {
        browser.refresh_if_idle();
    }
    assert!(browser.next_work().is_none());
    browser.deliver(running.run());
    assert_eq!(labels(&browser), ["late.txt"]);
    let jobs = run_together(&mut browser);
    for job in jobs {
        assert!(!browser.deliver(job));
    }
}

#[test]
fn background_file_opens_preserve_a_persons_pending_focus_claim() -> std::io::Result<()> {
    use pell_views::{
        operations::{FileError, OpenResult},
        presentation::{Presenter, files::Files},
        surface::{Builtin, PLAIN_TEXT},
        window::{Screen, WindowSessions},
    };
    static FORMATS: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT)];
    let files = Files::native(FORMATS);
    let real = Real::new("foreground")?;
    for name in ["chosen.txt", "background.txt"] {
        std::fs::write(real.0.join(name), name)?;
    }
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let initial = w.active_id();
    *w.browser_mut() = real.browse();
    let chosen = target(w.browser(), "chosen.txt");
    let other = target(w.browser(), "background.txt");
    let foreign = target(&real.browse(), "chosen.txt");
    assert!(matches!(
        w.start_listed_open(&foreign, true),
        Err(FileError::Stale)
    ));
    let work = w.start_listed_open(&chosen, true).expect("foreground");
    let generation = work.generation();
    let pending = work.execute(files);
    assert_eq!(pending.generation(), generation);
    let reply = w
        .start_listed_open(&other, false)
        .expect("background")
        .execute(files);
    let OpenResult::Opened(item, false) = w.finish_open(reply) else {
        panic!("background opening")
    };
    let id = w.add_background(item.into());
    let reply = w
        .start_listed_open(&other, false)
        .expect("background repeat")
        .execute(files);
    assert!(matches!(w.finish_open(reply),OpenResult::Activate(tab,false) if tab==id));
    assert_eq!(w.active_id(), initial);
    let OpenResult::Retry(work) = w.finish_open(pending) else {
        panic!("ownership retry")
    };
    assert!(matches!(
        w.finish_open(work.execute(files)),
        OpenResult::Opened(_, true)
    ));
    assert!(w.items().all(|(_, screen)| !screen.dirty()));
    settle(w.browser_mut());
    Ok(())
}

#[test]
fn active_file_follows_the_nearest_visible_folder_and_filter() {
    let (_, mut browser) = engadin();
    browser.set_folders_first(true);
    let path = Path::new("/Engadin/Transport/Route/Pass.md");
    let transport = target(&browser, "Transport");
    assert_eq!(
        browser.active_state(path),
        ActiveState::Collapsed(transport)
    );
    assert!(browser.next_work().is_none());
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let route = target(&browser, "Route");
    assert_eq!(browser.active_state(path), ActiveState::Collapsed(route));
    toggle(&mut browser, "Route");
    settle(&mut browser);
    let pass = target(&browser, "Pass.md");
    assert_eq!(browser.active_state(path), ActiveState::Listed(pass));
    toggle(&mut browser, "Transport");
    assert_eq!(
        browser.active_state(path),
        ActiveState::Collapsed(transport)
    );
    browser.set_filter("pass");
    settle(&mut browser);
    assert_eq!(browser.active_state(path), ActiveState::Listed(pass));
    browser.set_filter("timetable");
    settle(&mut browser);
    assert_eq!(browser.active_state(path), ActiveState::Filtered);
    browser.set_filter("");
    assert!(browser.enter(&transport));
    settle(&mut browser);
    assert_eq!(
        browser.active_state(Path::new("/Engadin/Transport-old/Pass.md")),
        ActiveState::Outside
    );
    assert_eq!(
        browser.active_state(Path::new("/Engadin/Transport/missing")),
        ActiveState::Missing
    );
    assert_eq!(
        browser.active_state(path),
        ActiveState::Collapsed(target(&browser, "Route"))
    );
}

#[test]
fn sort_resize_needs_a_visible_window_but_no_folder() {
    use pell_views::window::{HostInput, SidebarAction, SidebarMode, WindowSessions};
    let mut w = WindowSessions::empty();
    assert!(w.capture_sort(1, SidebarMode::Hidden).is_none());
    for (mode, action) in [
        (SidebarMode::Dock, SidebarAction::Full),
        (SidebarMode::Sheet, SidebarAction::Full),
        (SidebarMode::Full, SidebarAction::Restore),
    ] {
        let menu = w.capture_sort(1, mode).expect("visible sidebar");
        assert!(menu.options.is_none());
        assert_eq!(
            w.resize_sidebar(menu.resize, action, 1, mode, Some(HostInput::Idle)),
            Ok(action)
        );
    }
    assert!(w.browser().state().is_none());
    assert!(w.browser_mut().next_work().is_none());
}

#[test]
fn sort_resize_checks_the_advertised_action_mount_mode_and_folder_presence() {
    use pell_views::window::{
        CollapseRefusal::{Busy, Denied, Stale},
        HostInput,
        SidebarAction::{Full, Restore},
        SidebarMode::{Dock, Sheet},
        WindowSessions,
    };
    let mut w = WindowSessions::empty();
    let idle = Some(HostInput::Idle);
    for (action, mount, mode, input, refusal) in [
        (Restore, 1, Dock, idle, Denied),
        (Full, 2, Dock, idle, Stale),
        (Full, 1, Sheet, idle, Stale),
        (Full, 1, Dock, None, Busy),
        (Full, 1, Dock, Some(HostInput::Held), Busy),
    ] {
        let menu = w.capture_sort(1, Dock).expect("dock");
        assert_eq!(
            w.resize_sidebar(menu.resize, action, mount, mode, input),
            Err(refusal)
        );
    }
    let old = w.capture_sort(1, Dock).expect("before picking");
    *w.browser_mut() = engadin().1;
    assert_eq!(
        w.resize_sidebar(old.resize, Full, 1, Dock, idle),
        Err(Stale)
    );
}

#[test]
fn sort_resize_and_folder_actions_retire_each_other_even_on_refusal() {
    use pell_views::window::{
        CollapseRefusal::{Busy, Denied},
        HostInput,
        SidebarAction::Full,
        SidebarMode::Dock,
        WindowSessions,
    };
    let mut w = WindowSessions::empty();
    *w.browser_mut() = engadin().1;
    toggle(w.browser_mut(), "Transport");
    settle(w.browser_mut());
    let idle = Some(HostInput::Idle);
    for (input, expected) in [(idle, Ok(Full)), (Some(HostInput::Held), Err(Busy))] {
        let menu = w.capture_sort(1, Dock).expect("sort");
        let options = menu.options.expect("folder");
        assert_eq!(
            w.resize_sidebar(menu.resize, Full, 1, Dock, input),
            expected
        );
        assert_eq!(w.refresh_folder(options.refresh, 1, idle), Err(Denied));
        assert_eq!(w.collapse_all(options.collapse, 1, idle), Err(Denied));
        assert_eq!(row(w.browser(), "Transport").expanded, Some(true));
        assert!(w.browser_mut().next_work().is_none());
    }
    let menu = w.capture_sort(1, Dock).expect("sort");
    let options = menu.options.expect("folder");
    assert!(
        w.collapse_all(options.collapse, 1, idle)
            .expect("collapse")
            .changed
    );
    assert_eq!(
        w.resize_sidebar(menu.resize, Full, 1, Dock, idle),
        Err(Denied)
    );
    let menu = w.capture_sort(1, Dock).expect("sort");
    let options = menu.options.expect("folder");
    assert_eq!(w.refresh_folder(options.refresh, 1, None), Err(Busy));
    assert_eq!(
        w.resize_sidebar(menu.resize, Full, 1, Dock, idle),
        Err(Denied)
    );
}

#[test]
fn either_folder_option_consumes_the_pair_and_rebinding_retires_both() {
    use pell_views::window::{CollapseRefusal::Denied, HostInput, WindowSessions};

    let mut w = WindowSessions::empty();
    assert!(w.capture_options(1).is_none());
    *w.browser_mut() = engadin().1;
    toggle(w.browser_mut(), "Transport");
    settle(w.browser_mut());
    let idle = Some(HostInput::Idle);
    let old = w.capture_options(1).expect("old menu");
    let current = w.capture_options(1).expect("replacement");
    assert_eq!(w.refresh_folder(old.refresh, 1, idle), Err(Denied));
    assert_eq!(w.collapse_all(old.collapse, 1, idle), Err(Denied));
    assert!(w.browser_mut().next_work().is_none());

    assert!(
        w.collapse_all(current.collapse, 1, idle)
            .expect("collapse")
            .changed
    );
    assert_eq!(w.refresh_folder(current.refresh, 1, idle), Err(Denied));
    assert_eq!(row(w.browser(), "Transport").expanded, Some(false));
    assert!(w.browser_mut().next_work().is_none());

    let next = w.capture_options(2).expect("next menu");
    w.refresh_folder(next.refresh, 2, idle).expect("refresh");
    assert_eq!(w.collapse_all(next.collapse, 2, idle), Err(Denied));
    let listing = w.browser_mut().next_work().expect("root refresh");
    w.browser_mut().deliver(listing.run());
    settle(w.browser_mut());
}

#[test]
fn refused_folder_refresh_neither_schedules_reads_nor_retires_a_move() {
    use pell_views::window::{
        CollapseRefusal::{Busy, Denied, Stale},
        HostInput, WindowSessions,
        browser::{DragHit, DragPreview},
    };
    let mut w = WindowSessions::empty();
    *w.browser_mut() = engadin().1;
    let lake = target(w.browser(), "lake.md");
    let gesture = w.browser_mut().move_gesture(lake).expect("current move");
    let idle = Some(HostInput::Idle);
    for (mount, input, reason) in [
        (1, None, Busy),
        (1, Some(HostInput::Held), Busy),
        (2, idle, Stale),
    ] {
        let options = w.capture_options(1).expect("mounted");
        assert_eq!(w.refresh_folder(options.refresh, mount, input), Err(reason));
        assert_eq!(w.collapse_all(options.collapse, 1, idle), Err(Denied));
        assert!(w.browser_mut().next_work().is_none());
        assert!(matches!(
            w.browser().drag_preview(&gesture, DragHit::Current),
            DragPreview::Resolved { .. }
        ));
    }
    let old = w.capture_options(1).expect("before automatic refresh");
    w.browser_mut().refresh();
    settle(w.browser_mut());
    assert_eq!(target(w.browser(), "lake.md"), lake);
    assert_eq!(w.refresh_folder(old.refresh, 1, idle), Err(Stale));
    assert!(w.browser_mut().next_work().is_none());
    let previous = w.capture_options(1).expect("before visiting");
    let folder = target(w.browser(), "Transport");
    assert!(w.browser_mut().enter(&folder));
    settle(w.browser_mut());
    assert!(w.browser_mut().back());
    settle(w.browser_mut());
    assert_eq!(w.refresh_folder(previous.refresh, 1, idle), Err(Stale));
    assert!(w.browser_mut().next_work().is_none());
}

#[test]
fn checked_refresh_updates_filter_only_folders_without_changing_focus() {
    use pell_views::window::{HostInput, WindowSessions};

    let (disk, mut browser) = engadin();
    for folder in ["Transport", "Route"] {
        toggle(&mut browser, folder);
        settle(&mut browser);
    }
    toggle(&mut browser, "Transport");
    browser.set_filter("pass");
    settle(&mut browser);
    let pass = target(&browser, "Pass.md");
    assert!(browser.focus(&pass));
    let mut w = WindowSessions::empty();
    *w.browser_mut() = browser;
    disk.put(
        &["Transport", "Route"],
        &[("Pass.md", FILE), ("Passage.md", FILE)],
    );
    let options = w.capture_options(4).expect("filtered");
    w.refresh_folder(options.refresh, 4, Some(HostInput::Idle))
        .expect("refresh");
    settle(w.browser_mut());
    assert_eq!(w.browser().filter(), "pass");
    assert_eq!(target(w.browser(), "Pass.md"), pass);
    assert_eq!(focused(w.browser()), Some("Pass.md"));
    assert!(labels(w.browser()).contains(&"Passage.md"));
    w.browser_mut().set_filter("");
    assert_eq!(row(w.browser(), "Transport").expanded, Some(false));
}

#[test]
fn collapse_rejects_old_visits_and_refreshes_even_when_rows_survive() {
    use pell_views::window::{CollapseRefusal, HostInput, WindowSessions};

    let mut w = WindowSessions::empty();
    assert!(w.capture_collapse(1).is_none());
    *w.browser_mut() = engadin().1;
    toggle(w.browser_mut(), "Transport");
    settle(w.browser_mut());
    let transport = target(w.browser(), "Transport");
    let before_enter = w.capture_collapse(1).expect("root");
    assert!(w.browser_mut().enter(&transport));
    settle(w.browser_mut());
    assert!(w.browser_mut().back());
    settle(w.browser_mut());
    let idle = Some(HostInput::Idle);
    assert_eq!(
        w.collapse_all(before_enter, 1, idle),
        Err(CollapseRefusal::Stale)
    );
    let before_refresh = w.capture_collapse(1).expect("restored root");
    w.browser_mut().refresh();
    assert_eq!(
        w.collapse_all(before_refresh, 1, idle),
        Err(CollapseRefusal::Stale)
    );
    let pending = w.capture_collapse(1).expect("pending refresh");
    settle(w.browser_mut());
    assert_eq!(
        w.collapse_all(pending, 1, idle),
        Err(CollapseRefusal::Stale)
    );
    assert_eq!(target(w.browser(), "Transport"), transport);
    assert_eq!(row(w.browser(), "Transport").expanded, Some(true));
    let fresh = w.capture_collapse(1).expect("refreshed root");
    assert!(w.collapse_all(fresh, 1, idle).expect("fresh").changed);
}

#[test]
fn collapse_requires_the_issuing_window_and_respects_a_new_owner_hold() {
    use pell_views::window::{CollapseRefusal, HostInput, WindowSessions};

    let mut w = WindowSessions::empty();
    let mut other = WindowSessions::empty();
    *w.browser_mut() = engadin().1;
    *other.browser_mut() = engadin().1;
    toggle(w.browser_mut(), "Transport");
    settle(w.browser_mut());
    let local = w.capture_collapse(1).expect("local");
    let foreign = other.capture_collapse(1).expect("foreign");
    let idle = Some(HostInput::Idle);
    assert_eq!(
        w.collapse_all(foreign, 1, idle),
        Err(CollapseRefusal::Denied)
    );

    // Reserve the read without executing it. Host input alone cannot clear it.
    assert!(w.queue_system_open("pending.txt".into()));
    let _pending = w.start_system_open().expect("reserved read");
    assert_eq!(w.collapse_all(local, 1, idle), Err(CollapseRefusal::Busy));
    assert!(w.opening());
    assert_eq!(row(w.browser(), "Transport").expanded, Some(true));
}

#[test]
fn a_checked_collapse_preserves_the_document_and_undo_history() {
    use pell_actions::{Edit, command::DocumentPort};
    use pell_views::{
        presentation::Presenter,
        window::{HostInput, Screen, WindowSessions},
    };

    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let id = w.active_id().expect("document");
    let before = {
        let mut port = w.document_port(id, HostInput::Idle);
        port.edit(
            port.snapshot().expect("initial"),
            Edit::Replace {
                range: 0..0,
                value: "draft",
            },
        )
        .expect("edit");
        port.read().expect("edited")
    };
    *w.browser_mut() = engadin().1;
    toggle(w.browser_mut(), "Transport");
    settle(w.browser_mut());
    let child = target(w.browser(), "Timetable.csv");
    assert!(w.browser_mut().focus(&child));
    let call = w.capture_collapse(3).expect("option");
    let summary = w
        .collapse_all(call, 3, Some(HostInput::Idle))
        .expect("live");
    assert!(summary.changed);
    assert_eq!(
        summary.focused,
        Some(target(w.browser(), "Transport").key().id())
    );
    assert_eq!(w.active_id(), Some(id));
    let mut port = w.document_port(id, HostInput::Idle);
    assert_eq!(port.read().expect("unchanged"), before);
    port.edit(before.snapshot, Edit::Undo)
        .expect("undo original edit");
    assert_eq!(port.read().expect("initial").text, "");
    port.edit(port.snapshot().expect("undone"), Edit::Redo)
        .expect("redo original edit");
    assert_eq!(port.read().expect("restored").text, "draft");
}

#[test]
fn collapse_all_forgets_hidden_expansion_and_cancels_pending_reads() {
    let (_, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    toggle(&mut browser, "Route");
    settle(&mut browser);
    toggle(&mut browser, "Transport");
    assert!(collapse(&mut browser));
    assert!(!collapse(&mut browser));
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    assert_eq!(row(&browser, "Route").expanded, Some(false));
    toggle(&mut browser, "Route");
    let late = browser.next_work().expect("listing").run();
    let pass = target(&browser, "Pass.md");
    assert!(browser.focus(&pass));
    assert!(collapse(&mut browser));
    assert_eq!(focused(&browser), Some("Transport"));
    assert!(!browser.deliver(late));
    settle(&mut browser);
    assert_eq!(browser.drop_destination(&pass), None);
    assert_eq!(
        browser.check(&Operation::Trash { entry: pass }),
        Err(Reason::Stale)
    );
}

#[test]
fn drop_targets_are_folders_and_moves_reject_unexpanded_descendants() {
    use Destination::{Current, Entry, Root};
    let (disk, mut browser) = engadin();
    let transport = target(&browser, "Transport");
    let lake = target(&browser, "lake.md");
    assert_eq!(browser.drop_destination(&lake), Some(Current));
    assert_eq!(browser.drop_destination(&transport), Some(Entry(transport)));
    disk.put(&["Transport"], &[("lake.md", FILE), ("Route", FOLDER)]);
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let route = target(&browser, "Route");
    for folder in [transport, route] {
        assert_eq!(
            browser.check(&Operation::Move {
                entry: transport,
                to: Entry(folder)
            }),
            Err(Reason::Cycle)
        );
    }
    assert_eq!(
        browser.check(&Operation::Move {
            entry: lake,
            to: Entry(transport)
        }),
        Err(Reason::Exists)
    );
    assert_eq!(
        browser.check(&Operation::Move {
            entry: lake,
            to: Entry(route)
        }),
        Ok(Preview::Ready)
    );
    // Root files precede Transport in name order. Group folders to find the other row.
    browser.set_folders_first(true);
    let nested = target(&browser, "lake.md");
    assert_ne!(lake, nested);
    assert_eq!(browser.drop_destination(&nested), Some(Entry(transport)));
    assert_eq!(
        browser.check(&Operation::Move {
            entry: transport,
            to: Entry(nested)
        }),
        Err(Reason::Unsupported)
    );
    assert!(browser.enter(&transport));
    settle(&mut browser);
    let entry = target(&browser, "lake.md");
    assert_eq!(browser.drop_destination(&entry), Some(Current));
    assert_eq!(
        browser.check(&Operation::Move { entry, to: Current }),
        Ok(Preview::Unchanged)
    );
    assert_eq!(
        browser.check(&Operation::Move { entry, to: Root }),
        Ok(Preview::Ready)
    );
    assert_eq!(
        browser.check(&Operation::Trash { entry: lake }),
        Err(Reason::Stale)
    );
}

#[test]
fn inline_names_and_numbered_suggestions_use_all_siblings() {
    let disk = Disk::default();
    disk.put(
        &[],
        &[
            ("a.b.md", FILE),
            ("a.b copy.md", FILE),
            ("a.b copy 2.md", FOLDER),
            (".notes", FILE),
        ],
    );
    let mut browser = disk.browse();
    settle(&mut browser);
    browser.set_folders_first(true);
    let entry = target(&browser, "a.b.md");
    let folder = target(&browser, "a.b copy 2.md");
    let dot = target(&browser, ".notes");
    assert_eq!(
        browser.suggest_duplicate(&dot).as_deref(),
        Ok(".notes copy")
    );
    assert_eq!(browser.suggest_duplicate(&folder), Err(Reason::Unsupported));
    let rename = |entry, name: &str| Operation::Rename {
        entry,
        name: name.into(),
    };
    assert_eq!(
        browser.check(&rename(dot, ".notes.csv")),
        Ok(Preview::ExtensionChange)
    );
    assert_eq!(browser.check(&rename(folder, "Folder")), Ok(Preview::Ready));
    browser.set_filter("a.b.md");
    settle(&mut browser);
    assert_eq!(
        browser.suggest_duplicate(&entry).as_deref(),
        Ok("a.b copy 3.md")
    );
    assert_eq!(
        browser.check(&rename(entry, "a.b.md")),
        Ok(Preview::Unchanged)
    );
    assert_eq!(browser.check(&rename(entry, "new.md")), Ok(Preview::Ready));
    for name in ["new", "a.b.csv"] {
        assert_eq!(
            browser.check(&rename(entry, name)),
            Ok(Preview::ExtensionChange)
        );
    }
    assert_eq!(
        browser.check(&rename(entry, "a.b copy 2.md")),
        Err(Reason::Exists)
    );
    assert_eq!(
        browser.check(&rename(entry, "../x")),
        Err(Reason::InvalidName)
    );
    assert_eq!(
        browser.check(&Operation::Duplicate {
            entry,
            name: "a.b.md".into()
        }),
        Err(Reason::Exists)
    );
    assert_eq!(
        browser.check(&Operation::NewFile {
            at: Destination::Current,
            name: ".notes".into()
        }),
        Err(Reason::Exists)
    );
    assert_eq!(
        browser.check(&Operation::NewFolder {
            at: Destination::Root,
            name: String::new()
        }),
        Err(Reason::InvalidName)
    );
    assert!(browser.next_work().is_none());
}

#[test]
fn previews_reject_foreign_targets_and_never_follow_links() {
    let disk = Disk::default();
    disk.put(&[], &[("link", EntryKind::Link), ("folder", FOLDER)]);
    let mut browser = disk.browse();
    let mut other = disk.browse();
    settle(&mut browser);
    settle(&mut other);
    let foreign = target(&other, "folder");
    assert_eq!(
        browser.check(&Operation::Trash { entry: foreign }),
        Err(Reason::Stale)
    );
    assert_eq!(browser.drop_destination(&foreign), None);
    let entry = target(&browser, "link");
    let item = Destination::Entry(entry);
    for operation in [
        Operation::CopyPath { item },
        Operation::CopyRelativePath { item },
        Operation::Reveal { item },
    ] {
        assert_eq!(browser.check(&operation), Ok(Preview::Ready));
    }
    assert_eq!(
        browser.check(&Operation::Trash { entry }),
        Err(Reason::Link)
    );
    assert_eq!(
        browser.check(&Operation::NewFile {
            at: item,
            name: "note".into()
        }),
        Err(Reason::Link)
    );
    assert_eq!(browser.drop_destination(&entry), Some(Destination::Current));
    assert!(browser.next_work().is_none());
}

#[cfg(unix)]
#[test]
fn inline_rename_does_not_round_trip_a_lossy_name() {
    use std::os::unix::ffi::OsStringExt;
    let disk = Disk::default();
    disk.set(
        &[],
        Script::Entries(vec![FixtureEntry {
            name: OsString::from_vec(vec![0xff]),
            kind: FILE,
        }]),
    );
    let mut browser = disk.browse();
    settle(&mut browser);
    let entry = browser.row(0).expect("native file").target;
    assert_eq!(
        browser.check(&Operation::Rename {
            entry,
            name: "replacement".into()
        }),
        Err(Reason::InvalidName)
    );
    assert_eq!(browser.suggest_duplicate(&entry), Err(Reason::InvalidName));
}

#[test]
fn retained_names_survive_failed_refresh_and_retry() {
    let disk = Disk::default();
    disk.put(&[], &[("a.md", FILE), ("a copy.md", FILE)]);
    let mut browser = disk.browse();
    settle(&mut browser);
    let entry = target(&browser, "a.md");
    let check = |browser: &Browser| {
        assert_eq!(
            browser.active_state(Path::new("/Engadin/a.md")),
            ActiveState::Listed(entry)
        );
        assert_eq!(
            browser.check(&Operation::NewFile {
                at: Destination::Current,
                name: "a.md".into()
            }),
            Err(Reason::Exists)
        );
        assert_eq!(
            browser.suggest_duplicate(&entry).as_deref(),
            Ok("a copy 2.md")
        );
    };
    disk.set(&[], Script::Refused(BrowseError::Offline));
    browser.refresh();
    settle(&mut browser);
    assert_eq!(
        browser.state(),
        Some(FolderState::Failed(BrowseError::Offline))
    );
    check(&browser);
    browser.refresh();
    assert_eq!(browser.state(), Some(FolderState::Loading));
    check(&browser);
    settle(&mut browser);
    check(&browser);
}

#[test]
fn collapsing_during_search_keeps_focus_until_the_filter_is_cleared() {
    let (_, mut browser) = engadin();
    for label in ["Transport", "Route"] {
        toggle(&mut browser, label);
        settle(&mut browser);
    }
    browser.set_filter("pass");
    settle(&mut browser);
    assert!(browser.focus(&target(&browser, "Pass.md")));
    assert!(collapse(&mut browser));
    let focused = |b: &Browser| {
        b.row(b.focused_row().expect("focused"))
            .expect("row")
            .target
    };
    assert_eq!(focused(&browser), target(&browser, "Pass.md"));
    browser.set_filter("");
    assert_eq!(focused(&browser), target(&browser, "Transport"));
}

#[test]
fn dropping_over_links_and_unavailable_entries_uses_the_container_only() {
    let disk = Disk::default();
    disk.put(
        &[],
        &[("folder", FOLDER), ("unknown", EntryKind::Unavailable)],
    );
    disk.put(
        &["folder"],
        &[
            ("alias", EntryKind::Link),
            ("hidden", EntryKind::Unavailable),
        ],
    );
    let mut browser = disk.browse();
    settle(&mut browser);
    toggle(&mut browser, "folder");
    settle(&mut browser);
    let folder = target(&browser, "folder");
    assert_eq!(
        browser.drop_destination(&target(&browser, "unknown")),
        Some(Destination::Current)
    );
    for label in ["alias", "hidden"] {
        let entry = target(&browser, label);
        assert_eq!(
            browser.drop_destination(&entry),
            Some(Destination::Entry(folder))
        );
        assert!(
            browser
                .check(&Operation::Move {
                    entry,
                    to: Destination::Root
                })
                .is_err()
        );
    }
}

fn move_page(browser: &mut Browser, entry: Target, query: &str) -> (MoveWalk, FolderPage) {
    let walk = browser.move_walk(entry, query).expect("listed source");
    let reply = walk.next_page(|| false).expect("worker page");
    let (walk, page) = browser.deliver_move_page(reply).expect("live page");
    assert!(page.done);
    (walk, page)
}

#[test]
fn move_to_search_reaches_beyond_the_location_and_marks_the_source_parent() {
    let (disk, mut browser) = engadin();
    disk.put(&[], &[("Transport", FOLDER), ("Archive", FOLDER)]);
    disk.put(&["Archive"], &[("Winter", FOLDER)]);
    disk.put(&["Archive", "Winter"], &[]);
    assert!(browser.enter(&target(&browser, "Transport")));
    settle(&mut browser);
    toggle(&mut browser, "Route");
    settle(&mut browser);
    let entry = target(&browser, "Pass.md");
    let (mut walk, page) = move_page(&mut browser, entry, "");
    let here: Vec<_> = page.rows.iter().filter(|row| row.here_now).collect();
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].name, "Route");
    let to = Destination::Folder(here[0].token);
    assert_eq!(
        browser.check_move(&mut walk, &Operation::Move { entry, to }),
        Ok(Preview::Unchanged)
    );
    let root = &page.rows[0];
    assert_eq!(root.depth, 0);
    assert_eq!(
        browser.check_move(
            &mut walk,
            &Operation::Move {
                entry,
                to: Destination::Folder(root.token)
            }
        ),
        Ok(Preview::Ready)
    );

    let (mut search, page) = move_page(&mut browser, entry, " WIN ");
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].name, "Winter");
    let to = Destination::Folder(page.rows[0].token);
    let operation = Operation::Move { entry, to };
    let (preview, folder) = browser
        .resolve_move(&mut search, &operation)
        .expect("checked destination");
    assert_eq!(preview, Preview::Ready);
    assert_eq!(
        folder.components(),
        [OsStr::new("Archive"), OsStr::new("Winter")]
    );
    assert_eq!(
        browser.check_move(&mut walk, &operation),
        Err(Reason::Stale)
    );
    assert_eq!(
        browser.check_move(
            &mut search,
            &Operation::Move {
                entry: target(&browser, "Timetable.csv"),
                to
            }
        ),
        Err(Reason::Stale)
    );
    for request in [
        operation,
        Operation::NewFile {
            at: to,
            name: "a".into(),
        },
        Operation::NewFolder {
            at: to,
            name: "b".into(),
        },
        Operation::CopyPath { item: to },
        Operation::CopyRelativePath { item: to },
        Operation::Reveal { item: to },
    ] {
        assert_eq!(browser.check(&request), Err(Reason::Stale));
        if !matches!(request, Operation::Move { .. }) {
            assert_eq!(
                browser.check_move(&mut search, &request),
                Err(Reason::Stale)
            );
        }
    }
}

#[test]
fn move_to_checks_unexpanded_cycles_and_cached_collisions() {
    let (disk, mut browser) = engadin();
    let entry = target(&browser, "Transport");
    let (mut walk, page) = move_page(&mut browser, entry, "");
    assert_eq!(page.rows.len(), 3);
    for row in page.rows.iter().skip(1) {
        let to = Destination::Folder(row.token);
        assert_eq!(
            browser.check_move(&mut walk, &Operation::Move { entry, to }),
            Err(Reason::Cycle)
        );
    }
    disk.put(&["Transport"], &[("lake.md", FILE)]);
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    toggle(&mut browser, "Transport");
    let entry = target(&browser, "lake.md");
    let (mut walk, page) = move_page(&mut browser, entry, "transport");
    let to = Destination::Folder(page.rows[0].token);
    assert_eq!(
        browser.check_move(&mut walk, &Operation::Move { entry, to }),
        Err(Reason::Exists)
    );
}

#[test]
fn move_to_retires_pages_and_tokens_even_when_the_source_key_survives() {
    use pell_views::presentation::sidebar::FolderWalkError;
    let (_, mut browser) = engadin();
    let entry = target(&browser, "lake.md");
    let (mut walk, page) = move_page(&mut browser, entry, "route");
    let operation = Operation::Move {
        entry,
        to: Destination::Folder(page.rows[0].token),
    };
    let pending = || browser.move_walk(entry, "").expect("walk");
    let reply = pending().next_page(|| false).expect("worker page");
    let queued = pending();
    browser.refresh();
    assert!(matches!(
        queued.next_page(|| false),
        Err(FolderWalkError::Stale)
    ));
    assert!(matches!(
        browser.deliver_move_page(reply),
        Err(FolderWalkError::Stale)
    ));
    assert_eq!(
        browser.check_move(&mut walk, &operation),
        Err(Reason::Stale)
    );
    let during = browser
        .move_walk(entry, "")
        .expect("old rows")
        .next_page(|| false)
        .expect("page");
    settle(&mut browser);
    assert_eq!(target(&browser, "lake.md"), entry);
    assert!(matches!(
        browser.deliver_move_page(during),
        Err(FolderWalkError::Stale)
    ));

    let (mut walk, page) = move_page(&mut browser, entry, "route");
    let operation = Operation::Move {
        entry,
        to: Destination::Folder(page.rows[0].token),
    };
    let (_, other) = engadin();
    assert_eq!(other.check_move(&mut walk, &operation), Err(Reason::Stale));
    assert_eq!(
        browser.check_move(&mut walk, &operation),
        Ok(Preview::Ready)
    );
    assert!(browser.enter(&target(&browser, "Transport")));
    assert!(browser.back());
    assert_eq!(target(&browser, "lake.md"), entry);
    assert_eq!(
        browser.check_move(&mut walk, &operation),
        Err(Reason::Stale)
    );
}

#[test]
fn hiding_the_move_source_retires_its_pending_page() {
    let (_, mut browser) = engadin();
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let entry = target(&browser, "Timetable.csv");
    let reply = browser
        .move_walk(entry, "")
        .expect("visible")
        .next_page(|| false)
        .expect("page");
    toggle(&mut browser, "Transport");
    assert!(browser.move_walk(entry, "").is_err());
    assert!(browser.deliver_move_page(reply).is_err());
}

#[test]
fn native_move_request_requires_the_issuing_walk_and_a_change() {
    let (_, mut browser) = engadin();
    let entry = target(&browser, "lake.md");
    let gesture = browser.move_gesture(entry).expect("gesture");
    let (mut walk, page) = move_page(&mut browser, entry, "route");
    let op = Operation::Move {
        entry,
        to: Destination::Folder(page.rows[0].token),
    };
    assert!(matches!(
        browser.move_request(&gesture, &op, None),
        Err(Reason::Stale)
    ));
    assert!(matches!(
        browser.move_request(&gesture, &op, Some(&mut walk)),
        Ok(Some(_))
    ));
    assert!(matches!(
        browser.move_request(
            &gesture,
            &Operation::Move {
                entry,
                to: Destination::Current
            },
            None
        ),
        Ok(None)
    ));
    browser.refresh();
    assert!(matches!(
        browser.move_request(&gesture, &op, Some(&mut walk)),
        Err(Reason::Stale)
    ));
}

#[test]
fn refresh_and_back_retire_direct_gestures_and_pending_pins() {
    let (_, mut browser) = engadin();
    for back in [false, true] {
        let entry = target(&browser, "lake.md");
        let gesture = browser.move_gesture(entry).expect("start");
        let rename = Operation::Rename {
            entry,
            name: "ridge.md".into(),
        };
        let drag = Operation::Move {
            entry,
            to: Destination::Entry(target(&browser, "Transport")),
        };
        let work = browser
            .move_request(&gesture, &rename, None)
            .expect("fresh")
            .expect("pin");
        let completed = browser
            .move_request(&gesture, &drag, None)
            .expect("fresh drag")
            .expect("pin")
            .run();
        if back {
            assert!(browser.enter(&target(&browser, "Transport")));
            assert!(browser.back());
        } else {
            browser.refresh();
        }
        settle(&mut browser);
        assert_eq!(target(&browser, "lake.md"), entry);
        assert!(!gesture.live());
        for operation in [&rename, &drag] {
            assert!(matches!(
                browser.move_request(&gesture, operation, None),
                Err(Reason::Stale)
            ));
        }
        assert!(matches!(
            browser.deliver_move_pin(completed),
            Err(Reason::Stale)
        ));
        assert!(matches!(
            browser.deliver_move_pin(work.run()),
            Err(Reason::Stale)
        ));
    }
}

#[test]
fn hover_expansion_preserves_the_drag_until_a_fresh_drop() {
    let (disk, mut browser) = engadin();
    let mut entries = many(600);
    entries.extend(listed(&[("Route", FOLDER)]));
    disk.set(&["Transport"], Script::Entries(entries));
    let entry = target(&browser, "lake.md");
    let gesture = browser.move_gesture(entry).expect("start drag");
    let walk = browser.move_walk(entry, "").expect("chooser");
    toggle(&mut browser, "Transport");
    assert!(gesture.live());
    assert!(matches!(
        walk.next_page(|| false),
        Err(pell_views::presentation::sidebar::FolderWalkError::Stale)
    ));
    assert!(step(&mut browser));
    assert_eq!(row(&browser, "Transport").state, Some(FolderState::Loading));
    assert!(gesture.live());
    settle(&mut browser);
    assert!(gesture.live());
    let route = target(&browser, "Route");
    let to = browser
        .drop_destination(&route)
        .expect("newly visible destination");
    assert_eq!(to, Destination::Entry(route));
    let drag = Operation::Move { entry, to };
    let pin = |browser: &Browser| {
        browser
            .move_request(&gesture, &drag, None)
            .expect("original drag")
            .expect("pin")
            .run()
    };
    let first = pin(&browser);
    assert!(matches!(
        browser.deliver_move_pin(first),
        Err(Reason::Unsupported)
    ));
    let pending = pin(&browser);
    toggle(&mut browser, "Transport");
    assert!(gesture.live());
    assert_eq!(browser.drop_destination(&route), None);
    assert!(matches!(
        browser.move_request(&gesture, &drag, None),
        Err(Reason::Stale)
    ));
    assert!(matches!(
        browser.deliver_move_pin(pending),
        Err(Reason::Stale)
    ));
}

#[test]
fn retrying_a_source_ancestor_retires_nested_drags() {
    let (_, mut browser) = engadin();
    for folder in ["Transport", "Route"] {
        toggle(&mut browser, folder);
        settle(&mut browser);
    }
    let entry = target(&browser, "Pass.md");
    let gesture = browser.move_gesture(entry).expect("drag");
    let transport = target(&browser, "Transport");
    assert!(browser.retry(&transport));
    assert!(!gesture.live());
    let during = browser.move_gesture(entry).expect("retained source");
    settle(&mut browser);
    assert_eq!(target(&browser, "Pass.md"), entry);
    assert!(!during.live());
}

#[test]
fn filtered_hover_preserves_the_visible_source_until_the_query_changes() {
    let (_, mut browser) = engadin();
    browser.set_filter("a");
    settle(&mut browser);
    let entry = target(&browser, "lake.md");
    let gesture = browser.move_gesture(entry).expect("filtered drag");
    toggle(&mut browser, "Transport");
    settle(&mut browser);
    let to = Destination::Entry(target(&browser, "Transport"));
    let operation = Operation::Move { entry, to };
    assert!(matches!(
        browser.move_request(&gesture, &operation, None),
        Ok(Some(_))
    ));
    browser.set_filter("lake");
    assert!(!gesture.live());
    assert!(matches!(
        browser.move_request(&gesture, &operation, None),
        Err(Reason::Stale)
    ));
}

mod drag_preview {
    use super::{
        Browser, EntryKind, FILE, FOLDER, FolderState, Reason, engadin, enter, row, settle, target,
        toggle,
    };
    use pell_views::window::browser::{
        DragHit::{Current, Row},
        DragPreview::{Resolved, StaleHit, StaleSource},
        DragReceiver,
        DragVerdict::{NoKnownConflict, Refused, Unchanged},
    };

    #[test]
    fn current_means_the_displayed_folder_at_any_depth() {
        fn check(browser: &mut Browser, source: &str, sibling: &str) {
            let gesture = browser.move_gesture(target(browser, source)).expect("drag");
            for hit in [Current, Row(target(browser, sibling))] {
                assert_eq!(
                    browser.drag_preview(&gesture, hit),
                    Resolved {
                        receiver: DragReceiver::Current,
                        verdict: Unchanged,
                    }
                );
            }
        }

        let (_, mut browser) = engadin();
        check(&mut browser, "lake.md", "Huts.csv");
        enter(&mut browser, "Transport");
        check(&mut browser, "Route", "Timetable.csv");
    }

    #[test]
    fn non_folder_hits_identify_only_the_parent_even_for_a_cycle() {
        let (disk, mut browser) = engadin();
        disk.put(
            &["Transport"],
            &[
                ("note", FILE),
                ("alias", EntryKind::Link),
                ("unknown", EntryKind::Unavailable),
            ],
        );
        toggle(&mut browser, "Transport");
        settle(&mut browser);
        let folder = target(&browser, "Transport");
        let receiver = DragReceiver::Folder(folder.key());
        let lake = browser
            .move_gesture(target(&browser, "lake.md"))
            .expect("drag");
        let note = browser
            .move_gesture(target(&browser, "note"))
            .expect("drag");
        let transport = browser.move_gesture(folder).expect("drag");
        for label in ["note", "alias", "unknown"] {
            let hit = Row(target(&browser, label));
            for (gesture, verdict) in [
                (&lake, NoKnownConflict),
                (&note, Unchanged),
                (&transport, Refused(Reason::Cycle)),
            ] {
                assert_eq!(
                    browser.drag_preview(gesture, hit),
                    Resolved { receiver, verdict }
                );
            }
        }
    }

    #[test]
    fn expansion_and_refresh_recheck_loaded_names_for_the_original_drag() {
        let (disk, mut browser) = engadin();
        disk.put(
            &["Transport"],
            &[
                ("lake.md", FILE),
                ("Route", FOLDER),
                ("Timetable.csv", FILE),
            ],
        );
        let lake = target(&browser, "lake.md");
        let gesture = browser.move_gesture(lake).expect("drag");
        let folder = target(&browser, "Transport");
        let preview = |browser: &Browser, hit| browser.drag_preview(&gesture, Row(hit));
        let transport = |verdict| Resolved {
            receiver: DragReceiver::Folder(folder.key()),
            verdict,
        };
        assert_eq!(preview(&browser, folder), transport(NoKnownConflict));
        assert_eq!(
            row(&browser, "Transport").state,
            Some(FolderState::Unlisted)
        );
        assert!(browser.next_work().is_none());

        toggle(&mut browser, "Transport");
        settle(&mut browser);
        let file = target(&browser, "Timetable.csv");
        let route = target(&browser, "Route");
        for hit in [folder, file] {
            assert_eq!(preview(&browser, hit), transport(Refused(Reason::Exists)));
        }
        assert_eq!(
            preview(&browser, route),
            Resolved {
                receiver: DragReceiver::Folder(route.key()),
                verdict: NoKnownConflict,
            }
        );

        disk.put(&["Transport"], &[("Timetable.csv", FILE)]);
        assert!(browser.retry(&folder));
        settle(&mut browser);
        assert_eq!(preview(&browser, route), StaleHit);
        assert_eq!(preview(&browser, file), transport(NoKnownConflict));
        toggle(&mut browser, "Transport");
        assert_eq!(preview(&browser, file), StaleHit);
        assert_eq!(preview(&browser, folder), transport(NoKnownConflict));

        browser.refresh();
        settle(&mut browser);
        assert_eq!(target(&browser, "lake.md"), lake);
        assert_eq!(preview(&browser, folder), StaleSource);
        assert_eq!(preview(&browser, file), StaleSource);
    }

    #[test]
    fn a_live_gesture_belongs_to_one_browser() {
        let (_, mut browser) = engadin();
        let (_, other) = engadin();
        let lake = target(&browser, "lake.md");
        let gesture = browser.move_gesture(lake).expect("drag");
        assert!(gesture.live());
        assert_eq!(
            other.drag_preview(&gesture, Row(target(&other, "Transport"))),
            StaleSource
        );
    }
}
