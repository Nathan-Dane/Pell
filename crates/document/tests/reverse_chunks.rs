use pell_document::{Document, Rejection};

#[test]
fn empty_ranges_and_scalar_boundaries_are_checked() -> Result<(), Rejection> {
    let empty = Document::new("");
    assert_eq!(empty.content().reverse_chunks(0..0)?.next(), None);
    let doc = Document::new("x🌱é");
    let text = doc.content();
    for at in [0, 1, 5, 7] {
        assert_eq!(text.reverse_chunks(at..at)?.next(), None);
    }
    assert!(text.reverse_chunks(1..7)?.eq(["🌱é"]));
    let end = text.len_bytes();
    for range in [2..5, 1..4, 6..6, end..0, 0..end + 1, end + 1..end + 1] {
        assert!(matches!(
            text.reverse_chunks(range),
            Err(Rejection::InvalidRange)
        ));
    }
    Ok(())
}

#[test]
fn retained_unicode_slice_reverses_chunks_without_reversing_their_text() -> Result<(), Rejection> {
    let body = "🌱e\u{301}\r\n界".repeat(4096);
    let mut doc = Document::new(&format!("ø{body}愛"));
    let original = doc.content().clone();
    let start = "ø".len();
    let range = start..start + body.len();
    let forward = original.chunks(range.clone())?.collect::<Vec<_>>();
    assert!(forward.len() > 2);
    doc.replace(doc.revision(), range.clone(), "changed")?;
    let mut backward = original.reverse_chunks(range)?.collect::<Vec<_>>();
    backward.reverse();
    assert_eq!(backward, forward);
    assert_eq!(backward.concat(), body);
    Ok(())
}
