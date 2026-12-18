use pell_actions::{Edit, Rejection, Session};
use pell_views::source::{
    Affinity::{After, Before},
    Anchor, Pane, Selection, Viewport, Zoom,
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
fn reading_anchors_follow_the_same_edit_once_without_retargeting_input() -> Result<(), Rejection> {
    let mut session = Session::new("a\r\n\u{1f331}z".into());
    let mut writer = Pane::new(&session);
    let mut reader = Pane::new(&session);
    let queued = writer.target();
    let original = session.snapshot();
    let left = Viewport {
        reading: before(0),
        zoom: Zoom::default().smaller(),
    };
    let right = Viewport {
        reading: after(3),
        zoom: Zoom::default().larger(),
    };
    writer.set_viewport(&session, left)?;
    reader.set_viewport(&session, right)?;
    assert_eq!(
        reader.set_viewport(
            &session,
            Viewport {
                reading: after(4),
                ..left
            }
        ),
        Err(Rejection::InvalidRange)
    );
    assert_eq!(reader.viewport(&session)?, right);
    assert_eq!(session.snapshot(), original);
    assert!(!session.document().can_undo());

    let insert = writer.replace(&mut session, &queued, "\u{65e5}\n")?;
    assert_eq!(writer.viewport(&session)?, left);
    assert_eq!(reader.viewport(&session), Err(Rejection::Stale));
    assert_eq!(reader.set_viewport(&session, left), Err(Rejection::Stale));
    reader.observe(&insert)?;
    assert_eq!(reader.observe(&insert), Err(Rejection::Stale));
    assert_eq!(
        reader.viewport(&session)?,
        Viewport {
            reading: after(7),
            ..right
        }
    );

    let undo = session.apply(insert.snapshot(), Edit::Undo)?;
    reader.observe(&undo)?;
    writer.observe(&undo)?;
    assert_eq!(reader.viewport(&session)?, right);
    assert_eq!(writer.viewport(&session)?, left);
    writer.set_viewport(&session, right)?;
    let same = writer.replace(&mut session, &writer.target(), "")?;
    assert!(same.delta().is_none());
    reader.observe(&same)?;
    assert_eq!(reader.viewport(&session)?, right);
    assert_eq!(writer.viewport(&session)?, right);
    assert!(session.document().can_redo());
    let changed = writer.replace(&mut session, &writer.target(), "abc")?;
    assert_eq!(writer.viewport(&session)?.reading, after(6));
    reader.observe(&changed)?;
    let revert = session.apply(changed.snapshot(), Edit::Undo)?;
    writer.observe(&revert)?;
    reader.observe(&revert)?;
    let redo = session.apply(revert.snapshot(), Edit::Redo)?;
    writer.observe(&redo)?;
    reader.observe(&redo)?;
    assert_eq!(writer.viewport(&session)?.reading, after(6));
    assert_eq!(reader.viewport(&session)?.reading, after(6));
    Ok(())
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

fn reject_callbacks(pane: &mut Pane, session: &mut Session, id: &pell_views::source::Composition) {
    assert_eq!(
        pane.update_composition(session, id, "x", Selection::caret(after(1))),
        Err(Rejection::Stale)
    );
    assert_eq!(pane.cancel_composition(session, id), Err(Rejection::Stale));
    assert_eq!(
        pane.commit_composition(session, id, "x"),
        Err(Rejection::Stale)
    );
}

#[test]
fn marked_text_is_local_until_one_checked_replacement() {
    let mut session = Session::new("a🌱\r\n".into());
    let mut pane = Pane::new(&session);
    let mut peer = Pane::new(&session);
    let original = session.snapshot();
    let source = Selection {
        anchor: after(5),
        head: before(1),
    };
    pane.select(&session, source).expect("backwards");
    let id = pane
        .begin_composition(&session, &pane.target())
        .expect("start");
    let relative = Selection {
        anchor: after(7),
        head: before(3),
    };
    pane.update_composition(&session, &id, "に🌱", relative)
        .expect("mark");
    for byte in [4, 5, 6, 8] {
        for selection in [
            Selection {
                anchor: after(byte),
                ..relative
            },
            Selection {
                head: before(byte),
                ..relative
            },
        ] {
            assert_eq!(
                pane.update_composition(&session, &id, "ほ🌱", selection),
                Err(Rejection::InvalidRange)
            );
        }
    }
    let mark = pane.preedit(&session).expect("valid mark retained");
    assert_eq!(mark.text(), "に🌱");
    assert_eq!(mark.selection(), relative);
    pane.update_composition(&session, &id, "にほん", Selection::caret(after(9)))
        .expect("convert");
    assert!(peer.preedit(&session).is_none());
    assert_eq!(pane.selection(), source);
    assert_eq!(session.snapshot(), original);
    assert!(!session.document().can_undo());

    let change = pane
        .commit_composition(&mut session, &id, "日本")
        .expect("commit");
    assert!(pane.preedit(&session).is_none());
    assert_eq!(pane.selection(), Selection::caret(after(7)));
    reject_callbacks(&mut pane, &mut session, &id);
    peer.observe(&change).expect("share");
    let text = session.document().content();
    assert_eq!(
        text.chunks(0..text.len_bytes())
            .expect("content")
            .collect::<String>(),
        "a日本\r\n"
    );
    let undo = session.apply(change.snapshot(), Edit::Undo).expect("undo");
    peer.observe(&undo).expect("share undo");
    assert!(!session.document().can_undo());
    let text = session.document().content();
    assert_eq!(
        text.chunks(0..text.len_bytes())
            .expect("content")
            .collect::<String>(),
        "a🌱\r\n"
    );
}

#[test]
fn cancellation_and_identical_commit_retire_handles_and_keep_redo() {
    let mut session = Session::new("日".into());
    let mut pane = Pane::new(&session);
    let edit = pane
        .replace(&mut session, &pane.target(), "x")
        .expect("insert");
    let undo = session.apply(edit.snapshot(), Edit::Undo).expect("undo");
    pane.observe(&undo).expect("observe");
    let source = Selection {
        anchor: after(3),
        head: before(0),
    };
    pane.select(&session, source).expect("select");
    let target = pane.target();
    let old = pane.begin_composition(&session, &target).expect("start");
    pane.update_composition(&session, &old, "月", Selection::caret(after(3)))
        .expect("mark");
    pane.cancel_composition(&session, &old).expect("cancel");
    assert!(pane.preedit(&session).is_none());
    assert_eq!(session.snapshot(), undo.snapshot());
    assert_eq!(pane.selection(), source);
    assert!(session.document().can_redo());

    let current = pane.begin_composition(&session, &target).expect("restart");
    pane.update_composition(&session, &current, "ひ", Selection::caret(after(3)))
        .expect("mark");
    let mut peer = Pane::new(&session);
    let foreign = peer
        .begin_composition(&session, &peer.target())
        .expect("peer");
    reject_callbacks(&mut pane, &mut session, &old);
    reject_callbacks(&mut pane, &mut session, &foreign);
    reject_callbacks(&mut pane, &mut Session::new("日".into()), &current);
    assert_eq!(pane.preedit(&session).expect("current").text(), "ひ");
    let same = pane
        .commit_composition(&mut session, &current, "日")
        .expect("identical");
    assert_eq!(same.delta(), None);
    assert_eq!(same.snapshot(), undo.snapshot());
    assert_eq!(pane.selection(), source);
    assert!(pane.preedit(&session).is_none());
    peer.observe(&same).expect("no change");
    assert!(peer.preedit(&session).is_some());
    reject_callbacks(&mut pane, &mut session, &current);
    session.apply(undo.snapshot(), Edit::Redo).expect("redo");
}

#[test]
fn movement_and_competing_edits_invalidate_compositions() {
    let mut session = Session::new("ab".into());
    let mut pane = Pane::new(&session);
    let mut peer = Pane::new(&session);
    let start = pane.selection();
    let moved = pane
        .begin_composition(&session, &pane.target())
        .expect("start");
    pane.select(&session, Selection::caret(after(1)))
        .expect("move");
    pane.select(&session, start).expect("return");
    assert!(pane.preedit(&session).is_none());
    reject_callbacks(&mut pane, &mut session, &moved);

    let passive = pane
        .begin_composition(&session, &pane.target())
        .expect("restart");
    let local = peer
        .begin_composition(&session, &peer.target())
        .expect("peer");
    let change = peer
        .replace(&mut session, &peer.target(), "🌱")
        .expect("competing edit");
    assert!(peer.preedit(&session).is_none());
    reject_callbacks(&mut peer, &mut session, &local);
    assert!(pane.preedit(&session).is_none());
    reject_callbacks(&mut pane, &mut session, &passive);
    pane.observe(&change).expect("remap");
    assert_eq!(pane.selection(), Selection::caret(after(4)));
    assert!(pane.preedit(&session).is_none());
    reject_callbacks(&mut pane, &mut session, &passive);
}
