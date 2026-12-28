use pell_design::table::{Columns, GUTTER, Hit, Scroll, Viewport};

const VIEW: Viewport = Viewport {
    row_numbers: true,
    width: 370.,
    height: 337.,
    records: 100,
    compact: false,
    header: false,
    pins: 3,
};

#[test]
fn pin_only_whole_columns_and_leave_one_scrolling() {
    let columns = Columns::new(&[100.; 4], 1.).expect("widths");
    for (width, pins) in [(800., 3), (370., 2), (369., 1), (269., 0), (40., 0)] {
        let grid = columns.layout(Viewport { width, ..VIEW }, Scroll::default());
        assert_eq!(grid.max_pins(), pins);
        assert_eq!(grid.columns()[0], 0..pins);
        assert_eq!(grid.fade(), None);
        if width < GUTTER {
            assert!(grid.columns()[1].is_empty());
            assert_eq!(grid.hit(39., 41.), Some(Hit::Grip(0)));
            assert_eq!(grid.hit(40., 41.), None);
        }
    }
}

#[test]
fn scrolled_content_clips_at_the_same_boundary_in_strip_and_body() {
    let columns = Columns::new(&[100.; 8], 1.).expect("widths");
    let grid = columns.layout(
        VIEW,
        Scroll {
            x: 230.,
            ..Scroll::default()
        },
    );
    assert_eq!(grid.columns(), [0..2, 4..6]);
    assert_eq!(grid.column(1), Some(160.0..260.));
    assert_eq!(grid.column(3), None);
    assert_eq!(grid.column(4), Some(230.0..330.));
    assert_eq!(grid.fade(), Some(260.0..274.));
    for (x, column) in [(259., 1), (260., 4), (330., 5)] {
        assert_eq!(grid.hit(x, 40.), Some(Hit::Number(column)));
        assert_eq!(grid.hit(x, 41.), Some(Hit::Cell { row: 0, column }));
    }
    assert_eq!(grid.hit(370., 41.), None);
    let narrow = columns.layout(
        Viewport {
            width: 180.,
            ..VIEW
        },
        grid.scroll(),
    );
    assert_eq!(narrow.fade(), Some(60.0..74.));
    assert_eq!(narrow.hit(60., 17.), Some(Hit::Number(2)));
}

#[test]
fn compact_header_replaces_numbers_and_never_becomes_a_grip_or_drop_target() {
    let columns = Columns::new(&[80.], 1.25).expect("widths");
    let view = Viewport {
        header: true,
        compact: true,
        ..VIEW
    };
    let grid = columns.layout(view, Scroll::default());
    assert_eq!(grid.body_top(), 47.);
    assert_eq!(grid.row(0), Some(17.0..47.));
    assert_eq!(grid.row(1), Some(47.0..77.));
    assert_eq!(grid.hit(60., 46.), Some(Hit::Cell { row: 0, column: 0 }));
    assert_eq!(grid.hit(59., 46.), None);
    assert_eq!(grid.hit(59., 47.), Some(Hit::Grip(1)));
    assert_eq!(grid.hit(160., 47.), None);
    assert_eq!(grid.hover(47.), Some(1));
    assert_eq!(grid.destination(-20., 10.), Some(1));
    assert_eq!(grid.destination(71., 10.), Some(1));
    assert_eq!(grid.destination(72., 10.), Some(2));
    assert_eq!(grid.destination(500., 10.), Some(6));
    let only = columns.layout(Viewport { records: 1, ..view }, Scroll::default());
    assert!(only.rows().is_empty());
    assert_eq!(only.destination(67., 5.), None);
    assert_eq!(only.hover(31.), None);
}

#[test]
fn distant_rows_and_columns_round_trip_without_absolute_pixel_rounding() {
    let columns = Columns::new(&[80.25; 4096], 1.1).expect("widths");
    let view = Viewport {
        records: 1_000_100,
        pins: 1,
        header: true,
        ..VIEW
    };
    let grid = columns.layout(
        view,
        Scroll {
            record: 999_999,
            offset: 0.75,
            x: 353_000.5,
        },
    );
    assert_eq!(grid.rows(), 999_999..1_000_008);
    assert_eq!(
        grid.row(999_999).expect("first").start,
        grid.body_top() - 0.75
    );
    assert!(grid.columns()[1].contains(&4000));
    for row in grid.rows() {
        let y = grid
            .row(row)
            .expect("visible row")
            .start
            .max(grid.body_top());
        assert_eq!(grid.hover(y), Some(row));
        for column in grid.columns().into_iter().flatten() {
            let left = grid.column(column).expect("visible column").start;
            let x = if column == 0 {
                left
            } else {
                left.max(grid.boundary())
            };
            assert_eq!(grid.hit(x, y), Some(Hit::Cell { row, column }));
        }
    }
    assert_eq!(grid.destination(grid.body_top() + 40., 5.), Some(1_000_000));
}

#[test]
fn partial_last_row_and_empty_viewports_have_no_phantom_targets() {
    let columns = Columns::new(&[80.], 1.).expect("widths");
    let scroll = Scroll {
        record: usize::MAX,
        offset: 1.,
        x: 999.,
    };
    let grid = columns.layout(VIEW, scroll);
    assert_eq!(grid.rows(), 93..100);
    assert_eq!(grid.row(99), Some(205.0..237.));
    assert_eq!(grid.hover(237.), None);
    assert_eq!(grid.destination(300., 2.), Some(99));
    assert_eq!(grid.scroll().x, 0.);
    let empty = columns.layout(
        Viewport {
            records: 0,
            header: true,
            ..VIEW
        },
        scroll,
    );
    assert_eq!(empty.row(0), None);
    assert_eq!(empty.hit(60., 41.), None);
    let short = columns.layout(
        Viewport {
            height: 41.,
            ..VIEW
        },
        scroll,
    );
    assert!(short.rows().is_empty());
    assert_eq!(short.hit(60., 41.), None);
    assert!(Columns::new(&[f32::NAN], 1.).is_none());
    assert!(Columns::new(&[50.], 0.).is_none());
}

#[test]
fn zoomed_scroll_counts_a_rounded_row_boundary_once() {
    let columns = Columns::new(&[100.; 2], 1.1).expect("widths");
    let grid = columns.layout(
        VIEW,
        Scroll {
            offset: 176.,
            ..Scroll::default()
        },
    );
    assert_eq!(grid.scroll().record, 5);
    assert_eq!(grid.scroll().offset, 0.);
    assert_eq!(grid.row(5), Some(41.0..76.2));
    assert_eq!(grid.hit(0., 41.), Some(Hit::Grip(5)));
    assert_eq!(
        grid.hit(GUTTER, 76.2),
        Some(Hit::Cell { row: 6, column: 0 })
    );
    assert_eq!(grid.destination(51., 10.), Some(5));
    assert_eq!(grid.destination(86.2, 10.), Some(6));
    for offset in [175.99, 176.01] {
        let grid = columns.layout(
            VIEW,
            Scroll {
                offset,
                ..Scroll::default()
            },
        );
        assert!((0.0..35.2).contains(&grid.scroll().offset));
        assert_eq!(grid.hover(41.), Some(if offset < 176. { 4 } else { 5 }));
        assert_eq!(columns.layout(VIEW, grid.scroll()).scroll(), grid.scroll());
    }
}

#[test]
fn zoomed_pin_limit_uses_the_placed_boundary() {
    let columns = Columns::new(&[100.; 2], 1.1).expect("widths");
    let view = Viewport {
        width: 280.,
        ..VIEW
    };
    let grid = columns.layout(view, Scroll::default());
    assert_eq!(grid.max_pins(), 1);
    assert_eq!(grid.columns(), [0..1, 1..2]);
    assert_eq!(view.width - grid.boundary(), 110.);
    assert_eq!(grid.hit(170., 17.), Some(Hit::Number(1)));
    let narrow = columns.layout(
        Viewport {
            width: 279.99,
            ..view
        },
        Scroll::default(),
    );
    assert_eq!(narrow.max_pins(), 0);
}

#[test]
fn hidden_numbers_release_width_for_scrolling_beside_pins() {
    let columns = Columns::new(&[100.; 6], 1.).expect("valid table geometry");
    let scroll = Scroll {
        x: 1000.,
        ..Scroll::default()
    };
    let shown = columns.layout(VIEW, scroll);
    let hidden = columns.layout(
        Viewport {
            row_numbers: false,
            ..VIEW
        },
        scroll,
    );
    assert_eq!(hidden.gutter(), 0.0..36.);
    assert_eq!(hidden.grip_start(), 20.);
    assert_eq!(hidden.hit(28., 45.), Some(Hit::Grip(0)));
    assert_eq!(shown.boundary() - hidden.boundary(), 24.);
    assert_eq!(shown.scroll().x - hidden.scroll().x, 24.);
}
