use super::*;

#[test]
fn background_add_preserves_mount_and_invalidates_an_older_close() {
    let mut workspace = Workspace::new("active");
    let origin = workspace.active_id().expect("active item");
    workspace.begin_tab_close();
    let incoming = workspace.add_background("incoming");
    assert_eq!(workspace.active_id(), Some(origin));
    assert_eq!(workspace.finish_close(), CloseStep::Stale);
    assert!(workspace.activate(incoming));
    assert_eq!(workspace.active(), Some(&"incoming"));
}

#[test]
fn tab_close_only_retires_its_target() {
    let mut w = Workspace::new("a");
    let a = w.active_id().expect("active item");
    let b = w.add("b");
    let c = w.add("c");
    assert!(w.activate(b));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(b));
    assert_eq!(w.active_id(), Some(c));
    assert_eq!(w.position(c), Some(1));
    assert!(!w.activate(b));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(c));
    assert_eq!(w.active_id(), Some(a));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(a));
    assert_eq!((w.count(), w.active_id(), w.active()), (0, None, None));
    assert_eq!(w.finish_close(), CloseStep::Stale);
}

/// A workspace whose only item has closed.
fn emptied() -> Workspace<&'static str> {
    let mut w = Workspace::new("closed");
    let closed = w.active_id().expect("active item");
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(closed));
    w
}

#[test]
fn an_empty_workspace_has_no_tab_to_close_but_its_window_can() {
    let mut w = emptied();
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Stale);
    w.begin_window_close(|_| panic!("nothing to review"));
    assert_eq!(w.cancel_close(), None);
    assert_eq!(w.finish_close(), CloseStep::Stale);
    w.begin_window_close(|_| panic!("nothing to review"));
    assert_eq!(w.finish_close(), CloseStep::Window);
}

#[test]
fn the_first_item_in_an_empty_workspace_is_always_active() {
    type Add = fn(&mut Workspace<&'static str>, &'static str) -> OpenId;
    let adds: [Add; 3] = [
        Workspace::add,
        Workspace::add_background,
        Workspace::replace_active,
    ];
    for add in adds {
        let mut w = emptied();
        w.begin_window_close(|_| true);
        let first = add(&mut w, "first");
        assert_eq!((w.active_id(), w.active()), (Some(first), Some(&"first")));
        // A close that began while empty never reviewed this item.
        assert_eq!(w.finish_close(), CloseStep::Stale);
        w.add_background("second");
        assert_eq!((w.count(), w.active_id()), (2, Some(first)));
    }
}

#[test]
fn work_begun_while_empty_never_claims_a_later_item() {
    let mut w = emptied();
    assert!(!w.reserve_write(1));
    assert_eq!(w.writer(), None);
    assert!(w.reserve_open(2));
    assert_eq!(w.resolve_open(2, false), Some(true));
    assert!(w.reserve_open(3));
    w.add_background("first");
    assert_eq!(w.resolve_open(3, false), Some(false));
}

#[test]
fn the_first_open_to_finish_in_an_empty_workspace_takes_focus() {
    for (early, late) in [(1, 2), (2, 1)] {
        let mut w = emptied();
        assert!(w.reserve_open(1) && w.reserve_open(2));
        // A recheck keeps the slot and settles focus on final delivery.
        assert_eq!(w.resolve_open(early, true), Some(true));
        assert_eq!(w.resolve_open(early, false), Some(true));
        let first = w.add("first");
        assert_eq!(w.resolve_open(late, false), Some(false));
        assert_eq!((w.active_id(), w.opening()), (Some(first), false));
    }
}

#[test]
fn the_last_item_can_close_after_a_cancelled_quit() {
    let mut w = Workspace::new("only");
    let only = w.active_id().expect("active item");
    assert!(w.reserve_open(1));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Stale);
    w.begin_window_close(|_| true);
    assert_eq!(w.cancel_close(), Some(only));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(only));
    // The read abandoned by the quit still settles without an item.
    assert_eq!(w.resolve_open(1, false), None);
    assert_eq!(w.count(), 0);
}

#[test]
fn replacement_and_unexpected_switch_invalidate_close() {
    let mut w = Workspace::new("a");
    let first = w.active_id().expect("active item");
    let second = w.add("b");
    w.begin_tab_close();
    assert!(w.activate(first));
    assert_eq!(w.finish_close(), CloseStep::Stale);
    w.begin_window_close(|_| true);
    assert_eq!(w.finish_close(), CloseStep::Review(second));
    assert!(w.activate(second));
    let replacement = w.replace_active("copy");
    assert_eq!(w.finish_close(), CloseStep::Stale);
    assert!(!w.activate(second));
    assert_eq!(w.active_id(), Some(replacement));
    w.begin_window_close(|_| true);
    assert_eq!(w.finish_close(), CloseStep::Review(first));
    assert!(w.activate(first));
    assert_eq!(w.finish_close(), CloseStep::Window);
}

#[test]
fn generation_and_owner_must_both_match_before_settlement() {
    let mut w = Workspace::new("first");
    let owner = w.active_id().expect("active item");
    assert!(w.reserve_write(3));
    assert!(!w.reserve_open(4));
    assert!(!w.reserve_write(4));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Stale);
    let next = w.add("second");
    assert!(w.settle_write(4).is_none());
    assert_eq!(w.writer(), Some(owner));
    assert_eq!(w.settle_write(3), Some(owner));
    assert_eq!(w.active_id(), Some(next));
    assert!(w.settle_write(3).is_none());

    assert!(w.reserve_write(5));
    w.replace_active("replacement");
    assert_eq!(w.settle_write(5), Some(next));
    assert!(w.position(next).is_none());
    assert_eq!(w.writer(), None);
    assert_eq!(w.active(), Some(&"replacement"));
}

#[test]
fn cancelled_quit_keeps_abandoned_slots_until_reply() {
    let mut w = Workspace::new("active");
    for id in 1..=8 {
        assert!(w.reserve_open(id));
    }
    w.abandon_opens_for_window_close();
    assert!(!w.opening());
    assert!(!w.reserve_open(9));
    w.begin_window_close(|_| true);
    assert_eq!(w.cancel_close(), w.active_id());
    assert!(!w.reserve_open(9));
    assert_eq!(w.resolve_open(1, false), None);
    assert!(w.reserve_open(9));
    assert_eq!(w.resolve_open(1, false), None);
    // Probe capacity without withdrawing the focus claim of Open 9.
    assert!(!w.reserve_read(10, false));
    assert_eq!(w.resolve_open(9, true), Some(true));
    assert!(!w.reserve_write(10));
    assert_eq!(w.resolve_open(9, false), Some(true));
    assert_eq!(w.resolve_open(9, false), None);
    assert!(w.reserve_write(10));
}

#[test]
fn relocation_takes_the_target_place_and_keeps_the_active_item() {
    let mut w = Workspace::new("a");
    let a = w.active_id().expect("active item");
    let b = w.add("b");
    let c = w.add("c");
    let d = w.add("d");
    assert!(w.activate(b));
    let order = |w: &Workspace<_>| w.items().map(|(id, _)| id).collect::<Vec<_>>();
    for (id, target, expected) in [
        (a, c, [b, c, a, d]),
        (d, b, [d, b, c, a]),
        (b, a, [d, c, a, b]),
        (b, d, [b, d, c, a]),
    ] {
        assert!(w.relocate(id, target));
        assert_eq!(order(&w), expected);
        assert_eq!((w.active_id(), w.active()), (Some(b), Some(&"b")));
    }
    assert!(!w.relocate(b, b));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(b));
    assert!(!w.relocate(b, d) && !w.relocate(d, b));
    assert_eq!(order(&w), [d, c, a]);
}

#[test]
fn relocation_waits_for_a_close_and_leaves_its_sequence_alone() {
    let mut w = Workspace::new("a");
    let a = w.active_id().expect("active item");
    let b = w.add("b");
    w.begin_tab_close();
    assert!(!w.relocate(a, b));
    assert_eq!(w.cancel_close(), None);
    assert!(w.relocate(a, b));
    w.begin_window_close(|_| true);
    assert!(!w.relocate(b, a));
    assert_eq!(w.finish_close(), CloseStep::Review(a));
    assert!(!w.relocate(b, a));
    assert_eq!(w.cancel_close(), Some(b));
    assert!(w.relocate(b, a));
    assert_eq!(w.position(a), Some(0));
}

#[test]
fn relocation_keeps_pending_jobs_with_their_owner() {
    let mut w = Workspace::new("a");
    let a = w.active_id().expect("active item");
    let b = w.add("b");
    assert!(w.reserve_open(1));
    assert!(w.relocate(b, a));
    // The request keeps its claim on focus because its source is still active.
    assert_eq!(w.resolve_open(1, false), Some(true));
    assert!(w.reserve_write(2));
    assert!(w.relocate(a, b));
    assert_eq!(w.writer(), Some(b));
    assert_eq!(w.settle_write(2), Some(b));
}

#[test]
fn cancel_open_preserves_another_requests_focus() {
    let mut w = Workspace::new("active");
    assert!(w.reserve_open(1) && w.reserve_open(2));
    assert!(!w.cancel_open(3));
    assert!(w.cancel_open(1));
    assert!(!w.cancel_open(1));
    assert!(w.opening());
    assert_eq!(w.resolve_open(1, true), None);
    assert_eq!(w.resolve_open(2, false), Some(true));
    assert!(!w.cancel_open(2));
}

#[test]
fn cancel_open_keeps_capacity_charged_until_delivery() {
    let mut w = Workspace::<()>::empty();
    for generation in 1..=8 {
        assert!(w.reserve_open(generation));
        assert!(w.cancel_open(generation));
        assert!(!w.opening());
    }
    assert!(!w.reserve_open(9));
    assert_eq!(w.resolve_open(4, false), None);
    assert!(w.reserve_open(9));
    assert_eq!(w.resolve_open(4, false), None);
    assert!(!w.reserve_open(10));
    assert_eq!(w.resolve_open(9, false), Some(true));
}

#[test]
fn checked_close_requires_an_answer_for_the_live_owner_and_evidence() {
    let snapshot = Snapshot {
        session: 1,
        revision: crate::Document::new("").revision(),
    };
    let state = |s: &(Snapshot, u64, bool)| Some(*s);
    let mut w = Workspace::new((snapshot, 1, true));
    let first = w.active_id().expect("first");
    for answer in [None, Some(false), Some(true)] {
        w.begin_tab_close();
        w.capture_close(state);
        if let Some(discarded) = answer {
            w.accept_close(snapshot, 1, discarded);
        }
        let step = w.finish_close_checked(state);
        if answer == Some(true) {
            assert_eq!(step, CloseStep::Removed(first));
        } else {
            assert_eq!(step, CloseStep::Stale);
            assert_eq!(w.active_id(), Some(first));
        }
    }
}

#[test]
fn final_check_includes_the_first_answer_and_initially_clean_items() {
    let snapshot = Snapshot {
        session: 1,
        revision: crate::Document::new("").revision(),
    };
    let state = |s: &(Snapshot, u64, bool)| Some(*s);
    for changed in [&[][..], &[0], &[1], &[2], &[2, 1], &[2, 0, 1]] {
        let mut w = Workspace::new((snapshot, 0, true));
        w.add_background((
            Snapshot {
                session: 2,
                ..snapshot
            },
            0,
            false,
        ));
        let last = w.add_background((
            Snapshot {
                session: 3,
                ..snapshot
            },
            0,
            true,
        ));
        w.begin_window_close(|s| s.2);
        w.capture_close(state);
        w.accept_close(snapshot, 0, true);
        assert_eq!(w.finish_close_checked(state), CloseStep::Review(last));
        assert!(w.activate(last));
        let current = w.active().expect("last").0;
        w.accept_close(current, 0, true);
        for &index in changed {
            w.iter_mut().nth(index).expect("tab").1.1 += 1;
        }
        let expected = changed.iter().min().map_or(CloseStep::Window, |&index| {
            CloseStep::Changed(w.at(index).expect("changed tab").0)
        });
        assert_eq!(w.finish_close_checked(state), expected);
        assert_eq!(w.count(), 3);
    }
}
