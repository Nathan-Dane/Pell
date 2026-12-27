use super::*;
use crate::{
    presentation::{Model, PaneView, SourceCommand},
    window::{Screen, WindowSessions},
};
use pell_actions::{EDITABLE_LIMIT, Snapshot};

fn capture(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active Source")
}

fn after(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Affinity::After,
    }
}

fn jump(p: &mut Presenter, line: usize, column: usize) -> Result<(), Rejection> {
    p.goto_source_position(&capture(p), line, column)
}

fn editor(p: &Presenter) -> &super::super::Editor {
    let Model::Editor(editor) = &p.0 else {
        panic!("editable document");
    };
    editor
}

// Exact file bytes (with any prefix), revision, dirty state and history.
fn document(p: &Presenter) -> (String, Snapshot, bool, bool, bool) {
    let e = editor(p);
    let actions = &e.session.actions;
    (
        p.draft().expect("draft").text().to_owned(),
        actions.snapshot(),
        e.modified(),
        actions.document().can_undo(),
        actions.document().can_redo(),
    )
}

fn assert_refusal(
    p: &mut Presenter,
    input: &SourceCapture,
    line: usize,
    column: usize,
    reason: Rejection,
) {
    let before = capture(p);
    assert_eq!(p.goto_source_position(input, line, column), Err(reason));
    let after = capture(p);
    assert_eq!(after.selection(), before.selection());
    assert_eq!(after.viewport(), before.viewport());
    assert!(std::sync::Arc::ptr_eq(&before.target, &after.target));
}

#[test]
fn logical_lines_and_graphemes_cross_storage_pieces() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&capture(&p), "a\n\te👩🚀🇩x\r\n\n")?;
    // Break CRLF, a decomposed accent, ZWJ emoji and a flag at piece seams.
    for (byte, insert) in [(1, "\r"), (5, "\u{301}"), (11, "\u{200d}"), (22, "🇰")] {
        let current = capture(&p);
        p.select_source(&current, Selection::caret(after(byte)))?;
        p.replace_source(&capture(&p), insert)?;
    }
    let text = editor(&p).session.actions.document().content();
    let mut seam = 0;
    let seams: Vec<_> = text
        .chunks(0..text.len_bytes())?
        .map(|chunk| {
            seam += chunk.len();
            seam
        })
        .collect();
    for byte in [2, 5, 11, 22] {
        assert!(
            seams.contains(&byte),
            "expected piece seam at {byte}: {seams:?}"
        );
    }
    let before = document(&p);
    assert_eq!(before.0, "a\r\n\te\u{301}👩\u{200d}🚀🇩🇰x\r\n\n");
    for (line, column, byte) in [
        (1, 2, 1),
        (2, 1, 3),
        (2, 2, 4),
        (2, 3, 7),
        (2, 4, 18),
        (2, 5, 26),
        (2, 6, 27),
        (3, 1, 29),
        (4, 1, 30),
    ] {
        jump(&mut p, line, column)?;
        assert_eq!(capture(&p).selection(), Selection::caret(after(byte)));
    }
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn bom_mixed_endings_empty_and_invalid_positions() -> Result<(), Rejection> {
    let mut empty = Presenter::untitled();
    jump(&mut empty, 1, 1)?;
    assert_eq!(capture(&empty).selection(), Selection::caret(after(0)));
    assert!(!editor(&empty).modified());
    for (line, column) in [(1, 2), (2, 1)] {
        let input = capture(&empty);
        assert_refusal(&mut empty, &input, line, column, Rejection::InvalidRange);
    }

    let body = "a\rb\r\n\n\u{feff}z\u{2028}";
    let mut p = Presenter::admit_copy(b"\xef\xbb\xbf", body.into(), body).expect("BOM copy");
    let before = document(&p);
    assert_eq!(before.0, format!("\u{feff}{body}"));
    assert!(!before.2);
    for (line, column, byte) in [(1, 1, 0), (2, 1, 2), (3, 1, 5), (4, 2, 9), (4, 4, 13)] {
        jump(&mut p, line, column)?;
        assert_eq!(capture(&p).selection(), Selection::caret(after(byte)));
    }
    let input = capture(&p);
    p.remember_source_row(&input, after(2))?;
    for (line, column) in [
        (0, 1),
        (1, 0),
        (3, 2),
        (4, 5),
        (5, 1),
        (usize::MAX, 1),
        (1, usize::MAX),
    ] {
        assert_refusal(&mut p, &input, line, column, Rejection::InvalidRange);
    }
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn direction_feedback_history_and_identical_fresh_jumps() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&capture(&p), "ab\ncd")?;
    p.select_source(&capture(&p), Selection::caret(after(1)))?;
    p.replace_source(&capture(&p), "X")?;
    p.source_command(&capture(&p), SourceCommand::Undo)
        .expect("undo second edit");
    let before = document(&p);
    assert_eq!(before.0, "ab\ncd");
    assert!(before.2 && before.3 && before.4);
    p.select_source(
        &capture(&p),
        Selection {
            anchor: after(5),
            head: after(1),
        },
    )?;
    p.remember_source_row(&capture(&p), after(3))?;
    assert_eq!(
        p.replace_source(&capture(&p), &"x".repeat(EDITABLE_LIMIT + 1)),
        Err(Rejection::TooLarge),
    );
    let feedback = editor(&p).pane.message.expect("refused edit");
    for _ in 0..2 {
        let prior = capture(&p);
        p.goto_source_position(&prior, 2, 2)?;
        assert_eq!(capture(&p).selection(), Selection::caret(after(4)));
        assert_eq!(capture(&p).viewport(), prior.viewport());
        assert_eq!(editor(&p).pane.message, Some(feedback));
        assert_refusal(&mut p, &prior, 1, 1, Rejection::Stale);
        assert_eq!(p.replace_source(&prior, "late"), Err(Rejection::Stale));
        assert_eq!(document(&p), before);
    }
    p.source_command(&capture(&p), SourceCommand::Redo)
        .expect("redo still available");
    assert_eq!(document(&p).0, "aXb\ncd");
    p.source_command(&capture(&p), SourceCommand::Undo)
        .expect("undo only the restored edit");
    assert_eq!(document(&p).0, before.0);
    p.source_command(&capture(&p), SourceCommand::Undo)
        .expect("undo first edit");
    assert!(document(&p).0.is_empty());
    assert!(!editor(&p).modified());
    Ok(())
}

#[test]
fn preedit_refuses_jump_and_late_mark_callbacks_stay_retired() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&capture(&p), "ab")?;
    let before = document(&p);
    let unmarked = capture(&p);
    p.mark_source(&unmarked, None, "日本", None)?;
    let marked = capture(&p);
    assert!(marked.is_marked());
    let visible = p.source_input().expect("marked source").text;
    assert_refusal(&mut p, &marked, 1, 1, Rejection::Stale);
    assert_refusal(&mut p, &unmarked, 1, 1, Rejection::Stale);
    assert_eq!(capture(&p).marked(), marked.marked());
    assert_eq!(p.source_input().expect("source").text, visible);
    p.cancel_source(&marked)?;
    jump(&mut p, 1, 1)?;
    assert_refusal(&mut p, &marked, 1, 2, Rejection::Stale);
    assert_eq!(p.unmark_source(&marked), Err(Rejection::Stale));
    assert_eq!(
        p.mark_source(&marked, None, "遅", None),
        Err(Rejection::Stale)
    );
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn edit_undo_and_caret_round_trip_do_not_revive_a_capture() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&capture(&p), "abc")?;
    let old = capture(&p);
    p.select_source(&old, Selection::caret(after(0)))?;
    p.select_source(&capture(&p), old.selection())?;
    assert_refusal(&mut p, &old, 1, 1, Rejection::Stale);
    let old = capture(&p);
    p.select_source(&old, Selection::caret(after(1)))?;
    let before_edit = capture(&p);
    p.replace_source(&capture(&p), "!")?;
    assert_refusal(&mut p, &before_edit, 1, 1, Rejection::Stale);
    let old_revision = capture(&p);
    p.source_command(&capture(&p), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(document(&p).0, "abc");
    assert_refusal(&mut p, &old_revision, 1, 1, Rejection::Stale);
    assert_refusal(&mut p, &old, 1, 1, Rejection::Stale);
    jump(&mut p, 1, 2)?;
    assert_eq!(capture(&p).selection(), Selection::caret(after(1)));
    Ok(())
}

#[test]
fn tab_and_view_switches_refuse_old_captures() -> Result<(), Rejection> {
    fn active(sessions: &mut WindowSessions) -> &mut Presenter {
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            panic!("active editor");
        };
        p
    }

    let mut tabs = WindowSessions::new(Screen::Example(Presenter::source_fixture()));
    let first = tabs.active_id().expect("first tab");
    let second = tabs.add_background(Screen::Example(Presenter::untitled()));
    let p = active(&mut tabs);
    let old = capture(p);
    // The host retires the outgoing input before activating another tab.
    p.cancel_source(&old)?;
    assert!(tabs.activate(second));
    assert_refusal(active(&mut tabs), &old, 1, 1, Rejection::Stale);
    assert!(tabs.activate(first));
    let p = active(&mut tabs);
    assert_refusal(p, &old, 1, 1, Rejection::Stale);
    let old = capture(p);
    let Model::Editor(e) = &mut p.0 else {
        panic!("sample editor");
    };
    e.switch(PaneView::SampleNote);
    assert!(p.source_capture().is_none());
    assert_eq!(p.goto_source_position(&old, 1, 1), Err(Rejection::Stale));
    let Model::Editor(e) = &mut p.0 else {
        panic!("sample editor");
    };
    e.switch(PaneView::SOURCE);
    assert_refusal(p, &old, 1, 1, Rejection::Stale);
    jump(p, 1, 1)
}
