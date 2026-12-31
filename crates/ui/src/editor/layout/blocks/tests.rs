use super::super::{Presenter, caret::LONG, source_rows};
use super::*;
use gpui::px;

fn shape(text: &str) -> Arc<LineLayout> {
    Arc::new(LineLayout {
        width: px(text.len() as f32),
        ..Default::default()
    })
}

fn seed(text: &str) -> (Presenter, Rc<RowMetrics>) {
    let mut presenter = Presenter::untitled();
    let empty = presenter.source_capture().expect("empty");
    presenter.replace_source(&empty, text).expect("seed");
    let rows = RowMetrics::from_rows(source_rows(text).map(|source| Row {
        source,
        line: shape(&text[source.start..source.end]),
    }));
    check(&rows, text);
    (presenter, Rc::new(rows))
}

fn check(rows: &RowMetrics, text: &str) {
    assert_eq!(rows.bytes, text.len());
    assert_eq!(rows.len(), source_rows(text).count());
    assert!(rows.get(rows.len()).is_none());
    for entry in &rows.blocks {
        let min = if rows.blocks.len() == 1 { 1 } else { MIN };
        assert!((min..=MAX).contains(&entry.block.rows.len()));
    }
    let mut widest = 0;
    for (i, source) in source_rows(text).enumerate() {
        let row = rows.at(i);
        assert_eq!(row.source, source);
        let width = source.end - source.start;
        assert_eq!(row.line.width, px(width as f32));
        widest = widest.max(width);
        for byte in source.start..source.next {
            assert_eq!(rows.owner(byte), i);
        }
    }
    assert_eq!(rows.owner(text.len()), rows.len() - 1);
    assert_eq!(rows.width, px(widest as f32));
}

fn edit(p: &mut Presenter, rows: &RowMetrics, range: Range<usize>, value: &str) -> Rc<RowMetrics> {
    let before = p.source_input().expect("source");
    let units = before.utf16_range(range).expect("boundary");
    p.select_source_utf16(&before, units).expect("select");
    let selected = p.source_capture().expect("selection");
    p.replace_source(&selected, value).expect("edit");
    let current = p.source_input().expect("edited source");
    let patched = rows.splice(p, &before, &current, shape).expect("splice");
    check(&patched, &current.text);
    patched
}

#[test]
fn crlf_at_a_block_boundary_shifts_shared_suffix_and_preserves_old_frame() {
    let mut text = "\n".repeat(4 * MAX - 1);
    let at = 2 * MAX;
    text.insert(at - 1, '\r');
    let (mut p, original) = seed(&text);
    let split = edit(&mut p, &original, at..at, "中");
    assert_eq!(split.len(), original.len() + 1);
    assert!(Rc::ptr_eq(
        &original.blocks[0].block,
        &split.blocks[0].block
    ));
    assert!(Rc::ptr_eq(
        &original.blocks[2].block,
        &split.blocks[3].block
    ));
    assert!(Arc::ptr_eq(
        original.at(4 * MAX - 1).line,
        split.at(4 * MAX).line
    ));
    let joined = edit(&mut p, &split, at..at + 3, "");
    check(&joined, &text);
    check(&original, &text);
}

#[test]
fn deleting_whole_blocks_keeps_a_tied_maximum_until_the_last_copy_shrinks() {
    let padding = "\n".repeat(3 * MAX);
    let text = format!("wide{padding}wide{padding}");
    let (mut p, original) = seed(&text);
    let removed = 2 * MAX + 4;
    let shorter = edit(&mut p, &original, 0..removed, "");
    assert_eq!(shorter.width, original.width);
    assert!(Rc::ptr_eq(
        &original.blocks[3].block,
        &shorter.blocks[1].block
    ));
    let narrow = edit(&mut p, &shorter, MAX..MAX + 4, "x");
    assert_eq!(narrow.width, px(1.));
    check(&original, &text);
}

#[test]
fn repeated_growth_and_deletion_rebalance_interior_and_terminal_blocks() {
    let text = "\n".repeat(4 * MAX - 1);
    let (mut p, original) = seed(&text);
    let mut rows = original.clone();
    for _ in 0..32 {
        for end in [2 * MAX - 1, text.len()] {
            let start = end - MAX + 2;
            rows = edit(&mut p, &rows, start..end, "");
            rows = edit(&mut p, &rows, start..start, &text[start..end]);
        }
    }
    check(&rows, &text);
    check(&original, &text);
}

fn ids(rows: &RowMetrics) -> Vec<u64> {
    (0..rows.len()).map(|i| rows.at(i).kept.id).collect()
}

#[test]
fn equal_rows_keep_their_identity_across_edits_above_and_repacking() {
    let (mut p, rows) = seed(&"same\n".repeat(3 * MAX));
    let start = ids(&rows);
    let mut unique = start.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), start.len());

    // A row above is new. Every equal row below is still itself.
    let grown = edit(&mut p, &rows, 0..0, "\n");
    assert_eq!(ids(&grown)[1..], start);
    assert!(!start.contains(&ids(&grown)[0]));
    let back = edit(&mut p, &grown, 0..1, "");
    assert_eq!(ids(&back), start);

    // Remove enough rows to repack the blocks around them.
    let short = edit(&mut p, &back, 5 * 10..5 * (2 * MAX + 20), "");
    assert_eq!(ids(&short)[..10], start[..10]);
    assert_eq!(ids(&short)[10..], start[2 * MAX + 20..]);
}

#[test]
fn an_edited_row_keeps_its_identity_and_a_split_adds_one() {
    let (mut p, rows) = seed("one\ntwo\nthree");
    let start = ids(&rows);
    let typed = edit(&mut p, &rows, 5..5, "x");
    assert_eq!(ids(&typed), start);
    let split = edit(&mut p, &typed, 6..6, "\n");
    let after = ids(&split);
    assert_eq!(
        [after[0], after[1], after[3]],
        [start[0], start[1], start[2]]
    );
    assert!(!start.contains(&after[2]));
    let joined = edit(&mut p, &split, 6..7, "");
    assert_eq!(ids(&joined), start);
    // Joining keeps the row that still has its beginning.
    let merged = edit(&mut p, &joined, 3..4, "");
    assert_eq!(ids(&merged), [start[0], start[2]]);
}

#[test]
fn blank_and_crlf_rows_keep_the_identity_of_surviving_text() {
    // Each case names the old row that every new row continues.
    type Case = (
        &'static str,
        Range<usize>,
        &'static str,
        &'static [Option<usize>],
    );
    let cases: [Case; 13] = [
        // Deleting blank rows at the start leaves the rows below.
        ("\n\nZ", 0..1, "", &[Some(1), Some(2)]),
        ("\r\n\r\nZ", 0..2, "", &[Some(1), Some(2)]),
        ("\n\n\nZ", 0..2, "", &[Some(2), Some(3)]),
        ("\n\nZ", 0..2, "", &[Some(2)]),
        ("a\n\n\nZ", 2..3, "", &[Some(0), Some(2), Some(3)]),
        // A row put before the first one is new.
        ("\nZ", 0..0, "\n", &[None, Some(0), Some(1)]),
        // Typing in a blank first row, or emptying it, keeps the row.
        ("\nZ", 0..0, "x", &[Some(0), Some(1)]),
        ("x\nZ", 0..1, "", &[Some(0), Some(1)]),
        ("\r\nZ", 0..1, "", &[Some(0), Some(1)]),
        // Splitting a break leaves the row before it and adds one.
        ("\r\nZ", 1..1, "x", &[Some(0), None, Some(1)]),
        ("a\r\nZ", 2..2, "x", &[Some(0), None, Some(1)]),
        ("a\nb\r\nZ", 4..4, "x", &[Some(0), Some(1), None, Some(2)]),
        ("one\nZ", 3..3, "\n", &[Some(0), None, Some(1)]),
    ];
    for (text, range, value, expected) in cases {
        let (mut p, rows) = seed(text);
        let old = ids(&rows);
        let new = ids(&edit(&mut p, &rows, range.clone(), value));
        let from: Vec<_> = new
            .iter()
            .map(|id| old.iter().position(|old| old == id))
            .collect();
        assert_eq!(from, expected, "{text:?} {range:?} {value:?}");
        let mut unique = new.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), new.len());
    }
}

#[test]
fn an_edit_elsewhere_does_not_index_a_long_line_again() {
    let long = |text: &str| {
        Arc::new(LineLayout {
            len: text.len(),
            ..Default::default()
        })
    };
    let text = format!("a\n{}\nb", "x".repeat(2 * LONG));
    let mut p = Presenter::untitled();
    let empty = p.source_capture().expect("empty");
    p.replace_source(&empty, &text).expect("seed");
    let rows = RowMetrics::from_rows(source_rows(&text).map(|source| Row {
        source,
        line: long(&text[source.start..source.end]),
    }));
    assert!(rows.at(0).visual().is_none());
    let before = p.source_input().expect("source");
    p.insert_source(&before, Some(0..0), "new\n").expect("edit");
    let current = p.source_input().expect("edited");
    let moved = rows.splice(&p, &before, &current, long).expect("splice");
    let index = |rows: &RowMetrics, i| rows.at(i).visual().cloned().expect("long");
    assert!(Rc::ptr_eq(&index(&rows, 1), &index(&moved, 2)));
}
