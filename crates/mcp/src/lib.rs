//! In-process editing seam. No listener or external access is enabled.
use pell_actions::{Edit, EditOutcome, Rejection, Session, Snapshot};

/// A host-created editing capability bound to a single borrowed session.
/// Dropping the borrow ends access. Saving is outside this capability.
pub struct EditGrant<'a>(&'a mut Session);

impl<'a> EditGrant<'a> {
    pub fn for_session(session: &'a mut Session) -> Self {
        Self(session)
    }

    pub fn invoke(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection> {
        self.0.apply(expected, edit)
    }
}

#[cfg(test)]
fn assert_text(session: &Session, expected: &str) {
    let text = session.document().content();
    assert_eq!(text.len_bytes(), expected.len());
    assert!(
        text.chunks(0..expected.len())
            .expect("valid range")
            .flat_map(str::bytes)
            .eq(expected.bytes())
    );
}

#[test]
fn cross_surface_undo_and_stale_refusal() {
    use pell_actions::Delta;

    let mut session = Session::new("- [ ] Orø".into());
    let original = session.snapshot();
    let edit = Edit::Replace {
        range: 3..4,
        value: "🌱",
    };
    let written = EditGrant::for_session(&mut session)
        .invoke(original, edit)
        .expect("granted edit");
    assert_eq!(written.before(), original);
    assert_eq!(written.snapshot(), session.snapshot());
    assert_eq!(
        written.delta(),
        Some(&Delta {
            old: 3..4,
            new: 3..7
        })
    );
    assert_text(&session, "- [🌱] Orø");
    let restored = session
        .apply(written.snapshot(), Edit::Undo)
        .expect("local undo");
    assert_eq!(
        restored.delta(),
        Some(&Delta {
            old: 3..7,
            new: 3..4
        })
    );
    assert_text(&session, "- [ ] Orø");
    assert_eq!(
        session.apply(written.snapshot(), Edit::Undo),
        Err(Rejection::Stale)
    );
    let mut client = EditGrant::for_session(&mut session);
    assert_eq!(client.invoke(original, Edit::Redo), Err(Rejection::Stale));
    let replacement = || Edit::Replace {
        range: 3..4,
        value: " ",
    };
    assert_eq!(
        client.invoke(written.snapshot(), replacement()),
        Err(Rejection::Stale)
    );
    let unchanged = client
        .invoke(restored.snapshot(), replacement())
        .expect("identical");
    assert_eq!(unchanged.snapshot(), restored.snapshot());
    assert_eq!(unchanged.delta(), None);
    let redone = client
        .invoke(unchanged.snapshot(), Edit::Redo)
        .expect("redo");
    assert_eq!(redone.delta(), written.delta());
    let undone = client
        .invoke(redone.snapshot(), Edit::Undo)
        .expect("granted undo");
    assert_eq!(undone.delta(), restored.delta());
    let local = session
        .apply(undone.snapshot(), Edit::Redo)
        .expect("local redo");
    assert_eq!(local.delta(), written.delta());
    assert_text(&session, "- [🌱] Orø");
}

#[test]
fn equal_revisions_do_not_redirect_input() {
    let a = Session::new("A".into());
    let mut b = Session::new("B".into());
    let target = a.snapshot();
    let original = b.snapshot();
    let replace = || Edit::Replace {
        range: 0..1,
        value: "x",
    };
    assert_eq!(b.apply(target, replace()), Err(Rejection::Stale));
    let mut grant = EditGrant::for_session(&mut b);
    for edit in [replace(), Edit::Undo, Edit::Redo] {
        assert_eq!(grant.invoke(target, edit), Err(Rejection::Stale));
    }
    assert_eq!(b.snapshot(), original);
    assert_text(&b, "B");
    assert!(!b.document().can_undo());
}

#[test]
fn grant_refusals_preserve_text_and_history_with_and_without_a_limit() {
    let original = "ø";
    let replacement = "🌱\t\r\n";
    let bounded = Session::bounded(original.into(), replacement.len()).expect("bounded");
    for (mut session, over_limit_control) in [
        (Session::new(original.into()), Rejection::RawControl),
        (bounded, Rejection::TooLarge),
    ] {
        let initial = session.snapshot();
        let written = EditGrant::for_session(&mut session)
            .invoke(
                initial,
                Edit::Replace {
                    range: 0..original.len(),
                    value: replacement,
                },
            )
            .expect("allowed Unicode and whitespace");
        assert_text(&session, replacement);
        let undone = EditGrant::for_session(&mut session)
            .invoke(written.snapshot(), Edit::Undo)
            .expect("undo granted edit");
        let target = undone.snapshot();
        for (snapshot, range, value, rejection) in [
            (initial, 1..2, "\0", Rejection::Stale),
            (target, 1..2, "\0", Rejection::InvalidRange),
            (target, 0..3, "\0", Rejection::InvalidRange),
            (target, 0..2, "\0", Rejection::RawControl),
            (target, 0..2, "a\u{85}b", Rejection::RawControl),
            (target, 0..2, "1234567\0", over_limit_control),
        ] {
            assert_eq!(
                EditGrant::for_session(&mut session)
                    .invoke(snapshot, Edit::Replace { range, value }),
                Err(rejection)
            );
            assert_eq!(session.snapshot(), target);
            assert_text(&session, original);
            assert!(!session.document().can_undo());
            assert!(session.document().can_redo());
        }
        EditGrant::for_session(&mut session)
            .invoke(target, Edit::Redo)
            .expect("redo after refusals");
        assert_text(&session, replacement);
        let current = session.snapshot();
        let result = EditGrant::for_session(&mut session).invoke(
            current,
            Edit::Replace {
                range: 0..replacement.len(),
                value: "12345678",
            },
        );
        if session.byte_limit().is_some() {
            assert_eq!(result, Err(Rejection::TooLarge));
            assert_eq!(session.snapshot(), current);
            assert_text(&session, replacement);
        } else {
            result.expect("valid text without a size budget");
            assert_text(&session, "12345678");
        }
    }
}
