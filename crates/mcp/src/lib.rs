//! In-process editing seam. No listener or external access is enabled.
use pell_actions::{Document, Edit, Rejection, Revision, apply};

/// A host-created editing capability bound to a single borrowed session.
/// Dropping the borrow ends access. Saving is outside this capability.
pub struct EditGrant<'a>(&'a mut Document);

impl<'a> EditGrant<'a> {
    pub fn for_session(document: &'a mut Document) -> Self {
        Self(document)
    }

    pub fn invoke(&mut self, expected: Revision, edit: Edit<'_>) -> Result<Revision, Rejection> {
        apply(self.0, expected, edit)
    }
}

#[test]
fn cross_surface_undo_and_stale_refusal() {
    let mut doc = Document::new("- [ ] Orø".into());
    let original = doc.revision();
    let edit = Edit::Replace {
        range: 3..4,
        value: "x",
    };
    let written = EditGrant::for_session(&mut doc)
        .invoke(original, edit)
        .expect("granted edit");
    assert_eq!(doc.text(), "- [x] Orø");
    let restored = apply(&mut doc, written, Edit::Undo).expect("local undo");
    assert_eq!(doc.text(), "- [ ] Orø");
    let mut client = EditGrant::for_session(&mut doc);
    assert_eq!(client.invoke(original, Edit::Redo), Err(Rejection::Stale));
    client.invoke(restored, Edit::Redo).expect("redo");
    assert_eq!(doc.text(), "- [x] Orø");
}
