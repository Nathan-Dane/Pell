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
