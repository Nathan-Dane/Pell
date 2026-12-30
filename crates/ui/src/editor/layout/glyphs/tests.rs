use super::super::*;
use gpui::{FontId, GlyphId, ShapedGlyph, ShapedRun};

const LEN: usize = 1025;

fn line(width: f32, stop: impl Fn(usize) -> (usize, f32)) -> LineLayout {
    // Groups can start midway through a run and span several other runs.
    let runs = [0..0, 0..100, 100..400, 400..400, 400..512, 512..LEN]
        .into_iter()
        .enumerate()
        .map(|(font, range)| ShapedRun {
            font_id: FontId(font),
            glyphs: range
                .map(|i| {
                    let (index, x) = stop(i);
                    ShapedGlyph {
                        id: GlyphId(i as u32),
                        index,
                        position: point(px(x), px(0.)),
                        is_emoji: false,
                    }
                })
                .collect(),
        })
        .collect();
    LineLayout {
        len: LEN,
        width: px(width),
        runs,
        ..Default::default()
    }
}

fn layout(lines: Vec<LineLayout>) -> Layout {
    let text = vec!["x".repeat(LEN); lines.len()].join("\r\n");
    let rows = source_rows(&text).zip(lines).map(|(source, line)| Row {
        source,
        line: Arc::new(line),
    });
    Layout {
        palette: Palette::for_scheme(crate::ColorScheme::Light),
        rows: Rc::new(RowMetrics::from_rows(rows)),
        bounds: Bounds::new(point(px(13.), px(4.)), size(px(640.), px(480.))),
        insets: Insets::default(),
        offset: point(px(53.), px(0.)),
        height: px(20.),
        maximum: Point::default(),
        paint_clearance: px(0.),
        hint: None,
    }
}

#[test]
fn repeated_placement_and_hits_follow_run_order_after_replacement() {
    let regular = line(1025., |i| (i, i as f32));
    let unordered = line(90., |i| match i {
        255 => (20, 40.),
        256 => (900, 60.),
        257 => (900, 10.),
        512 => (30, 40.),
        1024 => (1000, 80.),
        _ => (0, 200.),
    });
    let layout = layout(vec![regular, unordered]);
    let cache = &layout.rows.glyphs.0;
    let start = LEN + 2;
    let x = |local: f32| px(local - 40.);
    for _ in 0..2 {
        assert_eq!(layout.position(start + 899).x, x(60.));
        assert!(cache.borrow().groups.is_none());
    }
    assert_eq!(layout.position(start + 900).x, x(60.));
    {
        let entry = cache.borrow();
        let groups = entry
            .groups
            .as_ref()
            .expect("repeated placement builds groups");
        assert_eq!(entry.row, 1);
        assert_eq!(groups.len(), 5);
        assert_eq!((groups[1].run, groups[1].first), (2, 156));
    }
    let rect = layout
        .rects(start + 901..start + LEN)
        .next()
        .expect("last group to width");
    assert_eq!((rect.left(), rect.right()), (x(80.), x(90.)));
    for (local, byte) in [(40., 20), (50., 20), (85., 1000), (86., LEN), (10., 900)] {
        assert_eq!(layout.closest(1, x(local)), start + byte);
    }
    assert_eq!(layout.closest(0, x(512.)), 512);
    assert_eq!(cache.borrow().row, 0);
    assert_eq!(layout.position(900).x, x(900.));
    assert_eq!(layout.closest(1, x(80.)), start + 1000);
    assert_eq!(cache.borrow().row, 1);
}

#[test]
fn early_columns_leave_the_cached_row_alone() {
    let layout = layout(vec![
        line(1025., |i| (i, i as f32)),
        line(1025., |i| (i, (i % 2) as f32)),
    ]);
    // At local x zero every group overlaps, including the one-glyph tail.
    let start = LEN + 2;
    assert_eq!(layout.closest(1, px(-40.)), start);
    for _ in 0..4 {
        assert_eq!(layout.position(1).x, px(-39.));
    }
    let entry = layout.rows.glyphs.0.borrow();
    assert_eq!(entry.row, 1);
    assert!(entry.groups.is_some());
}

#[test]
fn early_columns_scale_with_line_length_and_one_outlier_does_not_force_filtering() {
    let mut long = line(4096., |i| (i * 4, (i % 256) as f32));
    long.len = LEN * 4;
    let cache = super::Cache::default();
    for column in [255, 256, 257, 1024] {
        assert_eq!(
            cache.x_for_index(0, &long, column),
            long.x_for_index(column)
        );
    }
    assert!(cache.0.borrow().groups.is_none());
    let groups = super::build(&long);
    // The final one-glyph group is the only one outside this point.
    assert!(!super::worth_filtering(&groups, px(1.)));
    assert!(super::worth_filtering(&groups, px(300.)));
}

#[test]
fn first_group_wins_rounded_and_infinite_distance_ties() {
    let rounded = line(2., |i| (i, if i < 256 { 0. } else { 1. }));
    let overflow = line(-f32::MAX, |i| (i, -f32::MAX));
    let mut layout = layout(vec![rounded, overflow]);
    layout.offset.x = layout.bounds.left();
    assert_eq!(layout.closest(0, px(67_108_864.)), 0);
    assert_eq!(layout.closest(0, px(1.5)), 256);
    assert_eq!(layout.closest(1, px(f32::MAX)), LEN + 2);
    let entry = layout.rows.glyphs.0.borrow();
    assert_eq!(entry.groups.as_ref().expect("finite stops").len(), 5);
}

#[test]
fn nonfinite_origin_in_last_group_discards_the_whole_index() {
    let layout = layout(vec![line(1025., |i| {
        (i, if i == 1024 { f32::INFINITY } else { i as f32 })
    })]);
    assert_eq!(layout.closest(0, px(10.)), 50);
    let entry = layout.rows.glyphs.0.borrow();
    assert!(entry.groups.as_ref().expect("remember fallback").is_empty());
}

fn find_layout(text: &str, line: LineLayout) -> Layout {
    let source = source_rows(text).next().expect("single row");
    let row = Row {
        source,
        line: Arc::new(line),
    };
    let mut layout = layout(Vec::new());
    layout.rows = Rc::new(RowMetrics::from_kept(std::iter::once(blocks::Kept::new(
        row, text,
    ))));
    layout.offset = layout.bounds.origin;
    layout
}

#[test]
fn dense_find_merges_the_visible_slice_and_retains_absolute_bytes() {
    use crate::caret::visual::tests::mono;
    let len = 128 * 1024;
    let mut layout = find_layout(&"x".repeat(len), mono(len));
    let first = len - 12;
    let origin = 8. * first as f32;
    layout.offset.x += px(origin);
    let hits: Vec<_> = (0..len).map(|i| i..i + 1).collect();
    let rows = caret::Rows::new(&layout, Point::default());
    let found = super::matches(&rows, 0, &hits, &hits[first + 1], px(1.)..px(23.));
    assert_eq!(found.background, [px(0.)..px(24.)]);
    assert_eq!(found.current, [(first + 1, px(8.)..px(16.))]);
}

#[test]
fn mixed_direction_find_keeps_disjoint_ink_and_requires_an_exact_selection() {
    use crate::caret::visual::tests::shape;
    let line = shape(6, 40., &[&[(0, 0.), (3, 10.), (1, 20.), (5, 30.)]]);
    let layout = find_layout("aאבb", line);
    let rows = caret::Rows::new(&layout, Point::default());
    let hits = [0..3, 5..6];
    let found = super::matches(&rows, 0, &hits, &(0..1), px(0.)..px(40.));
    assert_eq!(found.background, [px(0.)..px(10.), px(20.)..px(40.)]);
    assert!(found.current.is_empty());
}

#[test]
fn finding_only_a_combining_mark_covers_its_measured_letter() {
    use crate::caret::visual::tests::shape;
    let line = shape(4, 21., &[&[(0, 0.), (1, 4.), (3, 10.5)]]);
    let layout = find_layout("e\u{301}x", line);
    let rows = caret::Rows::new(&layout, Point::default());
    let hits = [1..3, 3..4];
    let found = super::matches(&rows, 0, &hits, &hits[0], px(0.)..px(10.));
    assert_eq!(found.background, [px(0.)..px(10.5)]);
    assert_eq!(found.current, [(0, px(0.)..px(10.5))]);
}

#[test]
fn coincident_zero_width_space_does_not_borrow_the_next_underline() {
    use crate::caret::visual::tests::shape;
    let line = shape(5, 16., &[&[(0, 0.), (1, 8.), (4, 8.)]]);
    let layout = find_layout("a\u{200b}x", line);
    let rows = caret::Rows::new(&layout, Point::default());
    let selected = 4..5;
    let found = super::matches(
        &rows,
        0,
        std::slice::from_ref(&selected),
        &selected,
        px(0.)..px(16.),
    );
    // Only byte 4 may supply a shift, even when byte 1 moves differently.
    assert_eq!(found.current, [(4, px(8.)..px(16.))]);
    assert_eq!(found.background, [px(8.)..px(16.)]);
}

#[test]
fn find_drops_empty_retired_marked_and_superseded_source_results() {
    use pell_views::presentation::find::Mode;
    let mut p = Presenter::untitled();
    let empty = p.source_capture().expect("source");
    let mut find = Find::open("x").expect("query");
    let scan = |p: &Presenter, find: &mut Find| {
        p.find_request(find, Mode::Query)
            .expect("request")
            .run(|| false)
            .expect("scan")
            .expect("reply")
    };
    let none = scan(&p, &mut find);
    assert!(find_ranges(&p, &empty, &find, &none).is_none());
    p.insert_source(&empty, None, "x").expect("insert");
    let input = p.source_capture().expect("inserted");
    let reply = scan(&p, &mut find);
    assert!(find_ranges(&p, &input, &find, &reply).is_some());
    p.select_source_utf16(&input, 0..1).expect("select");
    let selected = p.source_capture().expect("selected");
    assert!(find_ranges(&p, &input, &find, &reply).is_none());
    assert!(find_ranges(&p, &selected, &find, &reply).is_some());
    p.mark_source(&selected, None, "y", None).expect("preedit");
    let marked = p.source_capture().expect("marked");
    assert!(find_ranges(&p, &marked, &find, &reply).is_none());
    p.cancel_source(&marked).expect("cancel");
    let live = p.source_capture().expect("restored");
    find.dismiss();
    assert!(find_ranges(&p, &live, &find, &reply).is_none());
}
