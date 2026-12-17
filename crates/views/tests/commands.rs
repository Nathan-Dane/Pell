use pell_actions::{Edit, Rejection, Session};
use pell_views::source::{
    Affinity::{After, Before},
    Anchor, CommandError,
    Direction::{Next, Previous},
    Pane, Selection,
};

fn after(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: After,
    }
}

#[test]
fn extension_keeps_anchor_and_plain_movement_collapses_without_stepping() -> Result<(), CommandError>
{
    let session = Session::new("\r\ne\u{301}!".into());
    let original = session.snapshot();
    let mut pane = Pane::new(&session);
    let anchor = Anchor {
        byte: 2,
        affinity: Before,
    };
    pane.select(
        &session,
        Selection {
            anchor,
            head: after(5),
        },
    )?;
    pane.move_grapheme(&session, &pane.target(), Previous, true, 16)?;
    assert_eq!(pane.selection(), Selection::caret(anchor));
    for (direction, byte) in [(Next, 5), (Previous, 2), (Previous, 0)] {
        pane.move_grapheme(&session, &pane.target(), direction, true, 16)?;
        assert_eq!(pane.selection().anchor, anchor);
        assert_eq!(pane.selection().head.byte, byte);
    }
    let backwards = pane.selection();
    for (direction, edge) in [(Next, anchor), (Previous, backwards.head)] {
        pane.select(&session, backwards)?;
        pane.move_grapheme(&session, &pane.target(), direction, false, 0)?;
        assert_eq!(pane.selection(), Selection::caret(edge));
    }
    assert_eq!(session.snapshot(), original);
    assert!(!session.document().can_undo());
    Ok(())
}

#[test]
fn stale_and_composing_commands_are_refused_even_at_an_edge() -> Result<(), CommandError> {
    let mut session = Session::new("x".into());
    let mut pane = Pane::new(&session);
    let old = pane.target();
    pane.move_grapheme(&session, &old, Next, false, 1)?;
    pane.move_grapheme(&session, &pane.target(), Previous, false, 1)?;
    let current = pane.target();
    let composition = pane.begin_composition(&session, &current)?;
    pane.update_composition(&session, &composition, "a", Selection::caret(after(1)))?;
    for (target, error) in [
        (&old, CommandError::Rejected(Rejection::Stale)),
        (&current, CommandError::Composing),
    ] {
        assert_eq!(
            pane.move_grapheme(&session, target, Previous, false, 0),
            Err(error)
        );
        assert_eq!(
            pane.delete_grapheme(&mut session, target, Previous, 0),
            Err(error)
        );
    }
    assert_eq!(
        pane.delete_grapheme(&mut session, &current, Next, 8),
        Err(CommandError::Composing)
    );
    assert_eq!(pane.preedit(&session).expect("still marked").text(), "a");
    pane.cancel_composition(&session, &composition)?;
    assert!(!session.document().can_undo());
    Ok(())
}

#[test]
fn interior_caret_moves_to_edges_and_deletes_one_shared_undo_group() -> Result<(), CommandError> {
    for (cluster, offset) in [("\r\n", 1), ("e\u{301}", 1), ("👩‍💻", 4)] {
        for (direction, edge) in [(Previous, 1), (Next, 1 + cluster.len())] {
            let original = format!("a{cluster}b");
            let mut session = Session::new(original.clone());
            let mut pane = Pane::new(&session);
            let mut peer = Pane::new(&session);
            let inside = Selection::caret(after(1 + offset));
            peer.select(&session, Selection::caret(after(original.len())))?;
            pane.select(&session, inside)?;
            pane.move_grapheme(&session, &pane.target(), direction, false, 32)?;
            assert_eq!(pane.selection().head.byte, edge);
            pane.select(&session, inside)?;
            let change = pane.delete_grapheme(&mut session, &pane.target(), direction, 32)?;
            assert_eq!(change.delta().expect("deleted").old, 1..1 + cluster.len());
            assert_eq!(pane.selection(), Selection::caret(after(1)));
            peer.observe(&change)?;
            assert_eq!(peer.selection(), Selection::caret(after(2)));

            let undo = session.apply(change.snapshot(), Edit::Undo)?;
            pane.observe(&undo)?;
            peer.observe(&undo)?;
            assert_eq!(peer.selection().head.byte, original.len());
            assert!(!session.document().can_undo());
            let text = session.document().content();
            assert_eq!(
                text.chunks(0..text.len_bytes())?.collect::<String>(),
                original
            );

            for (side, byte) in [(Previous, 0), (Next, original.len())] {
                pane.select(&session, Selection::caret(after(byte)))?;
                let target = pane.target();
                pane.move_grapheme(&session, &target, side, false, 0)?;
                let noop = pane.delete_grapheme(&mut session, &target, side, 0)?;
                assert_eq!(noop.delta(), None);
                assert_eq!(noop.snapshot(), undo.snapshot());
            }
            assert!(session.document().can_redo());
        }
    }
    Ok(())
}

#[test]
fn incomplete_context_never_falls_back_to_scalar_deletion() -> Result<(), CommandError> {
    let mut session = Session::new("e\u{301}x".into());
    let mut pane = Pane::new(&session);
    let target = pane.target();
    let original = session.snapshot();
    assert_eq!(
        pane.move_grapheme(&session, &target, Next, true, 1),
        Err(CommandError::Incomplete)
    );
    assert_eq!(
        pane.delete_grapheme(&mut session, &target, Next, 1),
        Err(CommandError::Incomplete)
    );
    assert_eq!(session.snapshot(), original);
    assert_eq!(pane.selection(), Selection::caret(after(0)));
    let change = pane.delete_grapheme(&mut session, &target, Next, 8)?;
    assert_eq!(change.delta().expect("forward").old, 0..3);
    pane.move_grapheme(&session, &pane.target(), Next, false, 8)?;
    let change = pane.delete_grapheme(&mut session, &pane.target(), Previous, 8)?;
    assert_eq!(change.delta().expect("backward").old, 0..1);
    Ok(())
}

#[test]
fn selection_deletion_requires_whole_clusters_but_raw_patches_do_not() -> Result<(), CommandError> {
    let mut session = Session::new("e\u{301}\r\n".into());
    let mut pane = Pane::new(&session);
    let original = session.snapshot();
    for (anchor, head) in [(5, 1), (0, 4)] {
        let partial = Selection {
            anchor: after(anchor),
            head: after(head),
        };
        pane.select(&session, partial)?;
        assert_eq!(
            pane.delete_grapheme(&mut session, &pane.target(), Next, 16),
            Err(CommandError::PartialGrapheme)
        );
        assert_eq!(pane.selection(), partial);
        assert_eq!(session.snapshot(), original);
    }
    pane.select(
        &session,
        Selection {
            anchor: after(5),
            head: after(0),
        },
    )?;
    let change = pane.delete_grapheme(&mut session, &pane.target(), Previous, 0)?;
    assert_eq!(change.delta().expect("selection").old, 0..5);
    pane.observe(&session.apply(change.snapshot(), Edit::Undo)?)?;
    pane.select(
        &session,
        Selection {
            anchor: after(1),
            head: after(3),
        },
    )?;
    let raw = pane.replace(&mut session, &pane.target(), "")?;
    assert_eq!(raw.delta().expect("scalar").old, 1..3);
    Ok(())
}
