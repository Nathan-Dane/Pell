use super::*;
use crate::TextSnapshot;

#[test]
fn exact_coordinates_and_ranges_match_snapshot() -> Result<(), Error> {
    for text in ["", "\u{feff}a\r\né水😀e\u{301}👩‍💻\0"] {
        let resident = Resident::from_text(text)?;
        let baseline = TextSnapshot::new(text);
        for byte in 0..=text.len() + 1 {
            let at = byte as u64;
            assert_eq!(
                resident.byte_to_utf16(at),
                baseline
                    .byte_to_utf16(byte)
                    .map(|n| n as u64)
                    .map_err(|_| Error::InvalidRange)
            );
            if text.is_char_boundary(byte) {
                let (left, right) = resident.split(at)?;
                assert_eq!(left.summary(), text[..byte].encode_utf16().count() as u64);
                assert_eq!(
                    right.chunks(0..right.len())?.collect::<String>(),
                    &text[byte..]
                );
                let joined = left.join(&right)?;
                assert_eq!(
                    joined.chunks(0..joined.len())?.count(),
                    usize::from(!text.is_empty())
                );
                assert_eq!(joined.summary(), resident.summary());
            } else {
                assert!(matches!(resident.split(at), Err(Error::InvalidRange)));
            }
            for end in 0..=text.len() + 1 {
                let forward = resident.chunks(at..end as u64);
                let reverse = resident.reverse_chunks(at..end as u64);
                if let Some(expected) = text.get(byte..end) {
                    let chunks: Vec<_> = forward?.collect();
                    assert_eq!(chunks.concat(), expected);
                    assert!(chunks.iter().all(|chunk| !chunk.is_empty()));
                    assert!(reverse?.eq(chunks.into_iter().rev()));
                } else {
                    assert!(matches!(forward, Err(Error::InvalidRange)));
                    assert!(matches!(reverse, Err(Error::InvalidRange)));
                }
            }
        }
        for units in 0..=text.encode_utf16().count() + 1 {
            assert_eq!(
                resident.utf16_to_byte(units as u64),
                baseline
                    .utf16_to_byte(units)
                    .map(|n| n as u64)
                    .map_err(|_| Error::InvalidRange)
            );
        }
    }
    Ok(())
}

fn check(tree: &Resident) {
    match tree.0.as_deref().expect("nonempty fixture") {
        Node::Leaf(span) => {
            assert!((1..=BLOCK_BYTES).contains(&span.backing.len()));
            assert_eq!(span.summary, span.text().encode_utf16().count() as u64);
        }
        Node::Branch { left, right, .. } => {
            assert!(left.height().abs_diff(right.height()) <= 1);
            assert_eq!(tree.height(), 1 + left.height().max(right.height()));
            assert_eq!(tree.len(), left.len() + right.len());
            assert_eq!(tree.summary(), left.summary() + right.summary());
            check(left);
            check(right);
        }
    }
}

#[test]
fn shared_blocks_keep_wide_coordinates() -> Result<(), Error> {
    let mut tree = Resident::from_text("😀")?;
    for _ in 0..61 {
        tree = tree.join(&tree)?;
    }
    let end = 1_u64 << 63;
    assert_eq!(tree.len(), end);
    assert_eq!(tree.byte_to_utf16(end - 4), Ok(end / 2 - 2));
    assert_eq!(tree.utf16_to_byte(end / 2 - 2), Ok(end - 4));
    assert_eq!(tree.utf16_to_byte(end / 2 - 1), Err(Error::InvalidRange));
    assert_eq!(tree.reverse_chunks(end - 4..end)?.next(), Some("😀"));
    assert!(matches!(tree.join(&tree), Err(Error::Overflow)));
    Ok(())
}

#[test]
fn seams_and_retained_blocks_survive_split_and_join() -> Result<(), Error> {
    let prefix = "a".repeat(BLOCK_BYTES - 1);
    let text = format!("{prefix}😀{}尾", "é🦀\r\n".repeat(9000));
    let tree = Resident::from_text(&text)?;
    let retained = tree.clone();
    check(&tree);
    let seam = prefix.len() as u64;
    assert_eq!(tree.chunks(0..tree.len())?.next(), Some(prefix.as_str()));
    assert_eq!(tree.byte_to_utf16(seam), Ok(seam));
    assert_eq!(tree.utf16_to_byte(seam + 1), Err(Error::InvalidRange));
    assert_eq!(tree.utf16_to_byte(seam + 2), Ok(seam + 4));
    assert!(matches!(tree.split(seam + 1), Err(Error::InvalidRange)));
    assert!(matches!(
        tree.reverse_chunks(0..seam + 1),
        Err(Error::InvalidRange)
    ));
    assert!(matches!(
        tree.chunks(seam + 1..seam + 1),
        Err(Error::InvalidRange)
    ));

    let range = seam - 2..tree.len() - 3;
    let chunks: Vec<_> = tree.chunks(range.clone())?.collect();
    assert_eq!(chunks.concat(), &text[prefix.len() - 2..text.len() - 3]);
    assert!(tree.reverse_chunks(range)?.eq(chunks.into_iter().rev()));

    let (left, right) = tree.split(seam + 4)?;
    let rejoined = left.join(&right)?;
    let changed = left.join(&Resident::from_text("中")?)?.join(&right)?;
    check(&rejoined);
    check(&changed);
    assert_eq!(changed.byte_to_utf16(seam + 7), Ok(seam + 3));
    assert_eq!(
        changed.utf16_to_byte(changed.summary() - 1),
        Ok(changed.len() - 3)
    );
    assert_eq!(changed.chunks(seam..seam + 9)?.collect::<String>(), "😀中é");
    drop(tree);
    let original: Vec<_> = retained.chunks(0..retained.len())?.collect();
    assert_eq!(original.concat(), text);
    let restored: Vec<_> = rejoined.chunks(0..rejoined.len())?.collect();
    assert_eq!(original.len(), restored.len());
    for (a, b) in original.into_iter().zip(restored) {
        assert!(std::ptr::eq(a, b));
    }
    Ok(())
}
