use super::*;
use crate::{
    operations::FileLifecycle,
    presentation::{
        Inspection,
        files::{CheckedFiles, DiskVersion, Files},
    },
    surface::{
        Builtin,
        table::{Accepted, Direction, Order, Position, TABLE_JOB_TEST, TableError, TableWork},
    },
    window::{Screen, WindowSessions},
};
use pell_actions::{
    Edit, OpenId,
    files::{Fixture, Script},
};
use pell_format_core::Format;
use pell_format_tabular::Delimited;

const TEXT: &str = "\u{feff}a,b\r\n1,2\n\"港\r\n船\",3\r1,2\n1,2";
const TYPES: &[Builtin] = &[Builtin::Delimited(&Delimited {
    format: Format {
        id: "csv",
        extensions: &["csv"],
    },
    delimiter: b',',
    quote: Some(b'"'),
    alternates: b";",
})];

fn opened() -> (Screen, Script) {
    thread_local! {
        static SCRIPT: Script = Script::new(TEXT.len() as u64, |_,_| Ok(TEXT.as_bytes().to_vec()));
    }
    let files = Files {
        formats: TYPES,
        inspect: |_| Inspection::scripted(SCRIPT.with(Clone::clone)),
        checked: CheckedFiles::Fixture(Fixture {
            probe: |_| Ok(DiskVersion::fixture(TEXT, 0)),
            same_destination: |_, _| unreachable!(),
            same_object: |_, _| unreachable!(),
            create: |_, _| unreachable!(),
            replace: |_, _, _| unreachable!(),
        }),
    };
    let screen = files.open("sample.csv".into()).expect("open").into();
    (screen, SCRIPT.with(Clone::clone))
}

fn presenter(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("editor")
    };
    p
}

fn edit(window: &mut WindowSessions, value: &str) {
    let Model::Editor(e) = &mut presenter(window).0 else {
        unreachable!()
    };
    let actions = &mut e.session.actions;
    let outcome = actions
        .apply(actions.snapshot(), Edit::Replace { range: 0..1, value })
        .expect("checked edit");
    e.pane.observe(&outcome).expect("delivery");
}

fn work(window: &mut WindowSessions) -> TableWork {
    window.table_work().expect("capture").expect("rebuild")
}

#[test]
fn table_rebuilds_follow_history_and_live_tabs_without_reading_again() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let (screen, script) = opened();
    // Storage requests one extra byte to verify EOF in the same read.
    let opening = [(0, TEXT.len() + 1)];
    assert_eq!(script.requests(), opening);
    let mut window = WindowSessions::new(screen);
    let id = window.active_id().expect("tab");
    assert!(window.table_work().expect("initial").is_none());
    let original = presenter(&mut window)
        .table(id)
        .expect("initial index")
        .surface_key();
    edit(&mut window, "x");
    assert!(presenter(&mut window).table(id).is_none());
    let late = work(&mut window).execute();
    edit(&mut window, "y");
    let current = work(&mut window);
    let other = window.add(Screen::Example(Presenter::untitled()));
    assert!(window.table_work().expect("background").is_none());
    assert_eq!(window.deliver_table(late), Accepted::Dropped);
    assert_eq!(window.deliver_table(current.execute()), Accepted::Hidden);
    assert_eq!(window.active_id(), Some(other));
    assert!(window.activate(id));
    assert!(window.table_work().expect("already ready").is_none());
    let p = presenter(&mut window);
    let grid = p.table(id).expect("background result");
    assert!(grid.visible(original, 0..1, 0..1).is_err());
    let frame = grid
        .visible(grid.surface_key(), 0..1, 0..1)
        .expect("new frame");
    assert_eq!(frame.cells[0].range, Some(3..4));
    assert_eq!(frame.cells[0].value, "y");
    for (undo, expected) in [(true, "x"), (true, "a"), (false, "x")] {
        let p = presenter(&mut window);
        let history = if undo {
            p.present().undo
        } else {
            let super::super::Content::Source { redo, .. } = p.present().content else {
                unreachable!()
            };
            redo
        };
        p.activate(history.activation.expect("history"));
        assert!(p.table(id).is_none());
        let reply = work(&mut window).execute();
        assert_eq!(window.deliver_table(reply), Accepted::Visible);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("refreshed");
        assert_eq!(
            grid.visible(grid.surface_key(), 0..1, 0..1)
                .expect("frame")
                .cells[0]
                .value,
            expected
        );
        assert_eq!(
            p.draft().expect("draft").text(),
            TEXT.replacen('a', expected, 1)
        );
    }
    edit(&mut window, "z");
    let blocked = work(&mut window);
    window.cancel_table();
    assert!(matches!(window.table_work(), Err(Rejection::Busy)));
    assert_eq!(window.deliver_table(blocked.execute()), Accepted::Dropped);
    let pending = work(&mut window);
    window.begin_tab_close();
    assert_eq!(window.finish_close(), crate::CloseStep::Removed(id));
    assert_eq!(window.deliver_table(pending.execute()), Accepted::Dropped);
    assert_eq!(window.active_id(), Some(other));
    assert_eq!(script.requests(), opening);
}

fn sorted() -> Order {
    Order {
        sort: Some((0, Direction::Ascending)),
        filter: None,
    }
}

#[test]
fn live_grid_retains_position_selection_and_move_locks_across_frames() {
    let (Screen::Example(mut p), _) = opened() else {
        panic!("editor")
    };
    let id = OpenId::new();
    let first = p.surface_key(id).expect("frame");
    let position = Position {
        record: 1,
        offset: 2.5,
        x: 16.0,
    };
    let mut grid = p.table_mut(id).expect("live");
    let index = grid.index_key();
    grid.set_selected(Some((1, 1)));
    grid.set_position(position);
    grid.set_compact(true);
    let compact = grid.surface_key();
    grid.set_requested_pins(1);
    let pinned = grid.surface_key();
    assert_ne!(compact, pinned);
    assert_ne!(first, compact);
    let work = grid.start_order(sorted()).expect("sort");
    let grid = p.table(id).expect("redraw");
    assert_eq!(grid.surface_key(), pinned);
    assert!(grid.order_pending() && grid.moves_locked());
    assert!(grid.order().is_none());
    assert!(grid.compact());
    assert_eq!(grid.requested_pins(), 1);
    assert_eq!(grid.position, position);
    assert_eq!(grid.selected, Some((1, 1)));
    let reply = work.run(|| false).expect("reply");
    p.table_mut(id)
        .expect("live")
        .accept_order(reply)
        .expect("delivery");
    let grid = p.table(id).expect("redraw");
    assert_eq!(grid.index_key(), index);
    assert!(grid.moves_locked() && !grid.order_pending());
    assert_eq!(grid.order(), Some(&sorted()));
    assert_eq!(grid.file_record(0), Some(1));
    assert_eq!(grid.selected, Some((1, 1)));
    assert!(matches!(
        grid.visible(pinned, 0..1, 0..1),
        Err(TableError::Stale)
    ));
    let mut grid = p.table_mut(id).expect("live");
    let clear = grid.start_order(Order::default()).expect("clear");
    grid.cancel_order();
    assert!(matches!(clear.run(|| false), Err(TableError::Stale)));
    assert!(p.table(id).expect("redraw").moves_locked());
    assert!(!p.file_identity().expect("file").modified);
    assert_eq!(p.draft().expect("draft").text(), TEXT);
}

#[test]
fn inspection_preserves_empty_column_and_header_across_redraws() {
    let script = Script::new(TEXT.len() as u64, |_, _| Ok(TEXT.as_bytes().to_vec()));
    let mut pane = Inspection::scripted(script)
        .with_path("sample.csv".into())
        .with_formats(TYPES);
    let read = pane.take_read().expect("read");
    assert!(pane.deliver(read.execute()));
    let id = OpenId::new();
    let first = pane.surface_key(id).expect("initial");
    let mut grid = pane.table_mut(id).expect("table");
    grid.set_selected(Some((1, 1)));
    grid.set_header(true);
    let reply = grid
        .start_order(Order {
            sort: None,
            filter: Some((0, "missing".into())),
        })
        .expect("filter")
        .run(|| false)
        .expect("reply");
    assert!(pane.table(id).expect("pending").moves_locked());
    pane.table_mut(id)
        .expect("live")
        .accept_order(reply)
        .expect("current");
    let grid = pane.table(id).expect("header only");
    assert!(grid.header());
    assert_eq!(grid.selected, Some((0, 1)));
    assert_eq!(grid.display_rows(), 1);
    pane.table_mut(id).expect("live").set_header(false);
    let grid = pane.table(id).expect("empty");
    assert_eq!(grid.selected, None);
    assert_eq!(grid.display_rows(), 0);
    assert!(grid.moves_locked());
    assert_ne!(grid.surface_key(), first);
    let clear = pane
        .table_mut(id)
        .expect("live")
        .start_order(Order::default())
        .expect("clear")
        .run(|| false)
        .expect("reply");
    pane.table_mut(id)
        .expect("live")
        .accept_order(clear)
        .expect("current");
    let grid = pane.table(id).expect("restored");
    assert_eq!(grid.selected, Some((0, 1)));
    assert!(!grid.moves_locked());
}

#[test]
fn returning_to_the_same_settings_rejects_late_and_foreign_orders() {
    let (Screen::Example(mut a), _) = opened() else {
        panic!("editor")
    };
    let (Screen::Example(mut b), _) = opened() else {
        panic!("editor")
    };
    let id = OpenId::new();
    let mut grid = a.table_mut(id).expect("first");
    let first = grid.surface_key();
    let late = grid
        .start_order(sorted())
        .expect("old")
        .run(|| false)
        .expect("reply");
    grid.set_compact(true);
    grid.set_compact(false);
    let returned = grid.surface_key();
    assert_ne!(first, returned);
    let Model::Editor(e) = &mut a.0 else {
        unreachable!()
    };
    // Source zoom advances this counter independently of table settings.
    e.pane.settings += 1;
    let zoomed = a.surface_key(id).expect("zoom");
    assert_ne!(returned, zoomed);
    let mut grid = a.table_mut(id).expect("first");
    grid.set_header(true);
    assert_ne!(grid.surface_key(), zoomed);
    let replaced = grid
        .start_order(sorted())
        .expect("same key")
        .run(|| false)
        .expect("reply");
    grid.start_order(Order::default())
        .expect("intervening clear");
    let current = grid.start_order(sorted()).expect("current");
    let mut other = b.table_mut(id).expect("second");
    assert!(!other.header() && !other.moves_locked());
    let foreign = other
        .start_order(sorted())
        .expect("foreign")
        .run(|| false)
        .expect("reply");
    for stale in [late, foreign, replaced] {
        let mut grid = a.table_mut(id).expect("first");
        assert_eq!(grid.accept_order(stale), Err(TableError::Stale));
        assert!(grid.order_pending() && grid.moves_locked());
    }
    a.table_mut(id)
        .expect("first")
        .accept_order(current.run(|| false).expect("reply"))
        .expect("current");
    let other = b.table(id).expect("second");
    assert!(other.order().is_none());
    assert!(!other.order_pending() && !other.moves_locked());
}

#[test]
fn stopped_tables_lock_moves_without_an_order() {
    let grid = crate::presentation::gallery_table::synthetic(
        b"a\n\"unfinished",
        crate::presentation::gallery_table::COMMA,
    )
    .expect("partial");
    assert!(grid.moves_locked());
}

#[test]
fn abandoned_orders_release_only_their_own_move_lock() {
    let (Screen::Example(mut p), _) = opened() else {
        panic!("editor")
    };
    let id = OpenId::new();
    let start = |p: &mut Presenter| {
        p.table_mut(id)
            .expect("grid")
            .start_order(sorted())
            .expect("sort")
    };
    let check = |p: &Presenter, pending, locked| {
        let grid = p.table(id).expect("redraw");
        assert_eq!(grid.order_pending(), pending);
        assert_eq!(grid.moves_locked(), locked);
    };

    let work = start(&mut p);
    check(&p, true, true);
    drop(work);
    check(&p, false, false);

    let reply = start(&mut p).run(|| false).expect("reply");
    check(&p, true, true);
    drop(reply);
    check(&p, false, false);

    assert!(matches!(start(&mut p).run(|| true), Err(TableError::Stale)));
    check(&p, false, false);

    let old = start(&mut p);
    let current = start(&mut p);
    assert!(matches!(old.run(|| false), Err(TableError::Stale)));
    check(&p, true, true);
    let reply = current.run(|| false).expect("current reply");
    p.table_mut(id)
        .expect("grid")
        .accept_order(reply)
        .expect("current");
    check(&p, false, true);

    let clear = p
        .table_mut(id)
        .expect("grid")
        .start_order(Order::default())
        .expect("clear");
    check(&p, true, true);
    drop(clear);
    check(&p, false, true);
    assert_eq!(p.table(id).expect("redraw").order(), Some(&sorted()));
}

fn select_row(window: &mut WindowSessions, row: usize) -> crate::surface::SurfaceKey {
    let id = window.active_id().expect("active");
    let mut grid = presenter(window).table_mut(id).expect("live");
    grid.set_selected(Some((row, 1)));
    grid.surface_key()
}

fn planned(window: &mut WindowSessions, from: usize, to: usize) -> TableMoveReply {
    let frame = select_row(window, from);
    let target = window.capture_table_move(frame).expect("capture");
    window
        .start_table_move(target, to)
        .expect("drop")
        .run(|| false)
        .expect("plan")
}

#[test]
fn table_move_uses_one_body_edit_and_shared_history() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let (screen, script) = opened();
    let mut window = WindowSessions::new(screen);
    let id = window.active_id().expect("tab");
    let moved = "\u{feff}\"港\r\n船\",3\r\na,b\n1,2\r1,2\n1,2";
    let reply = planned(&mut window, 2, 0);
    assert_eq!(window.deliver_table_move(reply), Ok(true));
    for (step, expected) in [moved, TEXT, moved].into_iter().enumerate() {
        let p = presenter(&mut window);
        assert!(p.table(id).is_none());
        assert_eq!(
            p.draft().expect("save bytes").text().as_bytes(),
            expected.as_bytes()
        );
        assert_eq!(p.file_identity().expect("file").modified, step != 1);
        let rebuilt = work(&mut window).execute();
        assert_eq!(window.deliver_table(rebuilt), Accepted::Visible);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("reindexed");
        if step == 0 {
            assert_eq!(grid.selected, Some((0, 1)));
            let first = grid.visible(grid.surface_key(), 0..1, 0..1).expect("first");
            assert_eq!(first.cells[0].range, Some(3..13));
            assert_eq!(first.cells[0].value, "港\r\n船");
            p.activate(p.present().undo.activation.expect("undo"));
        } else if step == 1 {
            assert!(p.present().undo.activation.is_none());
            let super::super::Content::Source { redo, .. } = p.present().content else {
                unreachable!()
            };
            p.activate(redo.activation.expect("redo"));
        }
    }
    assert_eq!(script.requests(), [(0, TEXT.len() + 1)]);
}

#[test]
fn table_move_reports_a_disappearing_final_record_only_for_a_current_drop() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    // The last record has no terminator, so moving an empty row there would lose it.
    edit(&mut window, "\na");
    rebuild(&mut window);
    let frame = select_row(&mut window, 0);
    let canceled = planned(&mut window, 0, 5);
    window.cancel_table_move();
    assert_eq!(window.deliver_table_move(canceled), Err(Rejection::Stale));
    assert!(!presenter(&mut window).present().status_is_refusal);

    let reply = planned(&mut window, 0, 5);
    assert_eq!(
        window.deliver_table_move(reply),
        Err(Rejection::Unavailable)
    );
    let p = presenter(&mut window);
    let view = p.present();
    assert!(view.status_is_refusal);
    assert!(matches!(
        view.content,
        super::super::Content::Source {
            status: Some(en::EDIT_UNAVAILABLE),
            ..
        }
    ));
    assert_eq!(p.surface_key(frame.open), Some(frame));
    assert_eq!(
        p.draft().expect("unchanged").text(),
        TEXT.replacen('a', "\na", 1)
    );
    p.activate(view.undo.activation.expect("undo setup edit"));
    assert_eq!(p.draft().expect("original").text(), TEXT);
}

#[test]
fn table_move_reports_busy_only_after_validating_the_drop() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let frame = select_row(&mut window, 2);
    let drag = window.capture_table_move(frame).expect("drag");
    let pending = window.start_table_move(drag, 1).expect("pending");
    window.cancel_table_move();
    let drag = window.capture_table_move(frame).expect("retry");
    assert!(!presenter(&mut window).present().status_is_refusal);
    assert!(matches!(
        window.start_table_move(drag, 1),
        Err(Rejection::Busy)
    ));
    let view = presenter(&mut window).present();
    assert!(view.status_is_refusal);
    assert!(matches!(
        view.content,
        super::super::Content::Source {
            status: Some(en::EDIT_BUSY),
            ..
        }
    ));
    assert!(view.undo.activation.is_none());
    drop(pending);
}

#[test]
fn table_move_checks_for_a_new_writer_at_start_and_delivery() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for at_delivery in [false, true] {
        let mut window = WindowSessions::new(opened().0);
        let frame = select_row(&mut window, 2);
        // Capture or plan both requests while idle, retiring the first.
        let (mut targets, mut replies) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            window.cancel_table_move();
            if at_delivery {
                replies.push(planned(&mut window, 2, 0));
            } else {
                targets.push(window.capture_table_move(frame).expect("capture"));
            }
        }
        let mut flow = FileLifecycle::default();
        let job = flow.start_save(window.file_source()).expect("save");
        let _writer = window.start_write(&mut flow, job).expect("writer");

        let (mut targets, mut replies) = (targets.into_iter(), replies.into_iter());
        for expected in [Rejection::Stale, Rejection::Busy] {
            let result = if at_delivery {
                let reply = replies.next().expect("reply");
                window.deliver_table_move(reply).map(drop)
            } else {
                let target = targets.next().expect("target");
                window.start_table_move(target, 0).map(drop)
            };
            assert_eq!(result, Err(expected));
            let refused = presenter(&mut window).present().status_is_refusal;
            assert_eq!(refused, expected == Rejection::Busy);
        }

        let p = presenter(&mut window);
        let view = p.present();
        assert!(view.status_is_refusal);
        assert!(view.undo.activation.is_none());
        let super::super::Content::Source { status, redo, .. } = view.content else {
            unreachable!()
        };
        assert_eq!(status, Some(en::EDIT_BUSY));
        assert!(redo.activation.is_none());
        assert_eq!(p.surface_key(frame.open), Some(frame));
        assert_eq!(p.draft().expect("unchanged").text(), TEXT);
    }
}

#[test]
fn table_move_cancellation_and_identical_records_leave_no_history() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let frame = select_row(&mut window, 3);
    let drag = window.capture_table_move(frame).expect("drag");
    window.cancel_table_move();
    assert!(window.start_table_move(drag, 2).is_err());
    let drag = window.capture_table_move(frame).expect("drag");
    let work = window.start_table_move(drag, 2).expect("drop");
    window.cancel_table_move();
    assert!(matches!(
        work.run(|| false),
        Err(pell_format_tabular::MoveError::Canceled)
    ));
    for to in [3, 4] {
        let reply = planned(&mut window, 3, to);
        assert_eq!(window.deliver_table_move(reply), Ok(false));
    }
    let p = presenter(&mut window);
    assert!(!p.present().status_is_refusal);
    assert_eq!(p.surface_key(frame.open), Some(frame));
    assert!(!p.file_identity().expect("clean").modified);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn table_move_selection_round_trips_retire_gestures_and_replies() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let frame = select_row(&mut window, 2);
    let drag = window.capture_table_move(frame).expect("drag");
    select_row(&mut window, 1);
    select_row(&mut window, 2);
    assert!(matches!(
        window.start_table_move(drag, 1),
        Err(Rejection::Stale)
    ));

    for interim in [Some((1, 1)), Some((2, 0)), None] {
        let reply = planned(&mut window, 2, 1);
        let p = presenter(&mut window);
        let mut grid = p.table_mut(frame.open).expect("live");
        grid.set_selected(interim);
        grid.set_selected(Some((2, 1)));
        assert_eq!(window.deliver_table_move(reply), Err(Rejection::Stale));
        let p = presenter(&mut window);
        assert_eq!(p.surface_key(frame.open), Some(frame));
        assert_eq!(p.draft().expect("draft").text().as_bytes(), TEXT.as_bytes());
        assert!(!p.file_identity().expect("file").modified);
        assert!(p.present().undo.activation.is_none());
    }
}

#[test]
fn table_move_survives_autoscroll_and_unchanged_selection() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let frame = select_row(&mut window, 2);
    let drag = window.capture_table_move(frame).expect("drag");
    let mut grid = presenter(&mut window).table_mut(frame.open).expect("live");
    grid.set_position(Position {
        record: 1,
        offset: 3.5,
        x: 10.0,
    });
    let reply = window
        .start_table_move(drag, 1)
        .expect("drop")
        .run(|| false)
        .expect("plan");
    select_row(&mut window, 2);
    assert_eq!(window.deliver_table_move(reply), Ok(true));
}

#[test]
fn table_move_checks_header_order_and_selection_again_at_delivery() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("active");
    let reply = planned(&mut window, 2, 0);
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    grid.set_header(true);
    assert!(window.deliver_table_move(reply).is_err());
    let header = select_row(&mut window, 0);
    assert!(window.capture_table_move(header).is_err());
    let row = select_row(&mut window, 2);
    let target = window.capture_table_move(row).expect("data row");
    assert!(window.start_table_move(target, 0).is_err());
    let reply = planned(&mut window, 2, 1);
    select_row(&mut window, 1);
    assert!(window.deliver_table_move(reply).is_err());
    let reply = planned(&mut window, 2, 1);
    let order = presenter(&mut window)
        .table_mut(id)
        .expect("grid")
        .start_order(sorted())
        .expect("sort");
    assert!(window.deliver_table_move(reply).is_err());
    assert!(window.capture_table_move(row).is_err());
    presenter(&mut window)
        .table_mut(id)
        .expect("grid")
        .accept_order(order.run(|| false).expect("sort"))
        .expect("sorted");
    let frame = select_row(&mut window, 2);
    assert!(window.capture_table_move(frame).is_err());
    assert!(!window.active().expect("clean").dirty());
}

#[test]
fn table_move_rejects_retired_tabs_revisions_and_lost_edit_access() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("active");
    let reply = planned(&mut window, 2, 0);
    window.add(Screen::Example(Presenter::untitled()));
    assert!(window.activate(id));
    assert!(window.deliver_table_move(reply).is_err());
    let reply = planned(&mut window, 2, 0);
    edit(&mut window, "x");
    assert!(window.deliver_table_move(reply).is_err());
    let rebuilt = work(&mut window).execute();
    assert_eq!(window.deliver_table(rebuilt), Accepted::Visible);
    let reply = planned(&mut window, 2, 0);
    let p = presenter(&mut window);
    let frame = p.surface_key(id).expect("live");
    p.request_close().expect("pending decision");
    assert!(window.capture_table_move(frame).is_err());
    assert!(window.deliver_table_move(reply).is_err());
    assert_eq!(
        presenter(&mut window).draft().expect("draft").text(),
        TEXT.replacen('a', "x", 1)
    );
}

#[test]
fn table_move_rejects_composition_and_read_only_inspection() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let (screen, script) = opened();
    let mut window = WindowSessions::new(screen);
    let reply = planned(&mut window, 2, 0);
    let frame = select_row(&mut window, 2);
    let Model::Editor(e) = &mut presenter(&mut window).0 else {
        unreachable!()
    };
    let source = &mut e.pane.source;
    let handle = source
        .begin_composition(&e.session.actions, &source.target())
        .expect("mark");
    e.pane.composition = Some(Mark {
        handle,
        original: source.selection(),
    });
    assert!(window.capture_table_move(frame).is_err());
    assert!(window.deliver_table_move(reply).is_err());
    let mut inspection = Inspection::scripted(script)
        .with_path("sample.csv".into())
        .with_formats(TYPES);
    let read = inspection.take_read().expect("read");
    assert!(inspection.deliver(read.execute()));
    let id = window.replace_active(Screen::Inspection(inspection));
    let Some(Screen::Inspection(p)) = window.active_mut() else {
        unreachable!()
    };
    let mut grid = p.table_mut(id).expect("inspection");
    grid.set_selected(Some((2, 1)));
    let frame = grid.surface_key();
    assert!(window.capture_table_move(frame).is_err());
}

fn switch(p: &mut Presenter) {
    let intent = p
        .present()
        .view_destination()
        .expect("view")
        .activation
        .expect("switch");
    assert!(p.accepts_document_intent(intent));
    p.activate(intent);
}

#[test]
fn table_switch_rejects_retired_jobs_and_maps_after_source_edits_and_history() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let (screen, script) = opened();
    let mut window = WindowSessions::new(screen);
    let id = window.active_id().expect("tab");
    let moved = planned(&mut window, 2, 0);
    let order = presenter(&mut window)
        .table_mut(id)
        .expect("live")
        .start_order(sorted())
        .expect("sort")
        .run(|| false)
        .expect("reply");
    switch(presenter(&mut window));
    assert!(window.table_work().expect("source").is_none());
    switch(presenter(&mut window));
    assert_eq!(window.deliver_table_move(moved), Err(Rejection::Stale));
    let p = presenter(&mut window);
    assert_eq!(
        p.table_mut(id).expect("live").accept_order(order),
        Err(TableError::Stale)
    );
    switch(p);
    let input = p.source_input().expect("source");
    assert_eq!(&input.text[input.selected()], "3");
    let old = p
        .present()
        .view_destination()
        .expect("table")
        .activation
        .expect("intent");
    p.replace_source(&input, "30").expect("edit");
    assert!(!p.accepts_document_intent(old));
    let changed = TEXT.replace(",3", ",30");
    assert_eq!(p.draft().expect("changed").text(), changed);
    assert!(p.file_identity().expect("dirty").modified);
    assert!(window.table_work().expect("source").is_none());
    switch(presenter(&mut window));
    assert!(presenter(&mut window).table(id).is_none());
    let late = work(&mut window).execute();
    switch(presenter(&mut window));
    switch(presenter(&mut window));
    let current = work(&mut window).execute();
    assert_eq!(window.deliver_table(late), Accepted::Dropped);
    assert_eq!(window.deliver_table(current), Accepted::Visible);
    let p = presenter(&mut window);
    let grid = p.table(id).expect("fresh");
    assert_eq!(grid.selected, Some((2, 1)));
    assert_eq!(
        grid.visible(grid.surface_key(), 2..3, 1..2)
            .expect("row")
            .cells[0]
            .value,
        "30"
    );
    p.activate(p.present().undo.activation.expect("undo"));
    assert_eq!(p.draft().expect("original").text(), TEXT);
    assert!(!p.file_identity().expect("clean").modified);
    switch(p);
    let super::super::Content::Source { redo, .. } = p.present().content else {
        unreachable!()
    };
    p.activate(redo.activation.expect("redo"));
    assert_eq!(p.draft().expect("redone").text(), changed);
    let intent = p
        .present()
        .view_destination()
        .expect("table")
        .activation
        .expect("intent");
    p.request_close().expect("pending");
    assert!(!p.accepts_document_intent(intent));
    p.activate(intent);
    assert!(p.source_capture().is_some());
    assert_eq!(script.requests(), [(0, TEXT.len() + 1)]);
}

#[test]
fn table_switch_before_rebuild_only_overrides_a_move_for_new_source_endpoints() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for choose in [false, true] {
        let mut window = WindowSessions::new(opened().0);
        let id = window.active_id().expect("tab");
        let moved = planned(&mut window, 2, 0);
        assert_eq!(window.deliver_table_move(moved), Ok(true));
        let late = work(&mut window).execute();
        let p = presenter(&mut window);
        switch(p);
        let input = p.source_input().expect("source");
        let start = input.text.find("a,b").expect("second record");
        if choose {
            let at = |byte| crate::presentation::Anchor {
                byte,
                affinity: crate::presentation::Affinity::After,
            };
            p.select_source(
                &input,
                Selection {
                    anchor: at(start + 1),
                    head: at(start),
                },
            )
            .expect("select a backwards");
        }
        let selection = p.source_capture().expect("live").selection();
        switch(p);
        assert!(p.table(id).is_none());
        assert_eq!(window.deliver_table(late), Accepted::Dropped);
        let current = work(&mut window).execute();
        assert_eq!(window.deliver_table(current), Accepted::Visible);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("rebuilt");
        assert_eq!(grid.selected, Some(if choose { (1, 0) } else { (0, 1) }));
        assert_eq!(grid.decoded_offset, choose.then_some(0));
        switch(p);
        let restored = p.source_input().expect("source");
        if choose {
            assert_eq!(restored.selection(), selection);
        } else {
            assert_eq!(&restored.text[restored.selected()], "3");
        }
    }
}

fn rebuild(window: &mut WindowSessions) {
    let reply = work(window).execute();
    assert_eq!(window.deliver_table(reply), Accepted::Visible);
}

#[test]
fn table_switch_grid_history_keeps_selection_and_scroll_without_source() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let position = Position {
        record: 3,
        offset: 2.5,
        x: 100.0,
    };
    presenter(&mut window)
        .table_mut(id)
        .expect("table")
        .set_position(position);
    let moved = planned(&mut window, 2, 4);
    assert_eq!(window.deliver_table_move(moved), Ok(true));
    for step in 0..3 {
        rebuild(&mut window);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("rebuilt");
        assert_eq!(grid.selected, Some((4, 1)));
        assert_eq!(grid.position, position);
        assert_eq!(grid.decoded_offset, None);
        if step == 0 {
            p.activate(p.present().undo.activation.expect("undo"));
        } else if step == 1 {
            let super::super::Content::Source { redo, .. } = p.present().content else {
                unreachable!()
            };
            p.activate(redo.activation.expect("redo"));
        }
    }
}

#[test]
fn table_switch_clamps_grid_history_and_recomputes_the_source_offset() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let p = presenter(&mut window);
    switch(p);
    let input = p.source_input().expect("source");
    let utf16 = input.text.encode_utf16().count();
    p.insert_source(&input, Some(utf16..utf16), "\nnew,row,last")
        .expect("extend");
    switch(p);
    rebuild(&mut window);
    let p = presenter(&mut window);
    let mut grid = p.table_mut(id).expect("extended");
    assert_eq!(grid.selected, Some((5, 2)));
    assert_eq!(grid.decoded_offset, Some(4));
    grid.set_position(Position {
        record: 5,
        offset: 1.0,
        x: 42.0,
    });
    p.activate(p.present().undo.activation.expect("undo"));
    rebuild(&mut window);
    let grid = presenter(&mut window).table(id).expect("shorter");
    assert_eq!(grid.selected, Some((4, 1)));
    assert_eq!(grid.position.record, 4);
    assert_eq!(grid.decoded_offset, Some(1));
}

#[test]
fn table_switch_unclosed_tail_keeps_both_source_endpoints() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let p = presenter(&mut window);
    p.table_mut(id).expect("table").set_selected(Some((1, 1)));
    switch(p);
    let input = p.source_input().expect("source");
    let utf16 = input.text.encode_utf16().count();
    p.insert_source(&input, Some(utf16..utf16), "\n\"unfinished")
        .expect("append");
    let end = input.text.len();
    let input = p.source_capture().expect("updated");
    let at = |byte| crate::presentation::Anchor {
        byte,
        ..input.selection().head
    };
    let backwards = Selection {
        anchor: at(end + 8),
        head: at(end + 3),
    };
    p.select_source(&input, backwards).expect("backwards");
    switch(p);
    rebuild(&mut window);
    let p = presenter(&mut window);
    let grid = p.table(id).expect("stopped");
    assert_eq!(grid.index().records(), 5);
    assert_eq!(grid.selected, None);
    assert_eq!(grid.decoded_offset, None);
    switch(p);
    assert_eq!(p.source_capture().expect("restored").selection(), backwards);
}

#[test]
fn table_switch_undo_follows_the_live_source_caret_regardless_of_delivery_order() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for deliver_first in [false, true] {
        let mut window = WindowSessions::new(opened().0);
        let id = window.active_id().expect("tab");
        let p = presenter(&mut window);
        p.table_mut(id).expect("table").set_selected(Some((1, 0)));
        switch(p);
        let input = p.source_input().expect("source");
        let end = input.text.encode_utf16().count();
        let original_end = input.text.len();
        p.insert_source(&input, Some(end - 1..end), "longer")
            .expect("replace last field");
        switch(p);
        let reply = work(&mut window).execute();
        let late = if deliver_first {
            assert_eq!(window.deliver_table(reply), Accepted::Visible);
            None
        } else {
            Some(reply)
        };
        let p = presenter(&mut window);
        p.activate(p.present().undo.activation.expect("undo"));
        if let Some(reply) = late {
            assert_eq!(window.deliver_table(reply), Accepted::Dropped);
        }
        rebuild(&mut window);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("restored table");
        assert_eq!(grid.selected, Some((4, 1)));
        assert_eq!(grid.decoded_offset, Some(1));
        switch(p);
        let restored = p.source_input().expect("restored source");
        assert_eq!(restored.text, input.text);
        assert_eq!(restored.selected(), original_end..original_end);
    }
}

#[test]
fn table_switch_undo_recovers_a_backwards_selection_in_an_unfinished_record() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let p = presenter(&mut window);
    p.table_mut(id).expect("table").set_selected(Some((1, 0)));
    switch(p);
    let input = p.source_input().expect("source");
    let start = input.text.find("1,2\n1,2").expect("last two rows");
    let at = input.text[..start].encode_utf16().count();
    p.insert_source(&input, Some(at..at), "\"")
        .expect("open quote");
    let source = p.source_input().expect("unfinished");
    let end = source.text.len();
    let backwards = |end: usize| Selection {
        anchor: crate::presentation::Anchor {
            byte: end,
            ..source.selection().anchor
        },
        head: crate::presentation::Anchor {
            byte: end - 1,
            ..source.selection().head
        },
    };
    p.select_source(&source, backwards(end))
        .expect("select last field backwards");
    switch(p);
    rebuild(&mut window);
    let p = presenter(&mut window);
    assert_eq!(p.table(id).expect("stopped").selected, None);
    p.activate(p.present().undo.activation.expect("undo opening quote"));
    rebuild(&mut window);
    let p = presenter(&mut window);
    let grid = p.table(id).expect("complete");
    assert_eq!(grid.selected, Some((4, 1)));
    assert_eq!(grid.decoded_offset, Some(0));
    switch(p);
    let restored = p.source_input().expect("source");
    assert_eq!(restored.text, input.text);
    assert_eq!(restored.selection(), backwards(end - 1));
}

#[test]
fn table_switch_scroll_preserves_source_ownership_through_undo() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for scroll in [false, true] {
        let mut window = WindowSessions::new(opened().0);
        let id = window.active_id().expect("tab");
        let p = presenter(&mut window);
        switch(p);
        let row = "a,b\n";
        for count in [510, 10] {
            p.insert_source(
                &p.source_capture().expect("source"),
                Some(0..0),
                &row.repeat(count),
            )
            .expect("paste rows");
        }
        let input = p.source_capture().expect("source");
        let caret = |record: usize| {
            Selection::caret(crate::presentation::Anchor {
                byte: record * row.len() + 3,
                ..input.selection().head
            })
        };
        p.select_source(&input, caret(500)).expect("select after b");
        switch(p);
        rebuild(&mut window);
        let p = presenter(&mut window);
        let mut grid = p.table_mut(id).expect("extended");
        assert_eq!(grid.selected, Some((500, 1)));
        if scroll {
            grid.set_position(Position {
                record: 300,
                offset: 2.5,
                x: 42.0,
            });
        }
        p.activate(p.present().undo.activation.expect("undo ten rows"));
        rebuild(&mut window);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("shorter");
        assert_eq!(grid.selected, Some((490, 1)));
        assert_eq!(grid.decoded_offset, Some(1));
        switch(p);
        assert_eq!(
            p.source_capture().expect("restored").selection(),
            caret(490)
        );
    }
}

#[test]
fn table_switch_unchanged_source_visit_keeps_grid_ownership_on_either_side_of_delivery() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for deliver_first in [false, true] {
        let mut window = WindowSessions::new(opened().0);
        let id = window.active_id().expect("tab");
        let position = Position {
            record: 1,
            offset: 3.5,
            x: 42.0,
        };
        presenter(&mut window)
            .table_mut(id)
            .expect("grid")
            .set_position(position);
        let moved = planned(&mut window, 2, 0);
        assert_eq!(window.deliver_table_move(moved), Ok(true));
        if deliver_first {
            rebuild(&mut window);
        }
        let p = presenter(&mut window);
        switch(p);
        if deliver_first {
            let input = p.source_input().expect("mapped");
            assert_eq!(&input.text[input.selected()], "3");
        }
        switch(p);
        if !deliver_first {
            rebuild(&mut window);
        }
        let p = presenter(&mut window);
        p.activate(p.present().undo.activation.expect("undo move"));
        rebuild(&mut window);
        let p = presenter(&mut window);
        let grid = p.table(id).expect("restored");
        assert_eq!(grid.selected, Some((0, 1)));
        assert_eq!(grid.position, position);
        assert_eq!(grid.decoded_offset, None);
        switch(p);
        let input = p.source_input().expect("mapped");
        assert_eq!(&input.text[input.selected()], "b");
    }
}
