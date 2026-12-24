use pell_design::table::{Columns, GUTTER, Hit, Scroll, Viewport};

const VIEW: Viewport = Viewport {
    width: 364.,
    height: 320.,
    records: 100,
    compact: false,
    header: false,
    pins: 3,
};

#[test]
fn pin_only_whole_columns_and_leave_one_scrolling() {
    let columns = Columns::new(&[100.; 4], 1.).expect("widths");
    for (width, pins) in [(800., 3), (364., 2), (363., 1), (263., 0), (40., 0)] {
        let grid = columns.layout(Viewport { width, ..VIEW }, Scroll::default());
        assert_eq!(grid.max_pins(), pins);
        assert_eq!(grid.columns()[0], 0..pins);
        assert_eq!(grid.fade(), None);
        if width < GUTTER {
            assert!(grid.columns()[1].is_empty());
            assert_eq!(grid.hit(39., 24.), Some(Hit::Grip(0)));
            assert_eq!(grid.hit(40., 24.), None);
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
    assert_eq!(grid.column(1), Some(154.0..254.));
    assert_eq!(grid.column(3), None);
    assert_eq!(grid.column(4), Some(224.0..324.));
    assert_eq!(grid.fade(), Some(254.0..268.));
    for (x, column) in [(253., 1), (254., 4), (324., 5)] {
        assert_eq!(grid.hit(x, 23.), Some(Hit::Number(column)));
        assert_eq!(grid.hit(x, 24.), Some(Hit::Cell { row: 0, column }));
    }
    assert_eq!(grid.hit(364., 24.), None);
    let narrow = columns.layout(
        Viewport {
            width: 180.,
            ..VIEW
        },
        grid.scroll(),
    );
    assert_eq!(narrow.fade(), Some(54.0..68.));
    assert_eq!(narrow.hit(54., 0.), Some(Hit::Number(2)));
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
    assert_eq!(grid.body_top(), 30.);
    assert_eq!(grid.row(0), Some(0.0..30.));
    assert_eq!(grid.row(1), Some(30.0..60.));
    assert_eq!(grid.hit(54., 29.), Some(Hit::Cell { row: 0, column: 0 }));
    assert_eq!(grid.hit(53., 29.), None);
    assert_eq!(grid.hit(53., 30.), Some(Hit::Grip(1)));
    assert_eq!(grid.hit(154., 30.), None);
    assert_eq!(grid.hover(30.), Some(1));
    assert_eq!(grid.destination(-20., 10.), Some(1));
    assert_eq!(grid.destination(54., 10.), Some(1));
    assert_eq!(grid.destination(55., 10.), Some(2));
    assert_eq!(grid.destination(500., 10.), Some(6));
    let only = columns.layout(Viewport { records: 1, ..view }, Scroll::default());
    assert!(only.rows().is_empty());
    assert_eq!(only.destination(50., 5.), None);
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
    assert_eq!(grid.row(99), Some(188.0..220.));
    assert_eq!(grid.hover(220.), None);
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
    assert_eq!(empty.hit(54., 24.), None);
    let short = columns.layout(
        Viewport {
            height: 24.,
            ..VIEW
        },
        scroll,
    );
    assert!(short.rows().is_empty());
    assert_eq!(short.hit(54., 24.), None);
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
    assert_eq!(grid.row(5), Some(24.0..59.2));
    assert_eq!(grid.hit(0., 24.), Some(Hit::Grip(5)));
    assert_eq!(
        grid.hit(GUTTER, 59.2),
        Some(Hit::Cell { row: 6, column: 0 })
    );
    assert_eq!(grid.destination(34., 10.), Some(5));
    assert_eq!(grid.destination(69.2, 10.), Some(6));
    for offset in [175.99, 176.01] {
        let grid = columns.layout(
            VIEW,
            Scroll {
                offset,
                ..Scroll::default()
            },
        );
        assert!((0.0..35.2).contains(&grid.scroll().offset));
        assert_eq!(grid.hover(24.), Some(if offset < 176. { 4 } else { 5 }));
        assert_eq!(columns.layout(VIEW, grid.scroll()).scroll(), grid.scroll());
    }
}

#[test]
fn zoomed_pin_limit_uses_the_placed_boundary() {
    let columns = Columns::new(&[100.; 2], 1.1).expect("widths");
    let view = Viewport {
        width: 274.,
        ..VIEW
    };
    let grid = columns.layout(view, Scroll::default());
    assert_eq!(grid.max_pins(), 1);
    assert_eq!(grid.columns(), [0..1, 1..2]);
    assert_eq!(view.width - grid.boundary(), 110.);
    assert_eq!(grid.hit(164., 0.), Some(Hit::Number(1)));
    let narrow = columns.layout(
        Viewport {
            width: 273.99,
            ..view
        },
        Scroll::default(),
    );
    assert_eq!(narrow.max_pins(), 0);
}
