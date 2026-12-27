use pell_design::table::{Cell, Columns, Hit, Movement, Scroll, Viewport};

const VIEW: Viewport = Viewport {
    row_numbers: true,
    width: 420.,
    height: 341.,
    records: 100,
    compact: false,
    header: true,
    pins: 1,
};

fn cell(row: usize, column: usize) -> Cell {
    Cell { row, column }
}

#[test]
fn moves_use_only_projected_positions_including_the_header() {
    use Movement::*;
    let columns = Columns::new(&[80.; 4], 1.).expect("columns");
    let view = Viewport { records: 3, ..VIEW };
    let grid = columns.layout(view, Scroll::default());
    for (movement, target) in [
        (Left, cell(1, 0)),
        (Right, cell(1, 2)),
        (Up, cell(0, 1)),
        (Down, cell(2, 1)),
        (FirstRow, cell(0, 1)),
        (LastRow, cell(2, 1)),
        (FirstColumn, cell(1, 0)),
        (LastColumn, cell(1, 3)),
        (FirstCell, cell(0, 0)),
        (LastCell, cell(2, 3)),
        (PageUp, cell(0, 1)),
        (PageDown, cell(2, 1)),
    ] {
        assert_eq!(
            grid.navigate(cell(1, 1), movement),
            Some((target, grid.scroll()))
        );
    }
    assert_eq!(grid.navigate(cell(3, 0), Up), None);
    assert_eq!(grid.reveal(cell(0, 4)), None);
    let only = columns.layout(Viewport { records: 1, ..view }, Scroll::default());
    for movement in [Up, Down, PageUp, PageDown, Left] {
        assert_eq!(
            only.navigate(cell(0, 0), movement),
            Some((cell(0, 0), only.scroll()))
        );
    }
    let empty = columns.layout(Viewport { records: 0, ..view }, Scroll::default());
    assert_eq!(empty.navigate(cell(0, 0), LastCell), None);
    assert_eq!(empty.reveal(cell(0, 0)), None);
    let none = Columns::new(&[], 1.).expect("empty");
    assert_eq!(
        none.layout(view, Scroll::default())
            .navigate(cell(0, 0), Right),
        None
    );
}

#[test]
fn pages_overlap_one_whole_row_above_the_toolbar() {
    let columns = Columns::new(&[80.], 1.25).expect("columns");
    for (compact, height, step) in [(true, 327., 5), (false, 327., 3), (true, 167., 1)] {
        let view = Viewport {
            compact,
            height,
            ..VIEW
        };
        let grid = columns.layout(view, Scroll::default());
        let (target, scroll) = grid.navigate(cell(1, 0), Movement::PageDown).expect("page");
        assert_eq!(target, cell(1 + step, 0));
        if height == 327. {
            assert_eq!(scroll, grid.scroll());
        } else {
            assert_eq!(scroll.record, 2);
        }
        let next = columns.layout(view, scroll);
        assert_eq!(
            next.navigate(target, Movement::PageUp),
            Some((cell(1, 0), grid.scroll()))
        );
    }
}

#[test]
fn pinned_axes_stay_put_and_the_first_scrolling_column_removes_the_fade() {
    let columns = Columns::new(&[100.; 10], 1.).expect("columns");
    let start = Scroll {
        record: 30,
        offset: 0.5,
        x: 290.,
    };
    let grid = columns.layout(VIEW, start);
    assert_eq!(grid.reveal(cell(0, 0)), Some(start));
    assert_eq!(grid.reveal(cell(0, 1)), Some(Scroll { x: 0., ..start }));
    assert_eq!(
        grid.reveal(cell(30, 0)),
        Some(Scroll {
            offset: 0.,
            ..start
        })
    );
    let scroll = grid.reveal(cell(0, 4)).expect("under fade");
    assert_eq!(scroll, Scroll { x: 284., ..start });
    let next = columns.layout(VIEW, scroll);
    assert_eq!(next.column(4).expect("column").start, next.boundary() + 16.);
    assert_eq!(next.reveal(cell(0, 4)), Some(scroll));
}

#[test]
fn wide_cells_keep_the_leading_edge_visible_from_either_direction() {
    let columns = Columns::new(&[100., 90., 500., 200.], 1.).expect("columns");
    for x in [0., 500.] {
        let grid = columns.layout(
            VIEW,
            Scroll {
                x,
                ..Scroll::default()
            },
        );
        let scroll = grid.reveal(cell(1, 2)).expect("wide");
        let next = columns.layout(VIEW, scroll);
        assert_eq!(next.column(2), Some(176.0..676.));
        assert_eq!(next.reveal(cell(1, 2)), Some(scroll));
    }
}

#[test]
fn distant_jumps_place_the_last_cell_above_the_toolbar_and_return_to_row_zero() {
    let columns = Columns::new(&[80.25; 4096], 1.1).expect("columns");
    let view = Viewport {
        records: 1_000_000,
        pins: 0,
        header: false,
        ..VIEW
    };
    let grid = columns.layout(view, Scroll::default());
    let (target, scroll) = grid.navigate(cell(0, 0), Movement::LastCell).expect("last");
    assert_eq!(target, cell(999_999, 4095));
    assert_eq!(scroll.record, 999_994);
    let end = columns.layout(view, scroll);
    assert_eq!(end.scroll(), scroll);
    let row = end.row(target.row).expect("row");
    let column = end.column(target.column).expect("column");
    assert!((row.end - (view.height - 100.)).abs() < 0.001);
    assert!((column.end - (view.width - 20.)).abs() < 0.05);
    assert_eq!(
        end.hit(column.start, row.start),
        Some(Hit::Cell {
            row: target.row,
            column: target.column
        })
    );
    assert_eq!(
        end.navigate(target, Movement::FirstCell),
        Some((cell(0, 0), Scroll::default()))
    );
}

#[test]
fn fractional_zoom_counts_a_page_through_the_last_fully_placed_row() {
    let columns = Columns::new(&[80.], 1.2).expect("columns");
    for (height, last) in [(717., 14), (716.99, 13)] {
        let view = Viewport {
            height,
            header: false,
            ..VIEW
        };
        let grid = columns.layout(view, Scroll::default());
        assert_eq!(grid.row(14).expect("visible row").end, 617.);
        let (target, scroll) = grid.navigate(cell(0, 0), Movement::PageDown).expect("page");
        assert_eq!(target, cell(last, 0));
        assert_eq!(scroll, grid.scroll());
        assert_eq!(
            grid.navigate(target, Movement::PageUp),
            Some((cell(0, 0), grid.scroll()))
        );
    }
}
