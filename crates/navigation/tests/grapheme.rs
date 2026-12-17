use pell_document::{Document, TextSnapshot};
use pell_navigation::grapheme::{Error, is_boundary, next, previous};
use pell_navigation::{Affinity, Anchor};
use unicode_segmentation::UnicodeSegmentation;

fn compare(text: &TextSnapshot, source: &str, at: usize) {
    let boundaries: Vec<_> = source
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain([source.len()])
        .collect();
    let limit = source.len();
    let prev = boundaries.iter().copied().rev().find(|&i| i < at);
    let following = boundaries.iter().copied().find(|&i| i > at);
    assert_eq!(previous(text, at, limit), Ok(prev), "previous at {at}");
    assert_eq!(next(text, at, limit), Ok(following), "next at {at}");
    assert_eq!(
        is_boundary(text, at, limit),
        Ok(boundaries.contains(&at)),
        "boundary at {at}"
    );
}

#[test]
fn matches_contiguous_segmentation_from_every_scalar() {
    for s in [
        "",
        "a\r\nb\u{301}\u{308}c",
        "🇩🇰🇯🇵🇵🇱🇦",
        "👩🏽‍💻👨‍👨‍👧‍👦",
        "क्ष क्‍ष हिन्दी",
        "\u{600}🇦🇧\u{600}👩\u{600}क",
    ] {
        let doc = Document::new(s);
        for at in (0..=s.len()).filter(|&i| s.is_char_boundary(i)) {
            compare(doc.content(), s, at);
        }
    }
}

#[test]
fn scalar_anchors_remain_valid_inside_a_grapheme() {
    let doc = Document::new("e\u{301}");
    let text = doc.content();
    let anchor = Anchor {
        byte: 1,
        affinity: Affinity::After,
    };
    assert_eq!(anchor.check(text), Ok(()));
    assert_eq!(is_boundary(text, 1, 3), Ok(false));
    for at in [2, 4, usize::MAX] {
        assert_eq!(previous(text, at, 0), Err(Error::InvalidOffset));
        assert_eq!(next(text, at, 0), Err(Error::InvalidOffset));
        assert_eq!(is_boundary(text, at, 0), Err(Error::InvalidOffset));
    }
}

#[test]
fn edges_and_exact_byte_limits() {
    let doc = Document::new("é");
    let text = doc.content();
    assert_eq!(previous(text, 0, 0), Ok(None));
    assert_eq!(next(text, 2, 0), Ok(None));
    assert_eq!(is_boundary(text, 0, 0), Ok(true));
    assert_eq!(is_boundary(text, 2, 0), Ok(true));
    assert_eq!(next(text, 0, 1), Err(Error::Incomplete));
    assert_eq!(previous(text, 2, 1), Err(Error::Incomplete));
    assert_eq!(next(text, 0, 2), Ok(Some(2)));
    assert_eq!(previous(text, 2, usize::MAX), Ok(Some(0)));

    let prefix = "x".repeat(8192);
    let doc = Document::new(&format!("{prefix}🇦🇧🇨"));
    let at = prefix.len();
    assert_eq!(next(doc.content(), at, 13), Ok(Some(at + 8)));
    assert_eq!(next(doc.content(), at, 12), Err(Error::Incomplete));
    assert_eq!(previous(doc.content(), at, 2), Ok(Some(at - 1)));
    assert_eq!(is_boundary(doc.content(), at, 4), Err(Error::Incomplete));
    assert_eq!(is_boundary(doc.content(), at, 5), Ok(true));
}

#[test]
fn looks_across_storage_splits_and_refuses_truncated_context() {
    let marks = "\u{301}".repeat(2048);
    for (prefix, tail) in [
        (format!("x👩{marks}\u{200d}"), "💻!"),
        (format!("xक्{marks}"), "ष!"),
        (format!("x{}", "🇦".repeat(1025)), "🇧!"),
        (format!("x{}", "🇦".repeat(1024)), "🇧!"),
    ] {
        let s = format!("{prefix}{tail}");
        let doc = Document::new(&s);
        let text = doc.content();
        let at = prefix.len();
        let split = text
            .chunks(0..at)
            .expect("valid prefix")
            .next()
            .expect("chunk")
            .len();
        assert!(split > 0 && split < at);
        compare(text, &s, split);
        compare(text, &s, at);
        let before = prefix.char_indices().next_back().expect("nonempty").0;
        compare(text, &s, before);
        compare(text, &s, s.len() - 1);
        assert_eq!(is_boundary(text, at, 512), Err(Error::Incomplete));
        assert_eq!(next(text, before, 512), Err(Error::Incomplete));
        assert_eq!(previous(text, s.len() - 1, 512), Err(Error::Incomplete));
    }
}

#[test]
fn long_cluster_requires_progress_in_both_directions() {
    let s = format!("a{}", "\u{301}".repeat(2048));
    let doc = Document::new(&s);
    let text = doc.content();
    assert_eq!(next(text, 0, s.len() - 1), Err(Error::Incomplete));
    assert_eq!(previous(text, s.len(), s.len() - 1), Err(Error::Incomplete));
    compare(text, &s, 0);
    compare(text, &s, s.len());
}
