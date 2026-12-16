use pell_document::{Document, Rejection, Revision};

#[test]
fn round_trip_preserves_unrelated_bytes() {
    let source = "\u{feff}Orø\r\n- [ ] 0042\nend  ";
    let mut doc = Document::new(source.into());
    let start = source.find("0042").expect("fixture");
    let edit = doc
        .replace(Revision(0), start..start + 4, "日")
        .expect("edit");
    assert_eq!(doc.text(), "\u{feff}Orø\r\n- [ ] 日\nend  ");
    let undo = doc.undo(edit).expect("undo");
    assert_eq!(doc.text().as_bytes(), source.as_bytes());
    assert_eq!(doc.redo(edit), Err(Rejection::Stale));
    assert_eq!(doc.redo(undo), Ok(Revision(3)));
    assert_eq!(doc.text(), source.replace("0042", "日"));
}

#[test]
fn refused_and_identical_edits_preserve_redo() {
    let mut doc = Document::new("🌱".into());
    let r = doc.replace(Revision(0), 4..4, "!").expect("insert");
    let r = doc.undo(r).expect("undo");
    assert_eq!(doc.replace(r, 1..2, "x"), Err(Rejection::InvalidRange));
    assert_eq!(doc.replace(r, 0..9, "x"), Err(Rejection::InvalidRange));
    assert_eq!(doc.replace(Revision(0), 0..0, "x"), Err(Rejection::Stale));
    assert_eq!(doc.replace(r, 0..4, "🌱"), Ok(r));
    assert!(doc.can_redo());
    let next = doc.replace(r, 0..4, "").expect("delete");
    assert_eq!(doc.redo(next), Err(Rejection::EmptyHistory));
    assert_eq!(doc.text(), "");
    doc.undo(next).expect("undo deletion");
    assert_eq!(doc.text(), "🌱");
}
