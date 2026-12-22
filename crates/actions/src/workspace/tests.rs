use super::*;
use crate::{Edit, Session};

#[test]
fn background_add_preserves_mount_and_invalidates_an_older_close() {
    let mut workspace = Workspace::new("active");
    let origin = workspace.active_id();
    workspace.begin_tab_close();
    let incoming = workspace.add_background("incoming");
    assert_eq!(workspace.active_id(), origin);
    assert_eq!(workspace.finish_close(), CloseStep::Stale);
    assert!(workspace.activate(incoming));
    assert_eq!(*workspace.active(), "incoming");
}

#[test]
fn cancel_quit_preserves_every_session_and_undo() {
    let mut w = Workspace::new(Session::new("one".into()));
    let first = w.active_id();
    let before = w.active().snapshot();
    w.active_mut()
        .apply(
            before,
            Edit::Replace {
                range: 0..3,
                value: "🦀",
            },
        )
        .expect("edit");
    let edited = w.active().snapshot();
    let clean = w.add(Session::new("two".into()));
    let clean_snapshot = w.active().snapshot();
    let third = w.add(Session::new("three".into()));
    let origin = w.add(Session::new("four".into()));
    w.begin_window_close(|s| s.snapshot() != clean_snapshot);
    assert_eq!(w.finish_close(), CloseStep::Review(first));
    assert!(w.activate(first));
    assert_eq!(w.finish_close(), CloseStep::Review(third));
    assert!(w.activate(third));
    assert_eq!(w.cancel_close(), Some(origin));
    assert!(w.activate(origin));
    assert_eq!(w.finish_close(), CloseStep::Stale);
    assert_eq!(w.count(), 4);
    assert_eq!(w.position(clean), Some(1));
    assert!(w.activate(first));
    w.active_mut()
        .apply(edited, Edit::Undo)
        .expect("original session");
    assert_eq!(
        w.active()
            .document()
            .content()
            .chunks(0..3)
            .expect("text")
            .collect::<String>(),
        "one"
    );
}

#[test]
fn tab_close_only_retires_its_target() {
    let mut w = Workspace::new("a");
    let a = w.active_id();
    let b = w.add("b");
    let c = w.add("c");
    assert!(w.activate(b));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(b));
    assert_eq!(w.active_id(), c);
    assert_eq!(w.position(c), Some(1));
    assert!(!w.activate(b));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Removed(c));
    assert_eq!(w.active_id(), a);
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Window);
    assert_eq!(w.active(), &"a");
    assert_eq!(w.finish_close(), CloseStep::Stale);
}

#[test]
fn replacement_and_unexpected_switch_invalidate_close() {
    let mut w = Workspace::new("a");
    let first = w.active_id();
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
    assert_eq!(w.active_id(), replacement);
    w.begin_window_close(|_| true);
    assert_eq!(w.finish_close(), CloseStep::Review(first));
    assert!(w.activate(first));
    assert_eq!(w.finish_close(), CloseStep::Window);
}

#[test]
fn generation_and_owner_must_both_match_before_settlement() {
    let mut w = Workspace::new("first");
    let owner = w.active_id();
    assert!(w.reserve_write(3));
    assert!(!w.reserve_open(4));
    assert!(!w.reserve_write(4));
    w.begin_tab_close();
    assert_eq!(w.finish_close(), CloseStep::Stale);
    let next = w.add("second");
    assert!(w.settle_write(4).is_none());
    assert_eq!(w.writer(), Some(owner));
    assert_eq!(w.settle_write(3), Some(owner));
    assert_eq!(w.active_id(), next);
    assert!(w.settle_write(3).is_none());

    assert!(w.reserve_write(5));
    w.replace_active("replacement");
    assert_eq!(w.settle_write(5), Some(next));
    assert!(w.position(next).is_none());
    assert_eq!(w.writer(), None);
    assert_eq!(*w.active(), "replacement");
}

#[test]
fn cancelled_quit_keeps_abandoned_slots_until_reply() {
    let mut w = Workspace::new("active");
    for id in 1..=8 {
        assert!(w.reserve_open(id));
    }
    w.begin_window_close(|_| true);
    assert_eq!(w.cancel_close(), Some(w.active_id()));
    assert!(!w.reserve_open(9));
    assert_eq!(w.resolve_open(1, false), None);
    assert!(w.reserve_open(9));
    assert_eq!(w.resolve_open(9, true), Some(true));
    assert!(!w.reserve_write(10));
    assert_eq!(w.resolve_open(9, false), Some(true));
    assert_eq!(w.resolve_open(9, false), None);
    assert!(w.reserve_write(10));
}

#[test]
fn relocation_takes_the_target_place_and_keeps_the_active_item() {
    let mut w = Workspace::new("a");
    let a = w.active_id();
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
        assert_eq!((w.active_id(), *w.active()), (b, "b"));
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
    let a = w.active_id();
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
    let a = w.active_id();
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
