use pell_document::{Document, EDITABLE_LIMIT, Rejection};
use pell_navigation::lines::{end, start};

#[test]
fn rejects_non_scalar_and_out_of_bounds_offsets() {
    let doc = Document::new("🌱\r\n");
    for at in [1, 2, 3, 7, usize::MAX] {
        assert_eq!(start(doc.content(), at), Err(Rejection::InvalidRange));
        assert_eq!(end(doc.content(), at), Err(Rejection::InvalidRange));
    }
}

#[test]
fn long_line_reaches_both_edges_from_every_storage_split() -> Result<(), Rejection> {
    let body = "界".repeat((EDITABLE_LIMIT - 5) / 3);
    let doc = Document::new(&format!("x\r\n{body}\ry"));
    let text = doc.content();
    let last = 3 + body.len();
    let mut at = 0;
    let mut splits = 0;
    for chunk in text.chunks(0..text.len_bytes())? {
        at += chunk.len();
        if (3..last).contains(&at) {
            assert_eq!(start(text, at)?, 3);
            assert_eq!(end(text, at)?, last);
            splits += 1;
        }
    }
    assert!(splits > 1);
    assert_eq!(start(text, last)?, 3);
    assert_eq!(end(text, 3)?, last);
    Ok(())
}

#[test]
fn editing_at_a_chunk_boundary_forms_a_break_only_in_the_new_snapshot() -> Result<(), Rejection> {
    let mut doc = Document::new(&"x".repeat(8192));
    let original = doc.content().clone();
    let split = original.chunks(0..8192)?.next().expect("chunk").len();
    assert!(split > 0 && split < 8192);
    doc.replace(doc.revision(), split..split, "\n")?;
    doc.replace(doc.revision(), split..split, "\r")?;
    for at in [split, split + 1] {
        assert_eq!(start(doc.content(), at)?, 0);
        assert_eq!(end(doc.content(), at)?, split);
    }
    assert_eq!(start(doc.content(), split + 2)?, split + 2);
    assert_eq!(end(doc.content(), split + 2)?, 8194);
    assert_eq!(end(&original, split)?, 8192);
    Ok(())
}
