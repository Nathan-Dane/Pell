use pell_actions::browse::{BrowseFiles, FixtureEntry, FixtureFolder};
use pell_views::{
    presentation::sidebar::{BrowseError, EntryKind, FolderState, Target},
    window::browser::{Browser, ShowState},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const DEEP: &str = "/root/a/b/note";
const TOP: &str = "/root/top";

fn entry(name: &str, kind: EntryKind) -> FixtureEntry {
    FixtureEntry {
        name: name.into(),
        kind,
    }
}

fn browse() -> (Browser, Arc<AtomicUsize>) {
    use EntryKind::{File, Folder, Link};
    let count = Arc::new(AtomicUsize::new(0));
    let reads = count.clone();
    let mut browser = Browser::new(BrowseFiles::fixture(move |names| {
        reads.fetch_add(1, Ordering::Relaxed);
        let entries = match names {
            [] => vec![
                entry("a", Folder),
                entry("top", File),
                entry("alias", Link),
                entry("locked", Folder),
            ],
            [a] if a == "a" => vec![entry("b", Folder)],
            [a, b] if a == "a" && b == "b" => vec![entry("note", File)],
            [locked] if locked == "locked" => return Err(BrowseError::Denied),
            _ => panic!("unexpected listing {names:?}"),
        };
        Ok(FixtureFolder::new(entries.into_iter().map(Ok)))
    }));
    assert!(!browser.can_show(Path::new(TOP)));
    let pick = browser.begin_choice();
    assert!(browser.finish_choice(pick, Some("/root".into())));
    settle(&mut browser);
    (browser, count)
}

fn settle(browser: &mut Browser) {
    for _ in 0..32 {
        let Some(work) = browser.next_work() else {
            return;
        };
        browser.deliver(work.run());
    }
    panic!("listing did not settle");
}

fn target(browser: &Browser, name: &str) -> Target {
    browser
        .rows(0..browser.count())
        .find(|row| row.label == name)
        .expect("visible row")
        .target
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
fn availability_is_lexical_and_lookup_is_exact() {
    let (mut browser, reads) = browse();
    for invalid in ["/root", "/rooted/top", "/root/a/../top", "top"] {
        assert!(!browser.can_show(Path::new(invalid)));
        assert_eq!(browser.show(Path::new(invalid)), ShowState::Idle);
    }
    assert!(browser.can_show(Path::new(DEEP)));
    assert!(browser.can_show(Path::new("/root/alias/note")));
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(
        browser.show(Path::new("/root/alias/note")),
        ShowState::Missing("root".into())
    );
    assert_eq!(browser.show(Path::new("/root/Top")), ShowState::Waiting);
    settle(&mut browser);
    assert_eq!(browser.show_state(), &ShowState::Missing("root".into()));
    assert_eq!(reads.load(Ordering::Relaxed), 2);
}

#[test]
fn expand_only_the_chain_and_reuse_closed_listings_without_moving_focus() {
    let (mut browser, reads) = browse();
    let top = target(&browser, "top");
    assert!(browser.focus(&top));
    assert!(browser.select(&top));
    assert_eq!(browser.show(Path::new(DEEP)), ShowState::Waiting);
    let first = browser.next_work().expect("a");
    assert!(browser.next_work().is_none());
    browser.deliver(first.run());
    assert_eq!(browser.show_state(), &ShowState::Waiting);
    settle(&mut browser);
    let note = target(&browser, "note");
    assert_eq!(browser.show_state(), &ShowState::Listed(note));
    assert!(collapse(&mut browser));
    assert_eq!(browser.show(Path::new(DEEP)), ShowState::Listed(note));
    settle(&mut browser);
    assert_eq!(reads.load(Ordering::Relaxed), 3);
    for row in [browser.focused_row(), browser.selected_row()] {
        assert_eq!(
            browser.row(row.expect("retained")).expect("row").target,
            top
        );
    }
}

#[test]
fn pending_ready_rows_cannot_prove_a_match_or_a_miss() {
    let (mut browser, reads) = browse();
    browser.refresh();
    assert_eq!(browser.state(), Some(FolderState::Ready));
    assert_eq!(browser.show(Path::new(TOP)), ShowState::Waiting);
    assert_eq!(browser.show(Path::new("/root/gone")), ShowState::Waiting);
    settle(&mut browser);
    assert_eq!(browser.show_state(), &ShowState::Missing("root".into()));
    assert_eq!(reads.load(Ordering::Relaxed), 2);
    assert_eq!(
        browser.show(Path::new("/root/locked/file")),
        ShowState::Waiting
    );
    settle(&mut browser);
    assert_eq!(
        browser.show_state(),
        &ShowState::Failed("locked".into(), BrowseError::Denied)
    );
}

#[test]
fn only_the_current_browser_and_prompt_can_clear_search() {
    let (mut browser, _) = browse();
    let (mut other, _) = browse();
    for b in [&mut browser, &mut other] {
        b.set_filter("top");
        assert_eq!(b.show(Path::new(TOP)), ShowState::Waiting);
        settle(b);
        assert_eq!(b.show_state(), &ShowState::Listed(target(b, "top")));
    }
    let ShowState::Filtered(old) = browser.show(Path::new(DEEP)) else {
        panic!("prompt")
    };
    let ShowState::Filtered(current) = browser.show(Path::new(DEEP)) else {
        panic!("prompt")
    };
    assert!(matches!(
        other.show(Path::new(DEEP)),
        ShowState::Filtered(_)
    ));
    assert!(!other.continue_show(current));
    assert!(!browser.continue_show(old));
    assert_eq!(browser.filter(), "top");
    assert!(browser.continue_show(current));
    assert!(!browser.continue_show(current));
    assert_eq!(browser.filter(), "");
    settle(&mut browser);
    assert_eq!(
        browser.show_state(),
        &ShowState::Listed(target(&browser, "note"))
    );
}

#[test]
fn outside_consent_visits_the_pick_and_back_retires_the_request() {
    let (mut browser, _) = browse();
    let a = target(&browser, "a");
    assert!(browser.enter(&a));
    settle(&mut browser);
    browser.set_filter("b");
    let ShowState::Outside(token) = browser.show(Path::new(TOP)) else {
        panic!("outside first")
    };
    assert!(browser.is_below_picked());
    assert_eq!(browser.filter(), "b");
    assert!(browser.continue_show(token));
    assert!(!browser.is_below_picked());
    assert!(!browser.continue_show(token));
    assert!(browser.back());
    settle(&mut browser);
    assert!(browser.is_below_picked());
    assert_eq!(browser.show_state(), &ShowState::Idle);
}

#[test]
fn refused_collapse_preserves_show_and_move_until_a_live_release() {
    use pell_views::window::{
        CollapseRefusal, HostInput, WindowSessions,
        browser::{DragHit, DragPreview},
    };
    let mut w = WindowSessions::empty();
    *w.browser_mut() = browse().0;
    let top = target(w.browser(), "top");
    assert_eq!(w.browser_mut().show(Path::new(DEEP)), ShowState::Waiting);
    let gesture = w.browser_mut().move_gesture(top).expect("live move");
    let idle = Some(HostInput::Idle);
    let replaced = w.capture_collapse(7).expect("original");
    let held = w.capture_collapse(7).expect("replacement");
    assert_eq!(
        w.collapse_all(replaced, 8, None),
        Err(CollapseRefusal::Denied)
    );
    assert_eq!(
        w.collapse_all(held, 8, Some(HostInput::Held)),
        Err(CollapseRefusal::Busy)
    );
    let unknown = w.capture_collapse(7).expect("unknown");
    assert_eq!(w.collapse_all(unknown, 7, None), Err(CollapseRefusal::Busy));
    let stale = w.capture_collapse(7).expect("old mount");
    assert_eq!(w.collapse_all(stale, 8, idle), Err(CollapseRefusal::Stale));
    assert_eq!(w.browser().show_state(), &ShowState::Waiting);
    assert!(matches!(
        w.browser().drag_preview(&gesture, DragHit::Current),
        DragPreview::Resolved { .. }
    ));
    let live = w.capture_collapse(8).expect("current mount");
    assert!(w.collapse_all(live, 8, idle).expect("admitted").changed);
    assert_eq!(w.browser().show_state(), &ShowState::Idle);
    assert_eq!(
        w.browser().drag_preview(&gesture, DragHit::Current),
        DragPreview::StaleSource
    );
    let again = w.browser_mut().move_gesture(top).expect("new move");
    let unchanged = w.capture_collapse(9).expect("no expansion");
    assert!(
        !w.collapse_all(unchanged, 9, idle)
            .expect("admitted")
            .changed
    );
    assert_eq!(
        w.browser().drag_preview(&again, DragHit::Current),
        DragPreview::StaleSource
    );
}

#[test]
fn late_replies_cannot_restart_a_cancelled_walk() {
    for action in 0..7 {
        let (mut browser, reads) = browse();
        let a = target(&browser, "a");
        assert_eq!(browser.show(Path::new(DEEP)), ShowState::Waiting);
        let late = browser.next_work().expect("a").run();
        match action {
            0 => browser.cancel_show(),
            1 => assert!(browser.toggle(&a)),
            2 => assert!(collapse(&mut browser)),
            3 => browser.set_filter("top"),
            4 => {
                let _picker = browser.begin_choice();
            }
            5 => assert!(browser.enter(&a)),
            _ => assert_eq!(
                browser.show(Path::new(TOP)),
                ShowState::Listed(target(&browser, "top"))
            ),
        }
        browser.deliver(late);
        settle(&mut browser);
        if action == 6 {
            assert_eq!(
                browser.show_state(),
                &ShowState::Listed(target(&browser, "top"))
            );
        } else {
            assert_eq!(browser.show_state(), &ShowState::Idle);
        }
        assert_eq!(
            reads.load(Ordering::Relaxed),
            if action == 5 { 3 } else { 2 }
        );
    }
}

#[test]
fn checked_refresh_keeps_pending_show_and_rejects_its_old_listing() {
    use pell_views::window::{CollapseRefusal, HostInput, WindowSessions};

    let mut w = WindowSessions::empty();
    *w.browser_mut() = browse().0;
    assert_eq!(w.browser_mut().show(Path::new(DEEP)), ShowState::Waiting);
    let late = w.browser_mut().next_work().expect("a").run();
    let held = w.capture_options(1).expect("first menu");
    assert_eq!(
        w.refresh_folder(held.refresh, 1, Some(HostInput::Held)),
        Err(CollapseRefusal::Busy)
    );
    assert_eq!(w.browser().show_state(), &ShowState::Waiting);
    assert!(w.browser_mut().next_work().is_none());
    let current = w.capture_options(2).expect("next menu");
    w.refresh_folder(current.refresh, 2, Some(HostInput::Idle))
        .expect("refresh");
    assert!(!w.browser_mut().deliver(late));
    assert_eq!(w.browser().show_state(), &ShowState::Waiting);
    settle(w.browser_mut());
    assert_eq!(
        w.browser().show_state(),
        &ShowState::Listed(target(w.browser(), "note"))
    );
}

#[test]
fn refresh_replaces_in_flight_work_without_cancelling_show() {
    let (mut browser, _) = browse();
    assert_eq!(browser.show(Path::new(DEEP)), ShowState::Waiting);
    let late = browser.next_work().expect("a").run();
    browser.refresh();
    browser.deliver(late);
    assert_eq!(browser.show_state(), &ShowState::Waiting);
    settle(&mut browser);
    assert_eq!(
        browser.show_state(),
        &ShowState::Listed(target(&browser, "note"))
    );
}

#[test]
fn a_child_refresh_that_finishes_first_is_still_fresh() {
    let (mut browser, reads) = browse();
    let a = target(&browser, "a");
    assert!(browser.toggle(&a));
    settle(&mut browser);
    browser.refresh();
    assert_eq!(browser.show(Path::new("/root/a/gone")), ShowState::Waiting);
    let parent = browser.next_work().expect("root");
    let child = browser.next_work().expect("a");
    browser.deliver(child.run());
    assert_eq!(browser.show_state(), &ShowState::Waiting);
    browser.deliver(parent.run());
    settle(&mut browser);
    assert_eq!(browser.show_state(), &ShowState::Missing("a".into()));
    assert_eq!(reads.load(Ordering::Relaxed), 4);
}

#[test]
fn a_child_refresh_during_search_consent_counts_without_resuming_show() {
    let (mut browser, reads) = browse();
    let a = target(&browser, "a");
    assert!(browser.toggle(&a));
    settle(&mut browser);
    browser.set_filter("top");
    settle(&mut browser);
    browser.refresh();
    assert_eq!(browser.show(Path::new("/root/a/gone")), ShowState::Waiting);

    let parent = browser.next_work().expect("root");
    let child = browser.next_work().expect("a");
    browser.deliver(parent.run());
    // Let the new search projection arrive while the child is in flight.
    settle(&mut browser);
    let ShowState::Filtered(token) = *browser.show_state() else {
        panic!("expected consent to clear search")
    };
    browser.deliver(child.run());
    assert_eq!(browser.show_state(), &ShowState::Filtered(token));
    assert_eq!(browser.filter(), "top");
    assert!(browser.continue_show(token));
    assert!(!browser.continue_show(token));
    settle(&mut browser);
    assert_eq!(browser.show_state(), &ShowState::Missing("a".into()));
    assert_eq!(reads.load(Ordering::Relaxed), 4);
}
