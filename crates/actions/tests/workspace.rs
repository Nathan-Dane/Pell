//! Live sessions reserve process-wide document slots. Keep them out of the unit
//! test binary, where `resources::tests` fills every slot.
use pell_actions::{CloseStep, Edit, Session, Workspace};

#[test]
fn cancel_quit_preserves_every_session_and_undo() {
    let mut w = Workspace::new(Session::new("one".into()));
    let first = w.active_id().expect("active item");
    let before = w.active().expect("session").snapshot();
    w.active_mut()
        .expect("session")
        .apply(
            before,
            Edit::Replace {
                range: 0..3,
                value: "🦀",
            },
        )
        .expect("edit");
    let edited = w.active().expect("session").snapshot();
    let clean = w.add(Session::new("two".into()));
    let clean_snapshot = w.active().expect("session").snapshot();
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
        .expect("session")
        .apply(edited, Edit::Undo)
        .expect("original session");
    assert_eq!(
        w.active()
            .expect("session")
            .document()
            .content()
            .chunks(0..3)
            .expect("text")
            .collect::<String>(),
        "one"
    );
}
