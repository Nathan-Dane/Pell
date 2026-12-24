use pell_views::{
    presentation::gallery_table::{COMMA, synthetic},
    surface::table::{CellKind, Direction::*, GridState, Order, TableError},
};

fn apply(grid: &mut GridState<'_>, order: Order) {
    let key = grid.surface_key();
    let index = grid.index_key();
    let reply = grid
        .start_order(order)
        .expect("request")
        .run(|| false)
        .expect("order");
    grid.accept_order(reply).expect("current");
    assert_eq!(grid.index_key(), index);
    assert!(matches!(
        grid.visible(key, 0..1, 0..1),
        Err(TableError::Stale)
    ));
}

fn mapping(grid: &GridState<'_>, expected: &[usize]) {
    assert_eq!(grid.display_rows(), expected.len());
    for (row, &record) in expected.iter().enumerate() {
        assert_eq!(grid.file_record(row), Some(record));
    }
    for record in 0..grid.index().records() {
        assert_eq!(
            grid.display_row(record),
            expected.iter().position(|&id| id == record)
        );
    }
    assert_eq!(grid.file_record(expected.len()), None);
    assert_eq!(grid.display_row(usize::MAX), None);
}

#[test]
fn independent_columns_use_full_values_and_preserve_file_selection_and_ranges() {
    let bytes = "Name,Group\r\nA10,\"first\r\nØST\"\"!\"\na02,øst\nA2,Øst\na1\nA3,west";
    let mut grid = synthetic(bytes.as_bytes(), COMMA).expect("safe");
    grid.set_header(true);
    grid.set_selected(Some((1, 1)));
    let original = grid
        .visible(grid.surface_key(), 1..2, 1..2)
        .expect("original");
    let mut order = Order {
        sort: Some((0, Ascending)),
        filter: Some((1, "ØsT".into())),
    };
    apply(&mut grid, order);
    mapping(&grid, &[0, 2, 3, 1]);
    assert_eq!(grid.selected, Some((1, 1)));
    let window = grid
        .visible(grid.surface_key(), 2..10, 1..2)
        .expect("suffix");
    assert_eq!(window.file_record(1), None);
    assert_eq!(window.file_record(3), Some(1));
    assert_eq!(window.cell(3, 1), original.cell(1, 1));
    assert_eq!(
        window.accessible_name(3, 1).expect("name").to_string(),
        "Record 2, column Group, multiple lines"
    );
    grid.set_header(false);
    mapping(&grid, &[2, 3, 1]);
    grid.set_header(true);
    order = Order {
        sort: Some((0, Descending)),
        filter: Some((1, "øst".into())),
    };
    apply(&mut grid, order);
    mapping(&grid, &[0, 1, 2, 3]);
    grid.set_selected(Some((3, 1)));
    apply(
        &mut grid,
        Order {
            sort: None,
            filter: Some((1, "\r\nøst\"".into())),
        },
    );
    mapping(&grid, &[0, 1]);
    assert_eq!(grid.selected, Some((1, 1)));
}

#[test]
fn numeric_runs_have_no_integer_limit_and_header_can_have_an_interior_rank() {
    let input = format!(
        "x9\nx000\nX0\nx2b10\nX02b2\nx{}\nx1{}\nx2B02",
        "9".repeat(300),
        "0".repeat(300)
    );
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("safe");
    apply(
        &mut grid,
        Order {
            sort: Some((0, Ascending)),
            filter: None,
        },
    );
    mapping(&grid, &[1, 2, 4, 7, 3, 0, 5, 6]);
    grid.set_header(true);
    mapping(&grid, &[0, 1, 2, 4, 7, 3, 5, 6]);
    grid.set_header(false);
    mapping(&grid, &[1, 2, 4, 7, 3, 0, 5, 6]);
}

#[test]
fn missing_and_empty_tie_without_losing_cell_kind() {
    let mut grid = synthetic(b"a,z\nb\nc,\nd,\"\"\ne,\"a\"b", COMMA).expect("safe");
    apply(
        &mut grid,
        Order {
            sort: Some((1, Ascending)),
            filter: None,
        },
    );
    mapping(&grid, &[1, 2, 3, 4, 0]);
    let window = grid.width_sample(grid.surface_key()).expect("sample");
    for (row, kind) in [
        CellKind::Missing,
        CellKind::Empty,
        CellKind::Empty,
        CellKind::Malformed,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(window.cell(row, 1).expect("cell").kind, kind);
    }
}

#[test]
fn identity_and_empty_results_lock_moves_until_cleared() {
    let mut grid = synthetic(b"a,x\nab,y\nac,z", COMMA).expect("safe");
    for order in [
        Order {
            sort: Some((0, Ascending)),
            filter: None,
        },
        Order {
            sort: None,
            filter: Some((0, "A".into())),
        },
    ] {
        apply(&mut grid, order);
        assert!(grid.moves_locked());
        mapping(&grid, &[0, 1, 2]);
    }
    grid.set_selected(Some((2, 1)));
    grid.set_header(true);
    apply(
        &mut grid,
        Order {
            sort: None,
            filter: Some((0, "absent".into())),
        },
    );
    mapping(&grid, &[0]);
    assert_eq!(grid.selected, Some((0, 1)));
    grid.set_header(false);
    mapping(&grid, &[]);
    assert_eq!(grid.selected, None);
    grid.set_header(true);
    assert_eq!(grid.selected, Some((0, 1)));
    grid.set_header(false);
    assert_eq!(grid.selected, None);
    assert!(grid.moves_locked());
    apply(
        &mut grid,
        Order {
            sort: None,
            filter: Some((0, String::new())),
        },
    );
    assert!(!grid.moves_locked());
    assert_eq!(grid.order(), None);
    mapping(&grid, &[0, 1, 2]);
    assert_eq!(grid.selected, Some((0, 1)));
}

#[test]
fn incomplete_invalid_canceled_and_late_work_cannot_replace_the_frame() {
    let mut stopped = synthetic(b"a\n\"unfinished", COMMA).expect("stopped");
    let sort = || Order {
        sort: Some((0, Descending)),
        filter: None,
    };
    assert!(matches!(
        stopped.start_order(sort()),
        Err(TableError::Incomplete)
    ));
    let mut grid = synthetic(b"a\nb\nc", COMMA).expect("safe");
    let key = grid.surface_key();
    assert!(matches!(
        grid.start_order(Order {
            sort: None,
            filter: Some((1, "x".into()))
        }),
        Err(TableError::InvalidColumn)
    ));
    let polls = std::cell::Cell::new(0);
    assert!(matches!(
        grid.start_order(sort()).expect("work").run(|| {
            polls.set(polls.get() + 1);
            polls.get() == 3
        }),
        Err(TableError::Stale)
    ));
    let old = grid.start_order(sort()).expect("work");
    let reply = grid
        .start_order(sort())
        .expect("work")
        .run(|| false)
        .expect("ready");
    assert!(matches!(old.run(|| false), Err(TableError::Stale)));
    let current = grid.start_order(sort()).expect("work");
    assert_eq!(grid.accept_order(reply), Err(TableError::Stale));
    assert_eq!(grid.surface_key(), key);
    let late = current.run(|| false).expect("ready");
    grid.set_header(true);
    assert_eq!(grid.accept_order(late), Err(TableError::Stale));
    mapping(&grid, &[0, 1, 2]);
    assert!(!grid.moves_locked());
}
