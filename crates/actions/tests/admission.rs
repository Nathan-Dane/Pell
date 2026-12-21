use pell_actions::{EDITABLE_LIMIT, Edit, Rejection, Session};

#[test]
fn binding_preserves_the_snapshot_and_the_stricter_limit() {
    for (existing, requested) in [(2, 4), (4, 2)] {
        let session = Session::bounded("ø".into(), existing).expect("bounded");
        let snapshot = session.snapshot();
        let session = session.try_bound_fresh(requested).expect("exact limit");
        assert_eq!(session.snapshot(), snapshot);
        assert_eq!(session.byte_limit(), Some(2));
        assert_eq!(
            session.check_replace(snapshot, 2..2, "x"),
            Err(Rejection::TooLarge)
        );
    }
}

#[test]
fn binding_requires_valid_current_text_and_empty_history() {
    assert!(Session::new("ø".into()).try_bound_fresh(1).is_none());
    assert!(Session::new("\u{85}".into()).try_bound_fresh(2).is_none());
    for undo in [false, true] {
        let mut session = Session::new("a".into());
        let changed = session
            .apply(
                session.snapshot(),
                Edit::Replace {
                    range: 0..1,
                    value: "b",
                },
            )
            .expect("same-length edit");
        if undo {
            session.apply(changed.snapshot(), Edit::Undo).expect("undo");
        }
        assert!(session.try_bound_fresh(1).is_none());
    }
}

#[test]
fn bounded_initial_content_checks_size_before_controls() {
    assert_eq!(
        Session::bounded("\0".into(), 0).err(),
        Some(Rejection::TooLarge)
    );
    for raw in ['\0', '\u{7f}', '\u{85}'] {
        assert_eq!(
            Session::bounded(format!("ø{raw}"), 4).err(),
            Some(Rejection::RawControl)
        );
    }
    assert!(Session::bounded(String::new(), 0).is_ok());
    let text = "\u{feff}ø🌱\t\r\n";
    let session = Session::bounded(text.into(), text.len()).expect("exact byte limit");
    assert_eq!(session.byte_limit(), Some(text.len()));
    assert_eq!(session.document().content().len_bytes(), text.len());
}

#[test]
fn bounded_preview_and_apply_agree_at_the_bom_inclusive_limit() {
    let text = format!("\u{feff}ø{}", "a".repeat(EDITABLE_LIMIT - 5));
    let mut session = Session::bounded(text, EDITABLE_LIMIT).expect("exact byte limit");
    let initial = session.snapshot();
    let range = 3..5;
    let written = session
        .apply(
            initial,
            Edit::Replace {
                range,
                value: "\r\n",
            },
        )
        .expect("replace with the same byte length");
    let current = written.snapshot();

    for (target, range, value, rejection) in [
        (initial, 1..3, "\0", Rejection::Stale),
        (current, 1..3, "\0", Rejection::InvalidRange),
        (
            current,
            5..EDITABLE_LIMIT + 1,
            "\0",
            Rejection::InvalidRange,
        ),
        (current, 5..5, "\0", Rejection::TooLarge),
        (current, 3..5, "\u{85}", Rejection::RawControl),
    ] {
        assert_eq!(
            session.check_replace(target, range.clone(), value),
            Err(rejection)
        );
        assert_eq!(
            session.apply(target, Edit::Replace { range, value }),
            Err(rejection)
        );
        assert_eq!(session.snapshot(), current);
    }

    let undone = session.apply(current, Edit::Undo).expect("undo");
    let target = undone.snapshot();
    let range = 3..5;
    assert_eq!(session.check_replace(target, range.clone(), "ø"), Ok(()));
    let unchanged = session
        .apply(target, Edit::Replace { range, value: "ø" })
        .expect("identical replacement");
    assert_eq!(unchanged.delta(), None);
    assert_eq!(unchanged.snapshot(), target);
    let redone = session.apply(target, Edit::Redo).expect("redo");
    assert_eq!(redone.delta(), written.delta());
    let content = session.document().content();
    assert_eq!(content.len_bytes(), EDITABLE_LIMIT);
    assert_eq!(
        content.chunks(0..5).expect("prefix").collect::<String>(),
        "\u{feff}\r\n"
    );
}

#[test]
fn unbounded_replacements_validate_new_text_and_preserve_original_controls() {
    let initial = format!("ø\0{}\u{7f}", "a".repeat(EDITABLE_LIMIT));
    let mut session = Session::new(initial.clone());
    assert_eq!(session.byte_limit(), None);
    let target = session.snapshot();
    let range = 2..3;
    let value = "🌱\t\r\n";
    assert_eq!(session.check_replace(target, range.clone(), value), Ok(()));
    let written = session
        .apply(target, Edit::Replace { range, value })
        .expect("replace original control above the product limit");
    assert_eq!(written.delta().expect("change").new.len(), value.len());
    let restored = session.apply(written.snapshot(), Edit::Undo).expect("undo");
    let current = restored.snapshot();

    for (snapshot, range, value, rejection) in [
        (target, 1..2, "\0", Rejection::Stale),
        (current, 0..1, "\0", Rejection::InvalidRange),
        (current, 0..initial.len() + 1, "\0", Rejection::InvalidRange),
        (current, 2..3, "\0", Rejection::RawControl),
        (current, 2..2, "🌱\u{85}x", Rejection::RawControl),
    ] {
        assert_eq!(
            session.check_replace(snapshot, range.clone(), value),
            Err(rejection)
        );
        assert_eq!(
            session.apply(snapshot, Edit::Replace { range, value }),
            Err(rejection)
        );
        assert_eq!(session.snapshot(), current);
    }
    let content = session.document().content();
    assert_eq!(content.len_bytes(), initial.len());
    assert_eq!(
        content
            .chunks(0..initial.len())
            .expect("restored")
            .collect::<String>(),
        initial
    );
    let redone = session
        .apply(current, Edit::Redo)
        .expect("redo after refusals");
    assert_eq!(redone.delta(), written.delta());
}
