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
    assert_eq!(written.snapshot, session.snapshot());
    assert_eq!(
        written.delta,
        Some(Delta {
            old: 3..4,
            new: 3..7
        })
    );
    assert_eq!(session.document().text(), "- [🌱] Orø");
    let restored = session
        .apply(written.snapshot, Edit::Undo)
        .expect("local undo");
    assert_eq!(
        restored.delta,
        Some(Delta {
            old: 3..7,
            new: 3..4
        })
    );
    assert_eq!(session.document().text(), "- [ ] Orø");
    assert_eq!(
        session.apply(written.snapshot, Edit::Undo),
        Err(Rejection::Stale)
    );
    let mut client = EditGrant::for_session(&mut session);
    assert_eq!(client.invoke(original, Edit::Redo), Err(Rejection::Stale));
    let replacement = || Edit::Replace {
        range: 3..4,
        value: " ",
    };
    assert_eq!(
        client.invoke(written.snapshot, replacement()),
        Err(Rejection::Stale)
    );
    let unchanged = client
        .invoke(restored.snapshot, replacement())
        .expect("identical");
    assert_eq!(unchanged.snapshot, restored.snapshot);
    assert_eq!(unchanged.delta, None);
    let redone = client.invoke(unchanged.snapshot, Edit::Redo).expect("redo");
    assert_eq!(redone.delta, written.delta);
    let undone = client
        .invoke(redone.snapshot, Edit::Undo)
        .expect("granted undo");
    assert_eq!(undone.delta, restored.delta);
    let local = session
        .apply(undone.snapshot, Edit::Redo)
        .expect("local redo");
    assert_eq!(local.delta, written.delta);
    assert_eq!(session.document().text(), "- [🌱] Orø");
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
    assert_eq!(b.document().text(), "B");
    assert!(!b.document().can_undo());
}
