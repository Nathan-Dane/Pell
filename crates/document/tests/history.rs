use pell_document::{Delta, Document, Rejection, Revision};

#[test]
fn round_trip_preserves_unrelated_bytes() {
    let source = "\u{feff}Orø\r\n- [ ] 0042\nend  ";
    let mut doc = Document::new(source.into());
    let start = source.find("0042").expect("fixture");
    let edit = doc
        .replace(Revision(0), start..start + 4, "日")
        .expect("edit");
    assert_eq!(doc.text(), "\u{feff}Orø\r\n- [ ] 日\nend  ");
    assert_eq!(edit.revision, Revision(1));
    assert_eq!(
        edit.delta,
        Some(Delta {
            old: start..start + 4,
            new: start..start + 3
        })
    );
    let undo = doc.undo(edit.revision).expect("undo");
    assert_eq!(undo.revision, Revision(2));
    assert_eq!(
        undo.delta,
        Some(Delta {
            old: start..start + 3,
            new: start..start + 4
        })
    );
    assert_eq!(doc.text().as_bytes(), source.as_bytes());
    assert_eq!(doc.redo(edit.revision), Err(Rejection::Stale));
    let redo = doc.redo(undo.revision).expect("redo");
    assert_eq!(redo.revision, Revision(3));
    assert_eq!(redo.delta, edit.delta);
    assert_eq!(doc.text(), source.replace("0042", "日"));
}

#[test]
fn refused_and_identical_edits_preserve_redo() {
    let mut doc = Document::new("🌱".into());
    let insert = doc.replace(Revision(0), 4..4, "!").expect("insert");
    assert_eq!(
        insert.delta,
        Some(Delta {
            old: 4..4,
            new: 4..5
        })
    );
    let r = doc.undo(insert.revision).expect("undo").revision;
    assert_eq!(doc.replace(r, 1..2, "x"), Err(Rejection::InvalidRange));
    assert_eq!(doc.replace(r, 0..9, "x"), Err(Rejection::InvalidRange));
    assert_eq!(doc.replace(Revision(0), 0..0, "x"), Err(Rejection::Stale));
    let unchanged = doc.replace(r, 0..4, "🌱").expect("identical");
    assert_eq!(unchanged.revision, r);
    assert_eq!(unchanged.delta, None);
    assert_eq!(doc.text(), "🌱");
    assert!(doc.can_redo());
    let next = doc.replace(r, 0..4, "").expect("delete");
    assert_eq!(
        next.delta,
        Some(Delta {
            old: 0..4,
            new: 0..0
        })
    );
    assert_eq!(doc.redo(next.revision), Err(Rejection::EmptyHistory));
    assert_eq!(doc.text(), "");
    doc.undo(next.revision).expect("undo deletion");
    assert_eq!(doc.text(), "🌱");
}
