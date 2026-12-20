use super::super::{Presenter, source_rows};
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
