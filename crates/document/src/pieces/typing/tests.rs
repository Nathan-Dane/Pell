use super::*;
use crate::Revision;
use crate::pieces::ResidentDocument;

fn verify(root: &TypingRoot, text: &str) -> Result<(), Error> {
    let len = text.len() as u64;
    assert_eq!(root.len(), len);
    assert_eq!(root.summary(), text.encode_utf16().count() as u64);
    for a in 0..=text.len() + 1 {
        let expected = text
            .get(..a)
            .map(|s| s.encode_utf16().count() as u64)
            .ok_or(Error::InvalidRange);
        assert_eq!(root.byte_to_utf16(a as u64), expected);
        for b in 0..=text.len() + 1 {
            let r = a as u64..b as u64;
            let forward = root.chunks(r.clone());
            let reverse = root.reverse_chunks(r);
            if let Some(slice) = text.get(a..b) {
                let segments = forward?.collect::<Vec<_>>();
                assert!(segments.iter().all(|s| !s.is_empty()));
                assert_eq!(segments.concat(), slice);
                assert!(reverse?.eq(segments.iter().rev().copied()));
            } else {
                // Both endpoints must fail at construction, before iteration.
                assert!(matches!(forward, Err(Error::InvalidRange)));
                assert!(matches!(reverse, Err(Error::InvalidRange)));
            }
        }
    }
    for unit in 0..=root.summary() + 1 {
        let expected = (0..=text.len())
            .find(|&at| {
                text.get(..at)
                    .is_some_and(|s| s.encode_utf16().count() as u64 == unit)
            })
            .map(|at| at as u64)
            .ok_or(Error::InvalidRange);
        assert_eq!(root.utf16_to_byte(unit), expected);
    }
    Ok(())
}

#[test]
fn eager_ranges_and_coordinates_cross_both_seams() -> Result<(), Error> {
    for (left, right) in [("", ""), ("", "水🌱"), ("🌱", ""), ("é🌱", "水🌱")] {
        let mut doc = ResidentDocument::new(&format!("{left}{right}"));
        let at = left.len();
        doc.replace(Revision(0), at..at, "é")?;
        let initial = doc.content();
        doc.replace(Revision(1), at + 2..at + 2, "🌱")?;
        let packed = doc.content();
        let root = packed.root();
        let context = root.context.as_ref().expect("first continuation");
        assert!(Arc::ptr_eq(
            context.base.0.as_ref().expect("base"),
            initial.root().tree.0.as_ref().expect("initial"),
        ));
        assert_eq!(root.height(), initial.root().height());
        assert_eq!(root.tree.height(), 1);
        verify(root, &format!("{left}é🌱{right}"))?;
        let run = root.chunks(at as u64..at as u64 + 6)?.next().expect("run");
        assert_eq!(run, "é🌱");
        doc.replace(Revision(2), at + 6..at + 6, "!")?;
        let extended = doc.content();
        assert!(Arc::ptr_eq(
            context,
            extended.root().context.as_ref().expect("shared")
        ));
        verify(extended.root(), &format!("{left}é🌱!{right}"))?;
        drop(doc);
        assert_eq!(run, "é🌱");
        verify(initial.root(), &format!("{left}é{right}"))?;
    }
    Ok(())
}

#[test]
fn unrelated_edits_seal_once_and_keep_packed_backing() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("LR");
    doc.replace(Revision(0), 1..1, "a")?;
    doc.replace(Revision(1), 2..2, "b")?;
    let packed = doc.content();
    let run = packed.root().chunks(1..3)?.next().expect("packed");
    let (unchanged, empty) = doc.replace(Revision(2), 0..4, "LabR")?;
    assert_eq!(unchanged.delta, None);
    assert_eq!(empty.len(), 0);
    assert_eq!(doc.revision(), Revision(2));
    doc.replace(Revision(2), 3..4, "Z")?;
    let plain = doc.content();
    assert!(plain.root().context.is_none());
    assert!(std::ptr::eq(
        run,
        plain.root().chunks(1..3)?.next().expect("reused")
    ));
    verify(plain.root(), "LabZ")?;
    doc.undo(Revision(3))?;
    assert_eq!(
        doc.replace_with_reservation(Revision(4), 3..3, "c", || None::<()>)
            .err(),
        Some(Error::RetirementBusy)
    );
    assert!(doc.can_redo());
    assert_eq!(doc.revision(), Revision(4));
    doc.redo(Revision(4))?;
    doc.undo(Revision(5))?;
    let (edit, retired) = doc.replace_with_reservation(Revision(6), 3..3, "c", || Some(()))?;
    assert_eq!(retired.len(), 1);
    assert_eq!(edit.revision, Revision(7));
    drop(retired);
    let branch = doc.content();
    assert!(Arc::ptr_eq(
        packed.root().context.as_ref().expect("original"),
        branch.root().context.as_ref().expect("restored"),
    ));
    assert!(!doc.can_redo());
    verify(branch.root(), "LabcR")?;
    doc.replace(Revision(7), 0..5, "")?;
    assert!(doc.content().root().context.is_none());
    verify(doc.content().root(), "")?;
    verify(plain.root(), "LabZ")?;
    verify(packed.root(), "LabR")?;
    Ok(())
}

#[test]
fn rollover_starts_from_a_new_plain_root() -> Result<(), Error> {
    let mut doc = ResidentDocument::new("LR");
    let first = "a".repeat(62);
    doc.replace(Revision(0), 1..1, &first)?;
    doc.replace(Revision(1), 63..63, "é")?;
    let full = doc.content();
    assert_eq!(full.root().tree.len(), 64);
    doc.replace(Revision(2), 65..65, "z")?;
    let next = doc.content();
    assert!(next.root().context.is_none());
    doc.replace(Revision(3), 66..66, "!")?;
    let tip = doc.content();
    let context = tip.root().context.as_ref().expect("new run");
    assert!(Arc::ptr_eq(
        context.base.0.as_ref().expect("base"),
        next.root().tree.0.as_ref().expect("next"),
    ));
    let run = format!("{first}é");
    assert!(tip.root().chunks(0..68)?.eq(["L", run.as_str(), "z!", "R"]));
    assert!(full.root().chunks(0..66)?.eq(["L", run.as_str(), "R"]));
    Ok(())
}

#[test]
fn checked_totals_near_maximum_keep_a_real_suffix() -> Result<(), Error> {
    let one = Resident::from_text("x")?;
    let mut all = one.clone();
    for _ in 1..64 {
        all = all.join(&all)?.join(&one)?;
    }
    let end = u64::MAX;
    let at = end - 7;
    let prefix = all.split(end - 6)?.0;
    let initial = TypingRoot::from(prefix).splice(at..at, "é")?;
    let tip = initial.extend_insertion(at..at + 2, "🌱")?.expect("packed");
    assert_eq!(tip.len(), end);
    assert_eq!(tip.summary(), end - 3);
    assert_eq!(tip.byte_to_utf16(end), Ok(end - 3));
    assert_eq!(tip.utf16_to_byte(end - 3), Ok(end));
    assert_eq!(tip.utf16_to_byte(at + 2), Err(Error::InvalidRange));
    assert_eq!(tip.utf16_to_byte(end), Err(Error::InvalidRange));
    assert!(tip.reverse_chunks(at - 1..end)?.eq(["x", "é🌱", "x"]));
    assert!(matches!(
        tip.extend_insertion(at + 2..at + 6, "!"),
        Err(Error::Overflow)
    ));
    let changed = tip.splice(end - 1..end, "b")?;
    assert!(changed.chunks(at..end)?.eq(["é🌱", "b"]));
    assert!(tip.chunks(at..end)?.eq(["é🌱", "x"]));
    Ok(())
}

#[test]
fn streamed_base_keeps_fragmented_sides_borrowed_across_an_interior_edit() -> Result<(), Error> {
    let side = "é🌱".repeat(4096);
    let text = side.repeat(2);
    let mut doc =
        ResidentDocument::from_reader(text.as_bytes(), text.len() as u64).expect("stream");
    let at = side.len();
    doc.replace(Revision(0), at..at, "é")?;
    let first = doc.content();
    doc.replace(Revision(1), at + 2..at + 2, "🌱")?;
    let snap = doc.content();
    let root = snap.root();
    let cut = at as u64;
    let left = first.root().chunks(0..cut)?;
    let right = first.root().reverse_chunks(cut + 2..first.root().len())?;
    let before = root.chunks(0..cut)?;
    let after = root.reverse_chunks(cut + 6..root.len())?;
    let all = root.chunks(0..root.len())?.collect::<Vec<_>>();
    assert!(all.len() > 5);
    assert!(
        root.reverse_chunks(0..root.len())?
            .eq(all.iter().rev().copied())
    );
    assert_eq!(
        doc.replace(Revision(2), at + 1..at + 1, "x").err(),
        Some(Error::InvalidRange)
    );
    assert_eq!(doc.revision(), Revision(2));
    doc.replace(Revision(2), at + 2..at + 2, "x")?;
    assert_eq!(
        doc.content()
            .root()
            .chunks(cut..cut + 7)?
            .collect::<String>(),
        "éx🌱"
    );
    drop(doc);
    assert!(
        left.map(std::ptr::from_ref)
            .eq(before.map(std::ptr::from_ref))
    );
    assert!(
        right
            .map(std::ptr::from_ref)
            .eq(after.map(std::ptr::from_ref))
    );
    assert_eq!(all.concat(), format!("{side}é🌱{side}"));
    Ok(())
}
