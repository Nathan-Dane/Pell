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
fn bounded_grant_refusals_preserve_text_and_history() {
    let original = "ø";
    let replacement = "🌱\t\r\n";
    let mut session = Session::bounded(original.into(), replacement.len()).expect("bounded");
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
    for (value, rejection) in [
        ("12345678", Rejection::TooLarge),
        ("\0", Rejection::RawControl),
    ] {
        assert_eq!(
            EditGrant::for_session(&mut session).invoke(
                target,
                Edit::Replace {
                    range: 0..original.len(),
                    value,
                },
            ),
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
}
