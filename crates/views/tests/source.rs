use pell_actions::{Edit, Rejection, Session};
use pell_views::source::{
    Affinity::{After, Before},
    Anchor, Pane, Selection,
};

fn after(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: After,
    }
}

fn before(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Before,
    }
}

#[test]
fn two_panes_share_unicode_edits_and_history() {
    let mut session = Session::new("Orø🌱e\u{301}\r\n日本".into());
    let mut writer = Pane::new(&session);
    let mut reader = Pane::new(&session);
    let original = session.snapshot();
    let backwards = Selection {
        anchor: after(8),
        head: before(2),
    };
    writer.select(&session, backwards).expect("backwards");
    reader
        .select(
            &session,
            Selection {
                anchor: after(11),
                head: before(4),
            },
        )
        .expect("overlap");
    assert_eq!(session.snapshot(), original);
    let pending = reader.target();
    let change = writer
        .replace(&mut session, &writer.target(), "日")
        .expect("replace");
    assert_eq!(writer.selection(), Selection::caret(after(5)));
    assert_eq!(
        reader.replace(&mut session, &pending, "x"),
        Err(Rejection::Stale)
    );
    reader.observe(&change).expect("passive");
    assert_eq!(
        reader.selection(),
        Selection {
            anchor: after(8),
            head: before(2)
        }
    );
    assert_eq!(reader.observe(&change), Err(Rejection::Stale));
    assert_eq!(
        reader.replace(&mut session, &pending, "x"),
        Err(Rejection::Stale)
    );
    let undo = session.apply(change.snapshot(), Edit::Undo).expect("undo");
    reader.observe(&undo).expect("undo reader");
    writer.observe(&undo).expect("undo writer");
    assert_eq!(writer.selection(), Selection::caret(after(8)));
    assert_eq!(reader.selection().anchor, after(11));
    assert!(!session.document().can_undo());

    writer.select(&session, backwards).expect("reselect");
    let same = writer
        .replace(&mut session, &writer.target(), "ø🌱")
        .expect("identical");
    assert_eq!(same.snapshot(), undo.snapshot());
    assert_eq!(same.delta(), None);
    assert_eq!(writer.selection(), backwards);
    reader.observe(&same).expect("unchanged");
    // Both endpoints point inward at the exact replacement boundaries.
    reader
        .select(
            &session,
            Selection {
                anchor: after(2),
                head: before(8),
            },
        )
        .expect("select replaced range");
    let redo = session
        .apply(undo.snapshot(), Edit::Redo)
        .expect("redo preserved");
    writer.observe(&redo).expect("redo writer");
    reader.observe(&redo).expect("redo reader");
    assert_eq!(
        reader.selection(),
        Selection {
            anchor: after(2),
            head: before(5)
        }
    );
    assert_eq!(
        writer.selection(),
        Selection {
            anchor: after(5),
            head: before(2)
        }
    );
    let text = session.document().content();
    assert_eq!(
        text.chunks(0..text.len_bytes())
            .expect("content")
            .collect::<String>(),
        "Or日e\u{301}\r\n日本"
    );
}

#[test]
fn queued_input_cannot_follow_a_pane_switch_move_or_recreation() {
    let mut session = Session::new("🌱".into());
    let mut other = Session::new("🌱".into());
    let mut pane = Pane::new(&session);
    let start = pane.selection();
    let queued = pane.target();
    let mut sibling = Pane::new(&session);
    assert_eq!(
        sibling.replace(&mut session, &queued, "x"),
        Err(Rejection::Stale)
    );
    assert_eq!(
        pane.replace(&mut other, &queued, "x"),
        Err(Rejection::Stale)
    );
    for byte in [1, 5] {
        assert_eq!(
            pane.select(
                &session,
                Selection {
                    anchor: after(byte),
                    head: before(0)
                }
            ),
            Err(Rejection::InvalidRange)
        );
        assert_eq!(
            pane.select(
                &session,
                Selection {
                    anchor: after(0),
                    head: before(byte)
                }
            ),
            Err(Rejection::InvalidRange)
        );
        assert_eq!(pane.selection(), start);
    }
    pane.select(&session, Selection::caret(after(4)))
        .expect("move");
    pane.select(&session, start).expect("return");
    assert_eq!(
        pane.replace(&mut session, &queued, "x"),
        Err(Rejection::Stale)
    );
    drop(pane);
    let mut reopened = Pane::new(&session);
    assert_eq!(
        reopened.replace(&mut session, &queued, "x"),
        Err(Rejection::Stale)
    );
    assert!(!session.document().can_undo());
    assert!(!other.document().can_undo());
}

#[test]
fn external_changes_preserve_caret_affinity_and_require_ordered_delivery() {
    let mut session = Session::new("abcd".into());
    let mut other = Session::new("abcd".into());
    let mut left = Pane::new(&session);
    let mut right = Pane::new(&session);
    left.select(
        &session,
        Selection {
            anchor: after(2),
            head: before(2),
        },
    )
    .expect("collapsed");
    right
        .select(&session, Selection::caret(after(2)))
        .expect("right");
    let insert = || Edit::Replace {
        range: 2..2,
        value: "🌱",
    };
    let foreign = other.apply(other.snapshot(), insert()).expect("foreign");
    assert_eq!(left.observe(&foreign), Err(Rejection::Stale));
    let first = session.apply(session.snapshot(), insert()).expect("insert");
    let second = session.apply(first.snapshot(), Edit::Undo).expect("undo");
    assert_eq!(left.observe(&second), Err(Rejection::Stale));
    left.observe(&first).expect("first");
    right.observe(&first).expect("first");
    assert_eq!(left.selection(), Selection::caret(before(2)));
    assert_eq!(right.selection(), Selection::caret(after(6)));
    left.observe(&second).expect("second");
    right.observe(&second).expect("second");
    assert_eq!(right.selection(), Selection::caret(after(2)));

    left.select(
        &session,
        Selection {
            anchor: after(1),
            head: before(3),
        },
    )
    .expect("inward");
    let cover = session
        .apply(
            second.snapshot(),
            Edit::Replace {
                range: 0..4,
                value: "ø",
            },
        )
        .expect("cover");
    left.observe(&cover).expect("collapse");
    assert_eq!(left.selection(), Selection::caret(before(0)));
    let next = session
        .apply(
            cover.snapshot(),
            Edit::Replace {
                range: 0..0,
                value: "x",
            },
        )
        .expect("at caret");
    left.observe(&next).expect("stay collapsed");
    assert_eq!(left.selection(), Selection::caret(before(0)));
}
