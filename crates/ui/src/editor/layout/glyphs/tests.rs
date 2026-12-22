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
