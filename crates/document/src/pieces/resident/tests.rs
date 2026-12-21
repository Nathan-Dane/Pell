use super::super::Node;
use super::*;
use crate::TextSnapshot;
use std::io::ErrorKind;

#[cfg(target_pointer_width = "64")]
#[test]
fn compact_node_sizes() {
    assert_eq!(size_of::<Node<str>>(), 24);
    assert_eq!(size_of::<Node<crate::pieces::Backing>>(), 32);
}

#[test]
fn compact_limit_promotes_and_demotes_without_changing_old_readers() -> Result<(), Error> {
    const LIMIT: u64 = 0xff_ffff;
    let mut power = Resident::from_text("x")?;
    for _ in 0..24 {
        power = power.join(&power)?;
    }
    let (compact, _) = power.split(LIMIT)?;
    assert!(matches!(compact.0.as_deref(), Some(Node::Branch { .. })));
    assert_eq!((compact.len(), compact.summary()), (LIMIT, LIMIT));
    assert!(matches!(power.0.as_deref(), Some(Node::Wide(_))));
    assert_eq!(power.summary(), LIMIT + 1);

    // Bytes require the wide variant while UTF-16 still fits in three bytes.
    let start = LIMIT - 3;
    let wide = compact.splice(start..LIMIT, "\u{1f331}")?;
    assert!(matches!(wide.0.as_deref(), Some(Node::Wide(_))));
    assert_eq!(wide.len(), LIMIT + 1);
    assert_eq!(wide.summary(), LIMIT - 1);
    assert_eq!(wide.byte_to_utf16(start), Ok(start));
    assert_eq!(wide.utf16_to_byte(start + 1), Err(Error::InvalidRange));
    assert_eq!(wide.utf16_to_byte(start + 2), Ok(LIMIT + 1));
    let (left, right) = wide.split(start)?;
    assert!(matches!(left.0.as_deref(), Some(Node::Branch { .. })));
    let restored = left.join(&right)?;
    assert_eq!(
        restored.reverse_chunks(start..LIMIT + 1)?.next(),
        Some("\u{1f331}")
    );
    assert!(compact.chunks(start..LIMIT)?.eq(["x", "x", "x"]));
    assert!(power.chunks(start..LIMIT + 1)?.eq(["x", "x", "x", "x"]));
    Ok(())
}

#[test]
fn maximum_resident_totals_are_exact_and_checked() -> Result<(), Error> {
    let one = Resident::from_text("a")?;
    let mut tree = one.clone();
    for _ in 1..64 {
        tree = tree.join(&tree)?.join(&one)?;
    }
    let end = u64::MAX;
    assert_eq!((tree.len(), tree.summary()), (end, end));
    assert_eq!(tree.byte_to_utf16(end), Ok(end));
    assert_eq!(tree.utf16_to_byte(end), Ok(end));
    assert!(matches!(tree.join(&one), Err(Error::Overflow)));
    let (left, last) = tree.split(end - 1)?;
    assert_eq!(left.summary(), end - 1);
    assert_eq!(last.chunks(0..1)?.next(), Some("a"));
    assert_eq!(left.join(&last)?.len(), end);
    Ok(())
}

#[test]
fn compact_leaf_checks_offsets_and_rejoins_the_same_backing() -> Result<(), Error> {
    let block = Resident::from_text(&"x".repeat(BLOCK_BYTES))?;
    let (left, right) = block.split(block.len() - 1)?;
    let merged = left.join(&right)?;
    assert!(matches!(merged.0.as_deref(), Some(Node::Leaf { .. })));
    assert!(Arc::ptr_eq(
        block.edge(true).expect("old").backing,
        merged.edge(true).expect("rejoined").backing
    ));
    let end = u64::from(u16::MAX) + 1;
    let oversized: Arc<str> = "x".repeat(65536).into();
    assert!(matches!(
        Resident::leaf(oversized, end - 1..end),
        Err(Error::Overflow)
    ));
    Ok(())
}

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
    match tree.view().expect("nonempty fixture") {
        View::Leaf(span) => {
            assert!((1..=BLOCK_BYTES).contains(&span.backing.len()));
            assert!(!span.text().is_empty());
            assert_eq!(span.summary, span.text().encode_utf16().count() as u64);
        }
        View::Branch { left, right, .. } => {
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
fn single_block_edits_match_flat_text_at_every_leaf_boundary() -> Result<(), Error> {
    let blocks = ["é😀z", "水\r\n", "a🦀b", "ø末"];
    let mut tree = Resident::default();
    for block in blocks {
        let (_, fragment) = Resident::from_text(&format!("前{block}"))?.split(3)?;
        tree = tree.join(&fragment)?;
    }
    let original = blocks.concat();
    let mut base = 0;
    for block in blocks {
        for start in 0..=block.len() {
            for end in start..=block.len() {
                if block.get(start..end).is_none() {
                    continue;
                }
                let old = base + start..base + end;
                let mut expected = original.clone();
                expected.replace_range(old.clone(), "🌱é");
                let edited = tree
                    .splice_block(old.start as u64..old.end as u64, "🌱é")?
                    .expect("one leaf including its edges");
                check(&edited);
                let chunks: Vec<_> = edited.chunks(0..edited.len())?.collect();
                assert_eq!(chunks.concat(), expected);
                assert!(
                    edited
                        .reverse_chunks(0..edited.len())?
                        .eq(chunks.into_iter().rev())
                );
                for (byte, _) in expected.char_indices() {
                    let units = expected[..byte].encode_utf16().count() as u64;
                    assert_eq!(edited.byte_to_utf16(byte as u64)?, units);
                    assert_eq!(edited.utf16_to_byte(units)?, byte as u64);
                }
            }
        }
        base += block.len();
    }
    assert!(tree.splice_block(2..10, "x")?.is_none());
    assert!(tree.chunks(0..tree.len())?.eq(blocks));
    Ok(())
}

#[test]
fn extending_an_insertion_requires_one_whole_block_ending_at_the_seam() -> Result<(), Error> {
    let tree = Resident::from_text("é水")?;
    let (left, right) = tree.split(2)?;
    assert!(left.extend_insertion(0..2, "!")?.is_none());
    assert!(right.extend_insertion(0..3, "!")?.is_none());
    assert!(tree.extend_insertion(0..2, "!")?.is_none());
    let pair = tree.join(&Resident::from_text("🌱")?)?;
    assert!(pair.extend_insertion(2..9, "!")?.is_none());
    Ok(())
}

#[test]
fn repeated_seam_edits_balance_and_deletion_rejoins_original_span() -> Result<(), Error> {
    let original = Resident::from_text("水😀")?;
    let mut tree = original.clone();
    for _ in 0..128 {
        tree = tree.splice(3..3, "é")?;
        check(&tree);
    }
    let restored = tree.splice(3..tree.len() - 4, "")?;
    check(&restored);
    assert!(restored.chunks(0..7)?.eq(["水😀"]));
    assert!(Arc::ptr_eq(
        original.edge(true).expect("original").backing,
        restored.edge(true).expect("restored").backing
    ));
    Ok(())
}

#[test]
fn whole_leaf_replacement_shares_siblings_along_the_path() -> Result<(), Error> {
    let mut builder = Builder::default();
    for block in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        builder.push(block)?;
    }
    let tree = builder.finish()?;
    let edited = tree.splice(5..6, "😀")?;
    check(&edited);
    let (mut before, mut after) = (&tree, &edited);
    for right in [true, false, true] {
        let (a, b) = before.children();
        let (x, y) = after.children();
        let (old, shared) = if right { (a, x) } else { (b, y) };
        assert!(Arc::ptr_eq(
            old.0.as_ref().expect("old sibling"),
            shared.0.as_ref().expect("shared sibling")
        ));
        (before, after) = if right { (b, y) } else { (a, x) };
    }
    assert_eq!(
        edited.chunks(0..edited.len())?.collect::<String>(),
        "abcde😀gh"
    );
    assert_eq!(tree.chunks(0..tree.len())?.collect::<String>(), "abcdefgh");
    Ok(())
}

struct ShortReads<'a> {
    bytes: &'a [u8],
    width: usize,
}

impl Read for ShortReads<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let len = buf.len().min(self.width);
        self.bytes.read(&mut buf[..len])
    }
}

#[test]
fn short_reads_preserve_blocks_and_coordinates() -> Result<(), Error> {
    for carry in 1..=3 {
        let prefix = "a".repeat(BLOCK_BYTES - carry);
        let text = format!("{prefix}😀\r\n\0é水\u{feff}");
        let direct = Resident::from_text(&text)?;
        for width in [1, 3, 257, BLOCK_BYTES] {
            let input = ShortReads {
                bytes: text.as_bytes(),
                width,
            };
            let tree = Resident::read(input, u64::MAX).expect("valid stream");
            check(&tree);
            let seam = prefix.len() as u64;
            assert_eq!(tree.len(), text.len() as u64);
            assert!(
                tree.chunks(0..tree.len())?
                    .eq(direct.chunks(0..direct.len())?)
            );
            assert_eq!(tree.chunks(0..tree.len())?.next(), Some(prefix.as_str()));
            assert_eq!(tree.byte_to_utf16(seam + 4), Ok(seam + 2));
            assert_eq!(tree.utf16_to_byte(seam + 1), Err(Error::InvalidRange));
        }
    }
    Ok(())
}

#[test]
fn stream_balances_many_blocks_and_retains_every_byte() -> Result<(), Error> {
    let text = format!("\u{feff}{}\0", "é🦀\r\n".repeat(256 * BLOCK_BYTES / 8));
    let tree = Resident::read(text.as_bytes(), text.len() as u64).expect("exact limit");
    check(&tree);
    assert_eq!(tree.chunks(0..tree.len())?.count(), 257);
    assert_eq!(tree.chunks(0..tree.len())?.collect::<String>(), text);
    Ok(())
}

#[test]
fn stream_validates_before_probing_one_byte() -> io::Result<()> {
    for limit in [0, u64::MAX] {
        assert_eq!(Resident::read(io::empty(), limit)?.len(), 0);
    }
    for limit in [0, 4] {
        let mut bytes = "😀xy".as_bytes();
        let result = Resident::read(&mut bytes, limit);
        assert_eq!(
            result.err().expect("oversize").kind(),
            ErrorKind::FileTooLarge
        );
        assert_eq!(bytes, &"😀xy".as_bytes()[limit as usize + 1..]);
    }
    for limit in 1..=3 {
        let mut bytes = "😀".as_bytes();
        let result = Resident::read(&mut bytes, limit);
        assert_eq!(
            result.err().expect("split scalar").kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(bytes.len() as u64, 4 - limit);
    }
    for malformed in [
        b"a\xff".as_slice(),
        b"\xc0\x80",
        b"\xed\xa0\x80",
        b"\xf0\x90",
    ] {
        let result = Resident::read(malformed, u64::MAX);
        assert_eq!(
            result.err().expect("invalid UTF-8").kind(),
            ErrorKind::InvalidData
        );
    }
    Ok(())
}

#[test]
fn stream_propagates_interruptions_during_input_and_probe() {
    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(ErrorKind::Interrupted.into())
        }
    }
    for limit in [1, 2] {
        let result = Resident::read(b"a".as_slice().chain(Interrupted), limit);
        assert_eq!(
            result.err().expect("read failed").kind(),
            ErrorKind::Interrupted
        );
    }
    for limit in [1, 2] {
        let result = Resident::read(b"\xff".as_slice().chain(Interrupted), limit);
        assert_eq!(
            result.err().expect("malformed before next read").kind(),
            ErrorKind::InvalidData
        );
    }
}

#[test]
fn ascii_identity_checks_wide_bounds_before_returning() -> Result<(), Error> {
    let mut ascii = Resident::from_text("a")?;
    for _ in 0..63 {
        ascii = ascii.join(&ascii)?;
    }
    let end = ascii.len();
    assert_eq!(ascii.byte_to_utf16(end - 1), Ok(end - 1));
    assert_eq!(ascii.utf16_to_byte(end - 1), Ok(end - 1));
    assert_eq!(ascii.byte_to_utf16(u64::MAX), Err(Error::InvalidRange));
    assert_eq!(ascii.utf16_to_byte(u64::MAX), Err(Error::InvalidRange));
    assert!(matches!(
        ascii.chunks(end..end + 1),
        Err(Error::InvalidRange)
    ));

    let mixed = Resident::from_text("水")?.join(&ascii)?;
    assert_eq!(mixed.byte_to_utf16(end), Ok(end - 2));
    assert_eq!(mixed.utf16_to_byte(end - 2), Ok(end));
    Ok(())
}

#[test]
fn middle_lookups_match_snapshot_after_splitting_mixed_blocks() -> Result<(), Error> {
    let text = format!("{}abc😀z", "a水é🦀".repeat(900));
    let (_, tree) = Resident::from_text(&format!("前{text}"))?.split(3)?;
    let baseline = TextSnapshot::new(&text);
    let mut seed = 0x9e37_79b9_u32;
    for _ in 0..512 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let byte = seed as usize % text.len();
        let unit = seed as usize % tree.summary() as usize;
        assert_eq!(
            tree.byte_to_utf16(byte as u64),
            baseline
                .byte_to_utf16(byte)
                .map(|n| n as u64)
                .map_err(|_| Error::InvalidRange),
            "byte {byte}"
        );
        assert_eq!(
            tree.utf16_to_byte(unit as u64),
            baseline
                .utf16_to_byte(unit)
                .map(|n| n as u64)
                .map_err(|_| Error::InvalidRange),
            "unit {unit}"
        );
    }
    assert_eq!(
        tree.utf16_to_byte(tree.summary() - 2),
        Err(Error::InvalidRange)
    );
    assert_eq!(tree.byte_to_utf16(tree.len() - 2), Err(Error::InvalidRange));
    Ok(())
}

#[test]
fn fragmented_ranges_keep_exact_chunks_across_deep_forks() -> Result<(), Error> {
    let blocks: Vec<_> = (0..128).map(|i| format!("{i:03}😀z")).collect();
    let mut tree = Resident::default();
    for block in &blocks {
        let (_, fragment) = Resident::from_text(&format!("é{block}"))?.split(2)?;
        tree = tree.join(&fragment)?;
    }
    let retained = tree.clone();
    let seam = tree.len() / 2;
    let (left, right) = tree.split(seam - 1)?;
    let edited = left.join(&Resident::from_text("水")?)?.join(&right)?;
    let pair = seam + 2..seam + 6;
    assert!(edited.chunks(pair.clone())?.eq(["z", "064"]));
    assert!(edited.reverse_chunks(pair)?.eq(["064", "z"]));
    assert!(
        edited
            .chunks(seam - 5..seam + 6)?
            .eq(["😀", "水", "z", "064"])
    );
    assert!(
        edited
            .reverse_chunks(seam - 5..seam + 6)?
            .eq(["064", "z", "水", "😀"])
    );
    drop(tree);

    assert!(
        retained
            .chunks(0..retained.len())?
            .eq(blocks.iter().map(String::as_str))
    );
    assert!(
        retained
            .reverse_chunks(0..retained.len())?
            .eq(blocks.iter().rev().map(String::as_str))
    );
    for cut in (8..retained.len()).step_by(8) {
        let next = &blocks[(cut / 8) as usize][..3];
        assert!(retained.chunks(cut - 5..cut + 3)?.eq(["😀z", next]));
        assert!(retained.reverse_chunks(cut - 5..cut + 3)?.eq([next, "😀z"]));
        assert!(matches!(
            retained.chunks(cut - 2..cut + 3),
            Err(Error::InvalidRange)
        ));
        assert!(matches!(
            retained.reverse_chunks(cut - 5..cut + 4),
            Err(Error::InvalidRange)
        ));
    }
    Ok(())
}

#[test]
fn shared_blocks_keep_wide_coordinates() -> Result<(), Error> {
    let mut tree = Resident::from_text("😀😀")?;
    for _ in 0..60 {
        tree = tree.join(&tree)?;
    }
    let end = 1_u64 << 63;
    assert_eq!(tree.len(), end);
    assert_eq!(tree.byte_to_utf16(end - 4), Ok(end / 2 - 2));
    assert_eq!(tree.utf16_to_byte(end / 2 - 2), Ok(end - 4));
    assert_eq!(tree.utf16_to_byte(end / 2 - 1), Err(Error::InvalidRange));
    assert_eq!(tree.reverse_chunks(end - 4..end)?.next(), Some("😀"));
    assert!(matches!(tree.join(&tree), Err(Error::Overflow)));
    let (left, right) = tree.split(end - 4)?;
    assert_eq!(left.summary(), end / 2 - 2);
    assert_eq!(right.chunks(0..4)?.next(), Some("😀"));
    let restored = left.join(&right)?;
    assert_eq!(restored.summary(), end / 2);
    assert!(restored.chunks(end - 8..end)?.eq(["😀😀"]));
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
