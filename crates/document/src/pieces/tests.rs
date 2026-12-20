use super::*;

/// A resident island after a sparse prefix. No allocation depends on base.
struct Island {
    base: u64,
    bytes: Vec<u8>,
    block: usize,
}

impl Source for Island {
    fn prefix(&self, range: Range<u64>) -> Result<(u64, Chunk<'_>), Error> {
        if range.start < self.base {
            return Ok((1, Chunk::Hole(range.end.min(self.base) - range.start)));
        }
        let start = usize::try_from(range.start - self.base).expect("resident offset");
        let end = usize::try_from(range.end - self.base).expect("resident endpoint");
        let bytes = self.bytes.get(start..end).ok_or(Error::Unavailable)?;
        Ok((1, Chunk::Bytes(&bytes[..bytes.len().min(self.block)])))
    }
}

fn added(bytes: &[u8]) -> Tree {
    Tree::added(bytes.into()).expect("small payload")
}

fn bytes(tree: &Tree, range: Range<u64>) -> Vec<u8> {
    let mut result = Vec::new();
    tree.read(range, &mut |chunk| match chunk {
        Chunk::Bytes(slice) => result.extend_from_slice(slice),
        Chunk::Hole(_) => panic!("unexpected hole"),
    })
    .expect("resident range");
    result
}

fn check(tree: &Tree) -> usize {
    match tree.0.as_deref() {
        None => 0,
        Some(Node::Leaf(span)) => {
            assert!(span.range.start < span.range.end);
            1
        }
        Some(Node::Branch {
            left,
            right,
            len,
            height,
            ..
        }) => {
            assert!(left.0.is_some() && right.0.is_some());
            assert_eq!(Some(*len), left.len().checked_add(right.len()));
            assert_eq!(*height, 1 + left.height().max(right.height()));
            assert!(left.height().abs_diff(right.height()) <= 1);
            let a = left.edge(false).expect("last");
            let b = right.edge(true).expect("first");
            assert!(a.range.end != b.range.start || !a.backing.same(&b.backing));
            check(left) + check(right)
        }
    }
}

#[test]
fn empty_and_invalid_ranges_do_not_touch_backing() {
    let source = Arc::new(Island {
        base: 0,
        bytes: vec![],
        block: 1,
    });
    let empty = Tree::original(source, 1, 0);
    let (a, b) = empty.split(0).expect("empty split");
    assert_eq!(check(&a.join(&b).expect("empty join")), 0);
    assert_eq!(check(&added(&[])), 0);
    let tree = added(&[0xff, 0]);
    fn never(_: Chunk<'_>) {
        panic!("unexpected chunk")
    }
    empty.read(0..0, &mut never).expect("empty");
    tree.read(2..2, &mut never).expect("EOF");
    for range in [Range { start: 2, end: 1 }, 0..3, 3..3] {
        assert_eq!(tree.read(range, &mut never), Err(Error::InvalidRange));
    }
    assert!(matches!(tree.split(3), Err(Error::InvalidRange)));
}

#[test]
fn sparse_offsets_and_checked_summaries() {
    let base = (1_u64 << 32) + 10;
    let source = Arc::new(Island {
        base,
        bytes: vec![0, 255, 1],
        block: 2,
    });
    let tree = Tree::original(source, 1, base + 3);
    let (head, tail) = tree.split(base + 1).expect("large split");
    assert_eq!(bytes(&tail, 0..2), [255, 1]);
    let restored = head.join(&tail).expect("rejoin");
    assert_eq!(check(&restored), 1);
    let mut chunks = Vec::new();
    restored
        .read(0..base + 3, &mut |chunk| chunks.push(chunk))
        .expect("sparse read");
    assert_eq!(
        chunks,
        [
            Chunk::Hole(base),
            Chunk::Bytes(&[0, 255]),
            Chunk::Bytes(&[1])
        ]
    );

    let full = Tree::original(
        Arc::new(Island {
            base: u64::MAX,
            bytes: vec![],
            block: 1,
        }),
        1,
        u64::MAX,
    );
    let (left, right) = full.split(u64::MAX - 1).expect("last byte");
    right
        .read(0..1, &mut |chunk| assert_eq!(chunk, Chunk::Hole(1)))
        .expect("last hole");
    let max = left.join(&added(&[42])).expect("fits exactly");
    assert!(matches!(max.join(&right), Err(Error::Overflow)));
    assert_eq!(bytes(&max, u64::MAX - 1..u64::MAX), [42]);
}

#[test]
fn coalescing_requires_identity_generation_and_adjacency() {
    let source = || {
        Arc::new(Island {
            base: 0,
            bytes: vec![7; 4],
            block: 1,
        })
    };
    let shared = source();
    let original = Tree::original(shared.clone(), 1, 4);
    let (head, tail) = original.split(2).expect("split");
    let other = Tree::original(source(), 1, 4);
    let changed = Tree::original(shared, 2, 4);
    let (_, stale) = changed.split(2).expect("changed generation");
    let joined = head.join(&stale).expect("distinct generations");
    assert_eq!(check(&joined), 2);
    assert_eq!(joined.read(2..4, &mut |_| {}), Err(Error::Changed));
    for tree in [other, added(&[7; 4])] {
        let (_, end) = tree.split(2).expect("split");
        assert_eq!(check(&head.join(&end).expect("distinct")), 2);
    }
    assert_eq!(check(&tail.join(&head).expect("reordered")), 2);
    assert_eq!(check(&head.join(&head).expect("overlap")), 2);
    let (_, last) = original.split(3).expect("gap");
    assert_eq!(check(&head.join(&last).expect("gap")), 2);

    let data = added(&[7; 4]);
    let (a, b) = data.split(2).expect("split added");
    let (_, other) = added(&[7; 4]).split(2).expect("different allocation");
    let distinct = a.join(&other).expect("distinct");
    assert_eq!(check(&distinct), 2);
    assert!(Arc::ptr_eq(
        &distinct.edge(false).expect("suffix").backing,
        &other.edge(true).expect("other").backing
    ));
    let before = head.join(&a).expect("prefix");
    let after = b.join(&tail).expect("suffix");
    assert_eq!(check(&before.join(&after).expect("interior merge")), 3);
}

#[test]
fn independent_wrappers_coalesce_and_edits_reuse_backing() -> Result<(), Error> {
    let source = Arc::new(Island {
        base: 0,
        bytes: b"abcd".to_vec(),
        block: 1,
    });
    let sealed: Arc<[u8]> = (*b"abcd").into();
    let payload: Arc<[u8]> = [42].into();
    for (first, second) in [
        (
            Tree::original(source.clone(), 1, 4),
            Tree::original(source, 1, 4),
        ),
        (Tree::added(sealed.clone())?, Tree::added(sealed)?),
    ] {
        let backing = &first.edge(true).expect("first").backing;
        let other = &second.edge(true).expect("second").backing;
        assert!(!Arc::ptr_eq(backing, other));

        let (head, tail) = first.split(2)?;
        let (_, end) = second.split(2)?;
        let merged = head.join(&end)?;
        assert_eq!(check(&merged), 1);
        assert_eq!(bytes(&merged, 0..4), b"abcd");
        let edited = first.splice_interior(1..3, &payload)?.expect("inside leaf");
        assert_eq!(bytes(&edited, 0..3), b"a*d");
        for tree in [&head, &tail, &merged, &edited] {
            for first_edge in [true, false] {
                let span = tree.edge(first_edge).expect("edge");
                assert!(Arc::ptr_eq(backing, &span.backing));
            }
        }
    }
    Ok(())
}

#[test]
fn read_stops_before_a_gap_or_changed_chunk() {
    struct Interrupted(Result<(u64, Chunk<'static>), Error>);
    impl Source for Interrupted {
        fn prefix(&self, range: Range<u64>) -> Result<(u64, Chunk<'_>), Error> {
            if range.start == 0 {
                return Ok((1, Chunk::Bytes(&[9])));
            }
            assert_eq!(range, 1..2);
            self.0
        }
    }
    for (response, expected) in [
        (Err(Error::Pending), Error::Pending),
        (Err(Error::Unavailable), Error::Unavailable),
        (Ok((2, Chunk::Bytes(&[0]))), Error::Changed),
        (Ok((2, Chunk::Hole(1))), Error::Changed),
        (Ok((1, Chunk::Bytes(&[]))), Error::Unavailable),
        (Ok((1, Chunk::Bytes(&[1, 2]))), Error::Unavailable),
        (Ok((1, Chunk::Hole(0))), Error::Unavailable),
        (Ok((1, Chunk::Hole(u64::MAX))), Error::Unavailable),
    ] {
        let original = Tree::original(Arc::new(Interrupted(response)), 1, 2);
        let tree = original.join(&added(&[8])).expect("append");
        let mut chunks = Vec::new();
        assert_eq!(
            tree.read(0..3, &mut |chunk| chunks.push(chunk)),
            Err(expected)
        );
        assert_eq!(chunks, [Chunk::Bytes(&[9])]);
        assert_eq!(bytes(&tree, 2..3), [8]);
    }
}

#[test]
fn interior_splices_balance_both_sides_and_decline_leaf_edges() -> Result<(), Error> {
    let source = Arc::new(Island {
        base: 0,
        bytes: b"01234".to_vec(),
        block: 1,
    });
    let (_, original) = Tree::original(source, 1, 5).split(1)?;
    let tree = original.join(&added(b"5678"))?;
    let payload: Arc<[u8]> = [0xff, 0].into();
    for (old, expected) in [
        (1..3, &b"1\xff\x0045678"[..]),
        (6..6, &b"123456\xff\x0078"[..]),
    ] {
        let edited = tree.splice_interior(old, &payload)?.expect("inside leaf");
        assert_eq!(check(&edited), 4);
        assert_eq!(bytes(&edited, 0..edited.len()), expected);
    }
    for old in [0..1, 3..4, 4..4, 4..5, 3..5, 7..8] {
        assert!(tree.splice_interior(old, &payload)?.is_none());
    }
    Ok(())
}

#[test]
fn split_and_join_share_unmodified_subtrees() {
    let left = added(&[0, 1]).join(&added(&[2])).expect("left");
    let root = left.join(&added(&[3, 4])).expect("root");
    let (prefix, _) = root.split(4).expect("split right");
    for tree in [&root, &prefix] {
        let (shared, _) = tree.children();
        assert!(Arc::ptr_eq(
            shared.0.as_ref().expect("left"),
            left.0.as_ref().expect("shared")
        ));
    }
    assert_eq!(bytes(&root, 0..5), [0, 1, 2, 3, 4]);
}

#[test]
fn fragmented_edits_match_flat_bytes_and_preserve_old_roots() {
    let mut flat: Vec<u8> = (0..=255).collect();
    let source = Arc::new(Island {
        base: 0,
        bytes: flat.clone(),
        block: 7,
    });
    let mut tree = Tree::original(source, 1, 256);
    let mut snapshots = Vec::new();
    let mut seed = 0x5123_aa77_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    for step in 0..1024 {
        if step % 128 == 0 {
            snapshots.push((tree.clone(), flat.clone()));
        }
        let start = match step % 5 {
            0 => 0,
            1 => flat.len(),
            _ => next() % (flat.len() + 1),
        };
        let end = (start + next() % 4).min(flat.len());
        let payload = (next() as u32).to_le_bytes();
        let insert = &payload[..next() % 5];
        let (before, rest) = tree.split(start as u64).expect("start");
        let (_, after) = rest.split((end - start) as u64).expect("end");
        tree = before
            .join(&added(insert))
            .expect("insert")
            .join(&after)
            .expect("suffix");
        flat.splice(start..end, insert.iter().copied());
        check(&tree);
        assert_eq!(tree.len(), flat.len() as u64);
        assert_eq!(bytes(&tree, 0..tree.len()), flat, "step {step}");
        let a = next() % (flat.len() + 1);
        let b = a + next() % (flat.len() - a + 1);
        assert_eq!(bytes(&tree, a as u64..b as u64), flat[a..b], "step {step}");
    }
    assert!(check(&tree) > 100);
    for (old, expected) in snapshots {
        assert_eq!(bytes(&old, 0..old.len()), expected);
    }
}
