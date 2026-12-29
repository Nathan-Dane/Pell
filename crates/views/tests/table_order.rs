use pell_views::{
    operations::{ClosePoll, CloseScope},
    presentation::{
        Presenter,
        gallery_table::{COMMA, small_session, synthetic},
        table_tools::Choices,
    },
    surface::table::{Accepted, CellKind, Direction::*, GridState, Order, TableError},
    window::{Screen, WindowSessions},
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
        "Record 1, column Group, multiple lines"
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
fn descending_filter_keeps_interleaved_ties_in_file_order() {
    let bytes = "Group,Key\nkeep,Ø02\nkeep\nskip,Ø2\nkeep,ø10\nkeep,ø2\nkeep,\nkeep,Ø010";
    let mut grid = synthetic(bytes.as_bytes(), COMMA).expect("safe");
    grid.set_header(true);
    apply(
        &mut grid,
        Order {
            sort: Some((1, Descending)),
            filter: Some((0, "keep".into())),
        },
    );
    mapping(&grid, &[0, 4, 7, 1, 5, 2, 6]);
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
    mapping(&grid, &[4, 0, 1, 2, 3]);
    let window = grid
        .visible(grid.surface_key(), 0..5, 0..2)
        .expect("projected");
    for (row, kind) in [
        CellKind::Malformed,
        CellKind::Value,
        CellKind::Missing,
        CellKind::Empty,
        CellKind::Empty,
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

fn inspection() -> WindowSessions {
    use pell_actions::files::Fixture;
    use pell_format_core::Format;
    use pell_format_tabular::Delimited;
    use pell_views::{
        presentation::files::{CheckedFiles, Files},
        surface::Builtin,
    };
    use std::io::Write;
    const TYPES: &[Builtin] = &[Builtin::Delimited(&Delimited {
        format: Format {
            id: "csv",
            extensions: &["csv"],
        },
        delimiter: b',',
        quote: Some(b'"'),
        alternates: b";",
    })];
    let path = std::env::temp_dir()
        .canonicalize()
        .expect("folder")
        .join(format!("pell-order-{}.csv", std::process::id()));
    std::fs::File::create_new(&path)
        .expect("exclusive fixture")
        .write_all(b"aa,z\nbb,y\ncc,x\n")
        .expect("fixture");
    let mut files = Files::native(TYPES);
    files.checked = CheckedFiles::Fixture(Fixture {
        same_destination: |_, _| unreachable!(),
        same_object: |_, _| unreachable!(),
        probe: |_| Err(std::io::ErrorKind::PermissionDenied.into()),
        create: |_, _| unreachable!(),
        replace: |_, _, _| unreachable!(),
    });
    let screen = Screen::from(files.open(path.clone()).expect("read"));
    std::fs::remove_file(path).expect("cleanup");
    assert!(matches!(screen, Screen::Inspection(_)));
    WindowSessions::new(screen)
}

fn requested() -> Order {
    Order {
        sort: Some((1, Descending)),
        filter: Some((0, "missing".into())),
    }
}

#[test]
fn returning_before_or_after_delivery_restores_both_choices_in_either_owner() {
    for mut sessions in [small_session(), inspection()] {
        let table = sessions.active_id().expect("table");
        let text = sessions.add_background(Screen::Example(Presenter::untitled()));
        for early in [true, false] {
            let mut grid = sessions.active_table_mut().expect("grid");
            let work = grid.start_order(requested()).expect("choices");
            assert!(sessions.activate(text));
            if early {
                assert!(sessions.activate(table));
                let grid = sessions.active_table_mut().expect("returned");
                assert!(grid.order_pending());
                assert!(grid.order().is_none());
                let draft = Choices::new(&grid);
                assert_eq!((draft.sort_column, draft.direction), (1, Some(Descending)));
                assert_eq!(
                    (draft.filter_column, draft.contains.as_str()),
                    (0, "missing")
                );
            }
            let reply = work.run(|| false).expect("complete");
            assert_eq!(
                sessions.deliver_order(reply),
                if early {
                    Accepted::Visible
                } else {
                    Accepted::Hidden
                }
            );
            if !early {
                assert_eq!(sessions.active_id(), Some(text));
                assert!(sessions.activate(table));
            }
            let mut grid = sessions.active_table_mut().expect("returned");
            assert!(grid.take_reveal());
            assert!(!grid.take_reveal());
            assert_eq!(grid.order(), Some(&requested()));
            assert_eq!(grid.display_rows(), 0);
            let reset = grid.start_order(Order::default()).expect("reset");
            assert_eq!(Choices::new(&grid).direction, None);
            drop(reset);
            assert!(!grid.order_pending());
            assert_eq!(Choices::new(&grid).contains, "missing");
            let clear = grid
                .start_order(Order::default())
                .expect("clear")
                .run(|| false)
                .expect("ready");
            grid.accept_order(clear).expect("current");
            assert!(grid.take_reveal());
        }
    }
}

#[test]
fn closed_replaced_and_source_round_trip_reject_late_replies() {
    for action in ["close", "replace", "source"] {
        let mut sessions = small_session();
        sessions.add_background(Screen::Example(Presenter::untitled()));
        let reply = sessions
            .active_table_mut()
            .expect("table")
            .start_order(requested())
            .expect("work")
            .run(|| false)
            .expect("ready");
        match action {
            "close" => {
                let table = sessions.active_id().expect("table");
                let now = std::time::Instant::now();
                let check = sessions
                    .begin_close_check(CloseScope::Tab, now)
                    .expect("close");
                assert!(matches!(
                    sessions.poll_close_check(check, now),
                    ClosePoll::Ready
                ));
                assert_eq!(
                    sessions.finish_close(),
                    pell_views::CloseStep::Removed(table)
                );
            }
            "replace" => {
                sessions.replace_active(Screen::Example(Presenter::untitled()));
            }
            _ => {
                let Some(Screen::Example(p)) = sessions.active_mut() else {
                    panic!("editor")
                };
                for _ in 0..2 {
                    let intent = p
                        .present()
                        .view_destination()
                        .expect("switch")
                        .activation
                        .expect("enabled");
                    p.activate(intent);
                }
                let grid = sessions.active_table_mut().expect("returned");
                assert!(!grid.order_pending());
                assert!(Choices::new(&grid).contains.is_empty());
            }
        }
        let active = sessions.active_id();
        assert_eq!(sessions.deliver_order(reply), Accepted::Dropped);
        assert_eq!(sessions.active_id(), active);
    }
}

#[test]
fn rapid_replacements_share_one_runner_across_tab_switches() {
    let mut sessions = small_session();
    let table = sessions.active_id().expect("table");
    let mut grid = sessions.active_table_mut().expect("table");
    let late = grid
        .start_order(requested())
        .expect("work")
        .run(|| false)
        .expect("ready");
    let first = grid.start_order(Order::default()).expect("first");
    let runner = grid.queue_order(first).expect("runner");
    sessions.add(Screen::Example(Presenter::untitled()));
    assert!(sessions.activate(table));
    for n in 1..=100 {
        let mut grid = sessions.active_table_mut().expect("table");
        let work = grid
            .start_order(Order {
                filter: Some((0, n.to_string())),
                sort: None,
            })
            .expect("replacement");
        assert!(grid.queue_order(work).is_none());
    }
    assert_eq!(sessions.deliver_order(late), Accepted::Dropped);
    assert!(!sessions.active_table_mut().expect("grid").take_reveal());
    let reply = runner.run().expect("latest");
    assert_eq!(sessions.deliver_order(reply), Accepted::Visible);
    let grid = sessions.active_table_mut().expect("grid");
    assert!(!grid.order_pending());
    assert_eq!(Choices::new(&grid).contains, "100");
}

#[test]
fn superseding_during_sort_stops_before_projection_delivery() {
    let mut grid = synthetic(b"a,2\nb,3\nc,1\nd,4", COMMA).expect("grid");
    let work = grid
        .start_order(Order {
            sort: Some((1, Ascending)),
            filter: None,
        })
        .expect("sort");
    let polls = std::cell::Cell::new(0);
    let mut grid = std::cell::RefCell::new(&mut grid);
    let replacement = std::cell::RefCell::new(None);
    let result = work.run(|| {
        polls.set(polls.get() + 1);
        // Initial poll, four decoded records, then the pre-sort check.
        if polls.get() == 6 {
            replacement.replace(Some(
                grid.borrow_mut()
                    .start_order(requested())
                    .expect("replacement"),
            ));
        }
        false
    });
    assert!(matches!(result, Err(TableError::Stale)));
    assert_eq!(polls.get(), 6);
    assert!(grid.get_mut().order_pending());
}

#[test]
fn width_sample_keeps_file_order_across_projection() {
    let mut grid = synthetic(b"z,0\nb,1\na,2", COMMA).expect("table");
    let stale = grid.surface_key();
    apply(
        &mut grid,
        Order {
            sort: Some((0, Ascending)),
            filter: None,
        },
    );
    mapping(&grid, &[2, 1, 0]);
    assert!(matches!(grid.width_sample(stale), Err(TableError::Stale)));
    for filter in [None, Some((0, "b".into()))] {
        if filter.is_some() {
            apply(
                &mut grid,
                Order {
                    sort: Some((0, Ascending)),
                    filter,
                },
            );
            mapping(&grid, &[1]);
        }
        let sample = grid.width_sample(grid.surface_key()).expect("file sample");
        assert_eq!(sample.records, 0..3);
        for (row, value) in ["z", "b", "a"].into_iter().enumerate() {
            assert_eq!(sample.file_record(row), Some(row));
            assert_eq!(sample.cell(row, 0).expect("cell").value, value);
        }
    }
}

#[test]
fn range_sort_retains_filter_and_file_labels_while_resetting_vertical_scroll() {
    use pell_views::{
        presentation::table_tools::{status, structure},
        surface::table::Position,
    };
    let mut grid = synthetic(
        b"group,n\nkeep,10\nhide,9\nkeep,2\nkeep\nkeep,\nkeep,02",
        COMMA,
    )
    .expect("grid");
    grid.set_header(true);
    grid.set_selected(Some((0, 1)));
    assert_eq!(status(&grid).location.as_deref(), Some("Header · Col 2"));
    grid.set_selected(Some((1, 1)));
    assert!(grid.select_all_data());
    assert_eq!(status(&grid).location.as_deref(), Some("12 cells"));
    grid.set_selected(Some((1, 1)));
    grid.set_position(Position {
        record: 4,
        offset: 12.,
        x: 33.,
    });
    let mut choices = Choices::new(&grid);
    choices.filter_column = 0;
    choices.contains = "keep".into();
    let pending = choices.submit(&mut grid).expect("pending filter");
    for (direction, expected) in [
        (Some(Ascending), [0, 3, 6, 1, 4, 5]),
        (Some(Descending), [0, 1, 3, 6, 4, 5]),
        (None, [0, 1, 3, 4, 5, 6]),
    ] {
        let reply = choices
            .set_sort(&mut grid, 1, direction)
            .expect("sort")
            .run(|| false)
            .expect("reply");
        grid.accept_order(reply).expect("current");
        mapping(&grid, &expected);
        assert_eq!(grid.selected, Some((1, 1)));
        assert_eq!(status(&grid).location.as_deref(), Some("Row 1 · Col 2"));
        assert_eq!(
            grid.position,
            Position {
                record: 0,
                offset: 0.,
                x: 33.
            }
        );
        assert_eq!(grid.take_reveal(), direction.is_none());
        assert!(!grid.sort_stale());
    }
    assert!(matches!(pending.run(|| false), Err(TableError::Stale)));
    assert_eq!(structure::anchor(1, true), "After row 1");
    assert_eq!(
        structure::insertion(3, "keep"),
        "Saves before “keep”, row 3"
    );
}
