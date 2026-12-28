use pell_design::table::{Automatic, Bounds, Cell, Hit, Movement, RowDrag, Scroll, Viewport};
use std::time::Duration;

const VIEW: Viewport = Viewport {
    row_numbers: true,
    width: 1200.,
    height: 900.,
    records: 10,
    compact: false,
    header: false,
    pins: 2,
};
const OPEN: Bounds = Bounds {
    left: 100.,
    right: 1100.,
    top: 50.,
    bottom: 850.,
};
const SCROLLED: Scroll = Scroll {
    record: 80,
    offset: 12.,
    x: 700.,
};

#[test]
fn wide_pane_centers_proportional_columns_and_limits_zoom() {
    let table = Automatic::new(&[100., 200., 100.], Some(10)).expect("widths");
    let grid = table.layout(VIEW, SCROLLED, OPEN, 1.25);
    assert!(grid.is_fitted());
    assert_eq!(grid.zoom(), 1.5);
    // The 150-point inset rounds from 187.5 to 188 device pixels.
    assert_eq!(grid.gutter(), 220.4..310.4);
    assert_eq!(grid.column(0), Some(310.4..470.4));
    assert_eq!(grid.column(1), Some(470.4..790.4));
    assert_eq!(grid.column(2), Some(790.4..950.4));
    assert_eq!(grid.boundary(), 790.4);
    assert_eq!(grid.heading(), 164.4..200.4);
    assert_eq!(grid.row(0), Some(200.4..248.4));
    assert_eq!(grid.scroll(), Scroll::default());
    assert_eq!(grid.fade(), None);
    assert_eq!(grid.hit(790.4, 180.), Some(Hit::Number(2)));
    assert_eq!(grid.hit(790.4, 160.), None);
    assert_eq!(grid.hit(219., 210.), None);
    assert_eq!(grid.hit(950.4, 210.), None);
}

#[test]
fn narrow_pane_clips_the_outer_grip_without_shifting_the_table() {
    let table = Automatic::new(&[100., 100.], Some(10)).expect("widths");
    for left in [0., 100.] {
        let pane = Bounds {
            left,
            right: left + 410.,
            ..OPEN
        };
        let grid = table.layout(VIEW, SCROLLED, pane, 1.);
        assert_eq!(grid.zoom(), 1.5);
        // The visible gutter spans 60 points after the 20-point margin.
        assert_eq!(grid.gutter(), left..left + 80.);
        assert_eq!(grid.column(0), Some(left + 80.0..left + 230.));
        assert_eq!(grid.column(1), Some(left + 230.0..pane.right - 30.));
        let y = grid.body_top();
        assert_eq!(grid.hit(left - 1., y), None);
        assert_eq!(grid.hit(left, y), Some(Hit::Grip(0)));
        assert_eq!(grid.hit(left + 79., y), Some(Hit::Grip(0)));
        assert_eq!(
            grid.hit(left + 80., y),
            Some(Hit::Cell { row: 0, column: 0 })
        );
        assert_eq!(grid.hit(pane.right - 30., y), None);
    }
}

#[test]
fn narrow_pane_crosses_minimum_and_restores_full_viewport() {
    let table = Automatic::new(&[100., 200., 60.], Some(10)).expect("widths");
    let narrow = Bounds {
        right: 500.,
        ..OPEN
    };
    let grid = table.layout(VIEW, SCROLLED, narrow, 1.25);
    assert_eq!(grid.zoom(), 0.9);
    assert_eq!(grid.row_height(), 28.8);
    assert_eq!(grid.heading().start, grid.body_top() - 22.);
    assert_eq!(grid.columns(), [0..2, 2..3]);
    let regular = table.layout(
        VIEW,
        SCROLLED,
        Bounds {
            right: 499.,
            ..narrow
        },
        1.25,
    );
    assert!(!regular.is_fitted());
    assert_eq!(regular.zoom(), 1.);
    assert_eq!(regular.gutter(), 0.0..60.);
    assert_eq!(regular.column(0), Some(60.0..160.));
    assert_eq!(regular.heading(), 17.0..41.);
}

#[test]
fn height_drives_fractional_fit_across_header_and_filter_changes() {
    let table = Automatic::new(&[60., 120.], Some(15)).expect("widths");
    let pane = Bounds {
        bottom: 750.,
        ..OPEN
    };
    for scale in [1., 1.25, 1.5, 2.] {
        let grid = table.layout(
            Viewport {
                records: 15,
                ..VIEW
            },
            SCROLLED,
            pane,
            scale,
        );
        let filtered = table.layout(
            Viewport {
                header: true,
                ..VIEW
            },
            SCROLLED,
            pane,
            scale,
        );
        assert_eq!(grid.zoom(), 532. / 480.);
        assert_eq!(filtered.zoom(), grid.zoom());
        assert_eq!(
            filtered.row_height(),
            (32. * grid.zoom() * scale).round() / scale
        );
        assert_eq!(filtered.column(1), grid.column(1));
        assert_eq!(filtered.heading(), grid.row(0).expect("first"));
        assert_eq!(filtered.rows(), 1..10);
        assert_eq!(filtered.row(10), None);
        let x = filtered.boundary();
        for row in 0..10 {
            let span = filtered.row(row).expect("visible");
            assert_eq!(Some(span.clone()), grid.row(row));
            assert_eq!(
                filtered.hit(x, span.start),
                Some(Hit::Cell { row, column: 1 })
            );
        }
        let empty = table.layout(Viewport { records: 0, ..VIEW }, SCROLLED, pane, scale);
        assert_eq!(empty.heading(), grid.heading());
        assert!(empty.rows().is_empty());
        assert_eq!(empty.hover(grid.body_top()), None);
    }
}

#[test]
fn compact_preserves_scale_or_rescues_a_tall_table_at_minimum() {
    let table = Automatic::new(&[100.], Some(10)).expect("widths");
    let compact = Viewport {
        compact: true,
        ..VIEW
    };
    let grid = table.layout(compact, SCROLLED, OPEN, 1.);
    assert_eq!(grid.zoom(), 1.5);
    assert_eq!(grid.row_height(), 36.);
    let short = Bounds {
        bottom: 350.,
        ..OPEN
    };
    assert!(!table.layout(VIEW, SCROLLED, short, 1.).is_fitted());
    let saved = table.layout(compact, SCROLLED, short, 1.25);
    assert_eq!(saved.zoom(), 0.9);
    assert_eq!(saved.row_height(), 21.6);
    assert!(
        !table
            .layout(
                compact,
                SCROLLED,
                Bounds {
                    bottom: 330.,
                    ..OPEN
                },
                1.
            )
            .is_fitted()
    );
}

#[test]
fn incomplete_or_large_tables_scroll_even_after_filtering() {
    for count in [None, Some(usize::MAX)] {
        let table = Automatic::new(&[300., 100.], count).expect("widths");
        let grid = table.layout(VIEW, Scroll::default(), OPEN, 2.);
        assert!(!grid.is_fitted());
        assert_eq!(grid.column(0), Some(60.0..308.));
    }
    let table = Automatic::new(&[500.; 6], Some(10)).expect("widths");
    let grid = table.layout(
        Viewport {
            width: 400.,
            height: 240.,
            ..VIEW
        },
        SCROLLED,
        Bounds {
            left: 0.,
            right: 400.,
            top: 50.,
            bottom: 200.,
        },
        1.,
    );
    assert!(!grid.is_fitted());
    assert!(grid.scroll().x > 0.);
    assert!(grid.scroll().record > 0);
    assert!(Automatic::new(&[f32::INFINITY], Some(10)).is_none());
}

#[test]
fn grip_drag_and_keyboard_share_fitted_slots_without_edge_scroll() {
    let table = Automatic::new(&[120., 60., 90.], Some(10)).expect("widths");
    let view = Viewport {
        header: true,
        ..VIEW
    };
    let grid = table.layout(view, SCROLLED, OPEN, 1.25);
    let home = Scroll {
        record: 1,
        ..Scroll::default()
    };
    let first = Cell { row: 1, column: 0 };
    let last = Cell { row: 9, column: 2 };
    assert_eq!(grid.navigate(first, Movement::LastCell), Some((last, home)));
    assert_eq!(
        grid.navigate(last, Movement::PageUp),
        Some((Cell { column: 2, ..first }, home))
    );
    let x = grid.gutter().start;
    assert_eq!(grid.hit(x, grid.heading().start), None);
    let mut drag = RowDrag::default();
    let y = grid.row(3).expect("source").start + 8.;
    assert_eq!(drag.press(&grid, x, y, true, |_| true), Some(3));
    for (pointer, to) in [(0., 1), (900., 9)] {
        let preview = drag
            .update(&grid, pointer, true, Duration::from_secs(30), |_| true)
            .expect("lift");
        assert_eq!(preview.scroll, home);
        assert_eq!(preview.movement.to, to);
        if to == 9 {
            assert_eq!(preview.top, grid.row(to).expect("target").start);
        }
    }
    assert_eq!(
        drag.release(&grid, 900., true, |_| true).expect("drop").to,
        9
    );
}

#[test]
fn refining_fit_does_not_change_scrolling_or_force_a_fit() {
    let mut table = Automatic::new(&[100., 100.], Some(10)).expect("sample");
    assert!(table.may_fit(VIEW, OPEN, 1.));
    assert!(table.refine_fit(&[f32::NAN, 100.]).is_none());
    assert!(table.refine_fit(&[100.]).is_none());
    table.refine_fit(&[1200., 100.]).expect("refined");
    let layout = table.layout(VIEW, Scroll::default(), OPEN, 1.);
    assert!(!layout.is_fitted());
    assert_eq!(layout.column(0), Some(60.0..160.0));
}

#[test]
fn resizing_keeps_fitted_columns_and_scroll_until_release() {
    let mut table = Automatic::new(&[100., 200., 100.], Some(10)).expect("valid widths");
    let view = Viewport { pins: 1, ..VIEW };
    let layout = |t: &Automatic, x| {
        let grid = t.layout(
            view,
            Scroll {
                x,
                ..Scroll::default()
            },
            OPEN,
            1.25,
        );
        (
            grid.gutter(),
            grid.zoom(),
            grid.heading(),
            grid.column(0),
            grid.scroll().x,
        )
    };
    let before = layout(&table, 0.);
    table.settle(view, OPEN, 1.25, &[None, Some(800.)], None, true);
    assert_eq!(layout(&table, 0.), before);
    let grid = table.layout(view, SCROLLED, OPEN, 1.25);
    let x = grid.scroll().x;
    assert!(x > 0.);
    let span = grid.column(2).expect("visible column");
    assert_eq!(
        grid.hit(span.start, grid.body_top()),
        Some(Hit::Cell { row: 0, column: 2 })
    );
    let back = grid.reveal(Cell { row: 0, column: 1 }).expect("valid cell");
    assert_eq!(back.x, 0.);
    table.settle(view, OPEN, 1.25, &[None, Some(40.)], None, true);
    assert_eq!(layout(&table, 700.).4, x);
    table.settle(view, OPEN, 1.25, &[None, Some(40.)], None, false);
    assert_eq!(layout(&table, x), before);
}

#[test]
fn structural_overflow_preserves_zoom_and_reveals_new_columns() {
    let mut old = Automatic::new(&[100., 100.], Some(10)).expect("valid widths");
    old.settle(VIEW, OPEN, 2., &[], None, false);
    let mut new = Automatic::new(&[100.; 12], Some(10)).expect("valid widths");
    new.settle(VIEW, OPEN, 2., &[], Some(&old), false);
    let original = old.layout(VIEW, Scroll::default(), OPEN, 2.);
    let grid = new.layout(VIEW, Scroll::default(), OPEN, 2.);
    assert_eq!(grid.gutter(), original.gutter());
    assert_eq!(grid.column(0), original.column(0));
    assert_eq!(grid.zoom(), original.zoom());
    let end = grid
        .reveal(Cell { row: 9, column: 11 })
        .expect("valid cell");
    assert!(end.x > 0.);
    let last = new.layout(VIEW, end, OPEN, 2.);
    assert_eq!(
        last.column(11).expect("wide target").start,
        last.boundary() + 16.
    );
    let one = Viewport { pins: 1, ..VIEW };
    let grid = new.layout(one, Scroll::default(), OPEN, 2.);
    let scroll = grid
        .reveal(Cell { row: 9, column: 11 })
        .expect("last column");
    let full = new.layout(one, scroll, OPEN, 2.);
    assert!(full.column(11).expect("visible target").end <= VIEW.width);
    assert_eq!(last.heading(), original.heading());
}

#[test]
fn pin_limits_use_the_zoomed_prefix_and_scrolling_keeps_the_insert_band() {
    for scale in [1., 1.25, 1.5, 2.] {
        let mut table = Automatic::new(&[101., 157., 102.], Some(10)).expect("valid widths");
        let grid = table.layout(VIEW, Scroll::default(), OPEN, scale);
        let (_, content, limit) = table.column_size(&grid, 1).expect("valid widths");
        assert_eq!(content, 157.);
        assert!(limit < 800.);
        table.settle(VIEW, OPEN, scale, &[None, Some(limit)], None, false);
        let grid = table.layout(VIEW, SCROLLED, OPEN, scale);
        assert_eq!(grid.columns()[0], 0..2);
        assert!(VIEW.width - grid.boundary() >= 110.);
    }
    let table = Automatic::new(&[500.; 8], None).expect("valid widths");
    for header in [true, false] {
        let grid = table.layout(
            Viewport {
                header,
                records: 100,
                ..VIEW
            },
            SCROLLED,
            OPEN,
            1.,
        );
        assert!(grid.scroll().record > 1);
        assert_eq!(grid.heading().start, 17.);
        assert_eq!(grid.hit(70., 16.), None);
        assert_eq!(grid.gutter(), 0.0..60.);
        assert_eq!(table.column_size(&grid, 3), Some((248., 500., 800.)));
    }
}

#[test]
fn scrolling_leaves_space_for_the_last_column_edge() {
    let table = Automatic::new(&[150.; 4], None).expect("columns");
    let view = Viewport {
        width: 360.,
        pins: 0,
        ..VIEW
    };
    let pane = Bounds {
        left: 0.,
        right: view.width,
        ..OPEN
    };
    let grid = table.layout(view, SCROLLED, pane, 1.);
    assert_eq!(grid.column(3).expect("last column").end, view.width - 20.);
}

#[test]
fn hiding_numbers_reflows_a_settled_table_and_restores_it() {
    let mut table = Automatic::new(&[100., 200., 100.], Some(10)).expect("valid table geometry");
    for row_numbers in [true, false, true] {
        let view = Viewport {
            row_numbers,
            ..VIEW
        };
        table.settle(view, OPEN, 1., &[], None, false);
        let grid = table.layout(view, SCROLLED, OPEN, 1.);
        assert!(grid.is_fitted());
        let first = if row_numbers { 310. } else { 274. };
        assert_eq!(grid.gutter(), 220.0..first);
        assert_eq!(grid.column(0).expect("valid table geometry").start, first);
        assert_eq!(grid.hit(first - 5., 215.), Some(Hit::Grip(0)));
        assert_eq!(
            grid.boundary(),
            grid.column(2).expect("valid table geometry").start
        );
    }
}
