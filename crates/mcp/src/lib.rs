//! In-process editing seam. No listener or external access is enabled.
use pell_actions::{Edit, Rejection, Session, Snapshot};

/// A host-created editing capability bound to a single borrowed session.
/// Dropping the borrow ends access. Saving is outside this capability.
pub struct EditGrant<'a>(&'a mut Session);

impl<'a> EditGrant<'a> {
    pub fn for_session(session: &'a mut Session) -> Self {
        Self(session)
    }

    pub fn invoke(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<Snapshot, Rejection> {
        self.0.apply(expected, edit)
    }
}

#[test]
fn cross_surface_undo_and_stale_refusal() {
    let mut session = Session::new("- [ ] Orø".into());
    let original = session.snapshot();
    let edit = Edit::Replace {
        range: 3..4,
        value: "x",
    };
    let written = EditGrant::for_session(&mut session)
        .invoke(original, edit)
        .expect("granted edit");
    assert_eq!(session.document().text(), "- [x] Orø");
    let restored = session.apply(written, Edit::Undo).expect("local undo");
    assert_eq!(session.document().text(), "- [ ] Orø");
    assert_eq!(session.apply(written, Edit::Undo), Err(Rejection::Stale));
    let mut client = EditGrant::for_session(&mut session);
    assert_eq!(client.invoke(original, Edit::Redo), Err(Rejection::Stale));
    let replacement = Edit::Replace {
        range: 0..1,
        value: "*",
    };
    assert_eq!(client.invoke(written, replacement), Err(Rejection::Stale));
    let redone = client.invoke(restored, Edit::Redo).expect("redo");
    let undone = client.invoke(redone, Edit::Undo).expect("granted undo");
    session.apply(undone, Edit::Redo).expect("local redo");
    assert_eq!(session.document().text(), "- [x] Orø");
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
