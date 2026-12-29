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
    use crate::operations::{Continuation, Decision, Transition};
    let Transition::Confirm(decision) =
        Decision::start(presenter(&mut window), Continuation::Close)
    else {
        panic!("edited table")
    };
    let request = decision.request();
    assert!(matches!(
        window.answer_decision(decision, request, crate::presentation::CloseAnswer::Discard),
        Transition::Proceed(Continuation::Close)
    ));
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

#[test]
fn table_edit_restores_file_selection_and_undo_restores_exact_bytes() {
    use crate::presentation::TableEdit::*;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for (mutation, selected, expected) in [
        (
            Replace("q,\"r".into()),
            (2, 0),
            TEXT.replace("\"港\r\n船\"", "\"q,\"\"r\""),
        ),
        (AppendRow, (5, 0), format!("{TEXT}\n,")),
        (
            AppendColumn,
            (0, 2),
            "\u{feff}a,b,\r\n1,2,\n\"港\r\n船\",3,\r1,2,\n1,2,".into(),
        ),
    ] {
        let mut window = WindowSessions::new(opened().0);
        let id = window.active_id().expect("active");
        let mut grid = presenter(&mut window).table_mut(id).expect("grid");
        assert_eq!(grid.cell_text(2, 0).as_deref(), Some("港\r\n船"));
        assert_eq!(grid.cell_text(usize::MAX, 0), None);
        grid.set_selected(matches!(mutation, Replace(_)).then_some((2, 0)));
        let frame = grid.surface_key();
        let reply = window
            .start_table_edit(frame, mutation)
            .expect("edit")
            .run(|| false)
            .expect("plan");
        assert_eq!(window.deliver_table_move(reply), Ok(true));
        rebuild(&mut window);
        let p = presenter(&mut window);
        assert_eq!(p.table(id).expect("grid").selected, Some(selected));
        assert_eq!(p.draft().expect("changed").text(), expected);
        p.activate(p.present().undo.activation.expect("undo"));
        assert_eq!(p.draft().expect("restored").text(), TEXT);
        assert!(!p.file_identity().expect("clean").modified);
        assert!(p.present().undo.activation.is_none());
    }
}

#[test]
fn table_edit_rechecks_selection_and_rejects_busy_or_oversized_edits_without_history() {
    use crate::presentation::TableEdit::*;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let frame = select_row(&mut window, 2);
    let pending = window.start_table_edit(frame, AppendRow).expect("first");
    assert!(matches!(
        window.start_table_edit(frame, AppendColumn),
        Err(Rejection::Busy)
    ));
    pending
        .run(|| false)
        .expect("busy retry preserves first work");
    let reply = window
        .start_table_edit(frame, Replace("x".into()))
        .expect("edit")
        .run(|| false)
        .expect("plan");
    select_row(&mut window, 1);
    select_row(&mut window, 2);
    assert_eq!(window.deliver_table_move(reply), Err(Rejection::Stale));
    for (text, result) in [
        ("3".into(), Ok(false)),
        ("x".repeat(EDITABLE_LIMIT), Err(Rejection::TooLarge)),
        ("x".repeat(EDITABLE_LIMIT + 1), Err(Rejection::TooLarge)),
    ] {
        let reply = window
            .start_table_edit(frame, Replace(text))
            .expect("edit")
            .run(|| false)
            .expect("plan");
        assert_eq!(window.deliver_table_move(reply), result);
    }
    let p = presenter(&mut window);
    assert_eq!(p.draft().expect("unchanged").text(), TEXT);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn table_edits_preserve_projected_record_identity() {
    use crate::presentation::TableEdit::*;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let mut grid = presenter(&mut window).table_mut(id).expect("live grid");
    let request = grid
        .start_order(Order {
            sort: None,
            filter: Some((1, "2".into())),
        })
        .expect("filter");
    grid.accept_order(request.run(|| false).expect("projection"))
        .expect("current order");
    for edit in [Replace("other".into()), AppendRow, AppendColumn] {
        let surface = select_row(&mut window, 4);
        let reply = window
            .start_table_edit(surface, edit)
            .expect("edit")
            .run(|| false)
            .expect("plan");
        assert_eq!(window.deliver_table_move(reply), Ok(true));
        let reply = work(&mut window).execute();
        window.deliver_table(reply);
        let g = presenter(&mut window).table(id).expect("rebuilt");
        assert_eq!(g.file_record(2), Some(4));
        assert_eq!(g.cell_text(4, 1).as_deref(), Some("other"));
        if g.index().records() == 6 {
            assert_eq!(g.file_record(3), Some(5));
        }
        assert!(g.moves_locked());
    }
}

fn structural_edit(window: &mut WindowSessions, edit: crate::presentation::TableEdit) {
    let id = window.active_id().expect("active");
    let surface = presenter(window).table(id).expect("grid").surface_key();
    let reply = window
        .start_table_edit(surface, edit)
        .expect("valid")
        .run(|| false)
        .expect("planned");
    assert_eq!(window.deliver_table_move(reply), Ok(true));
    rebuild(window);
}

fn structural_history(window: &mut WindowSessions, redo: bool) {
    let p = presenter(window);
    let view = p.present();
    let command = if redo {
        let super::super::Content::Source { redo, .. } = view.content else {
            panic!("editor")
        };
        redo
    } else {
        view.undo
    };
    p.activate(command.activation.expect("history"));
    rebuild(window);
}

#[test]
fn table_edit_deleting_either_order_key_retires_both_until_undo() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    for column in [0, 1] {
        let mut window = WindowSessions::new(opened().0);
        let id = window.active_id().expect("tab");
        let mut grid = presenter(&mut window).table_mut(id).expect("grid");
        let order = Order {
            sort: Some((0, Direction::Descending)),
            filter: Some((1, "2".into())),
        };
        let work = grid.start_order(order.clone()).expect("order");
        grid.accept_order(work.run(|| false).expect("project"))
            .expect("accept");
        assert_eq!(grid.display_rows(), 3);
        structural_edit(
            &mut window,
            crate::presentation::TableEdit::DeleteColumn(column),
        );
        for redo in [false, true] {
            let g = presenter(&mut window).table(id).expect("file order");
            assert_eq!(g.order(), None);
            assert_eq!(g.display_rows(), 5);
            assert!((0..5).all(|row| g.file_record(row) == Some(row)));
            if !redo {
                structural_history(&mut window, false);
                let g = presenter(&mut window).table(id).expect("undo");
                assert_eq!(g.order(), Some(&order));
                assert_eq!(g.display_rows(), 3);
                structural_history(&mut window, true);
            }
        }
    }
}

#[test]
fn table_edit_column_history_restores_width_pins_and_projected_order() {
    use crate::presentation::TableEdit::*;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    assert!(grid.column_widths().is_empty());
    grid.set_column_widths(vec![Some(90.), Some(120.)]);
    grid.set_header(true);
    grid.set_requested_pins(1);
    let order = Order {
        sort: Some((1, Direction::Descending)),
        filter: Some((1, "2".into())),
    };
    let request = grid.start_order(order.clone()).expect("sort");
    grid.accept_order(request.run(|| false).expect("order"))
        .expect("live");
    grid.set_selected(Some((3, 1)));
    assert!(
        !presenter(&mut window)
            .file_identity()
            .expect("file")
            .modified
    );
    structural_edit(&mut window, InsertColumn(0));
    let g = presenter(&mut window).table(id).expect("grid");
    assert_eq!(g.selected, Some((0, 0)));
    assert_eq!(g.requested_pins(), 2);
    assert_eq!(g.column_widths(), [None, Some(90.), Some(120.)]);
    assert_eq!(g.order().expect("projection").sort.expect("sort").0, 2);
    assert_eq!(
        g.order()
            .expect("projection")
            .filter
            .as_ref()
            .expect("filter")
            .0,
        2
    );
    structural_edit(&mut window, DeleteColumn(2));
    let g = presenter(&mut window).table(id).expect("grid");
    assert_eq!(g.order(), None);
    assert_eq!(g.column_widths(), [None, Some(90.)]);
    structural_history(&mut window, false);
    let g = presenter(&mut window).table(id).expect("grid");
    assert_eq!(g.display_rows(), 4);
    assert_eq!(g.file_record(2), Some(3));
    assert_eq!(g.column_widths()[2], Some(120.));
    structural_history(&mut window, false);
    let g = presenter(&mut window).table(id).expect("grid");
    assert_eq!(g.requested_pins(), 1);
    assert_eq!(g.column_widths(), [Some(90.), Some(120.)]);
    assert_eq!(g.selected, Some((3, 1)));
    assert_eq!(g.order(), Some(&order));
    assert_eq!(presenter(&mut window).draft().expect("draft").text(), TEXT);
    structural_history(&mut window, true);
    structural_history(&mut window, true);
    assert_eq!(
        presenter(&mut window).table(id).expect("grid").order(),
        None
    );
    structural_history(&mut window, false);
    structural_edit(&mut window, DeleteColumn(1));
    assert_eq!(
        presenter(&mut window)
            .table(id)
            .expect("grid")
            .requested_pins(),
        1
    );
    structural_history(&mut window, false);
    assert_eq!(
        presenter(&mut window)
            .table(id)
            .expect("grid")
            .requested_pins(),
        2
    );
}

#[test]
fn table_edit_row_history_preserves_anchor_and_filtered_neighbors() {
    use crate::presentation::TableEdit::*;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    grid.set_header(true);
    let request = grid
        .start_order(Order {
            sort: Some((1, Direction::Descending)),
            filter: Some((1, "2".into())),
        })
        .expect("order");
    grid.accept_order(request.run(|| false).expect("order"))
        .expect("order");
    let impact = grid.deletion_impact(Some(1), 1)().expect("count all values");
    assert_eq!((impact.row, impact.column, impact.hidden), (2, 5, 1));
    grid.set_selected(Some((1, 1)));
    let surface = grid.surface_key();
    for edit in [
        InsertRow {
            anchor: 0,
            after: false,
        },
        DeleteRow(0),
        DeleteRow(2),
        InsertColumn(3),
        DeleteColumn(2),
    ] {
        assert!(matches!(
            window.start_table_edit(surface, edit),
            Err(Rejection::InvalidRange)
        ));
    }
    let rows = |w: &mut WindowSessions| {
        let g = presenter(w).table(id).expect("grid");
        (0..g.display_rows())
            .map(|r| g.file_record(r).expect("visible row"))
            .collect::<Vec<_>>()
    };
    structural_edit(
        &mut window,
        InsertRow {
            anchor: 1,
            after: true,
        },
    );
    assert_eq!(rows(&mut window), [0, 1, 2, 4, 5]);
    assert_eq!(
        presenter(&mut window).table(id).expect("grid").selected,
        Some((2, 0))
    );
    assert_eq!(
        presenter(&mut window).draft().expect("draft").text(),
        TEXT.replacen("1,2\n", "1,2\n,\n", 1)
    );
    structural_edit(&mut window, DeleteRow(2));
    assert_eq!(rows(&mut window), [0, 1, 3, 4]);
    assert_eq!(
        presenter(&mut window).table(id).expect("grid").selected,
        Some((3, 0))
    );
    structural_history(&mut window, false);
    assert_eq!(rows(&mut window), [0, 1, 2, 4, 5]);
    structural_history(&mut window, false);
    assert_eq!(rows(&mut window), [0, 1, 3, 4]);
    structural_history(&mut window, true);
    assert_eq!(rows(&mut window), [0, 1, 2, 4, 5]);
    structural_history(&mut window, true);
    assert_eq!(rows(&mut window), [0, 1, 3, 4]);
}

#[test]
fn table_edit_sorted_gap_uses_file_anchor_and_pin_line_excludes_new_column() {
    use crate::presentation::TableEdit::*;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    grid.set_header(true);
    grid.set_requested_pins(1);
    grid.set_column_widths(vec![None, Some(91.)]);
    let request = grid
        .start_order(Order {
            sort: Some((1, Direction::Descending)),
            filter: None,
        })
        .expect("sort");
    grid.accept_order(request.run(|| false).expect("order"))
        .expect("live");
    assert_eq!(grid.file_record(1), Some(2));
    structural_edit(
        &mut window,
        InsertRow {
            anchor: 2,
            after: false,
        },
    );
    let g = presenter(&mut window).table(id).expect("rebuilt");
    assert_eq!(g.file_record(1), Some(2));
    assert_eq!(g.file_record(2), Some(3));
    assert_eq!(g.file_record(3), Some(1));
    assert_eq!(g.cell_text(2, 0).as_deref(), Some(""));
    assert_eq!(g.cell_text(3, 0).as_deref(), Some("港\r\n船"));
    structural_edit(&mut window, InsertColumn(1));
    let g = presenter(&mut window).table(id).expect("rebuilt");
    assert_eq!(g.requested_pins(), 1);
    assert_eq!(g.column_widths(), [None, None, Some(91.)]);
    structural_history(&mut window, false);
    structural_history(&mut window, false);
    let g = presenter(&mut window).table(id).expect("restored");
    assert_eq!(g.file_record(1), Some(2));
    assert_eq!(g.column_widths(), [None, Some(91.)]);
    assert_eq!(g.requested_pins(), 1);
}

#[test]
fn table_edit_losing_the_widest_row_retires_order_until_undo() {
    use crate::presentation::TableEdit::DeleteRow;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    let p = presenter(&mut window);
    switch(p);
    let input = p.source_input().expect("source");
    p.insert_source(
        &input,
        Some(0..input.text.encode_utf16().count()),
        "a,b\nx,y,z",
    )
    .expect("ragged source");
    switch(p);
    rebuild(&mut window);
    for order in [
        Order {
            sort: Some((2, Direction::Descending)),
            filter: None,
        },
        Order {
            sort: None,
            filter: Some((2, "z".into())),
        },
    ] {
        let mut grid = presenter(&mut window).table_mut(id).expect("grid");

        let request = grid.start_order(order.clone()).expect("sort");
        grid.accept_order(request.run(|| false).expect("projection"))
            .expect("live");
        assert_eq!(grid.file_record(0), Some(1));
        structural_edit(&mut window, DeleteRow(1));
        for _ in 0..2 {
            let grid = presenter(&mut window).table(id).expect("shrunk");
            assert_eq!(grid.index().columns(), 2);
            assert_eq!(grid.order(), None);
            assert!(!grid.moves_locked());
            assert_eq!(grid.selected.map(|cell| cell.0), Some(0));
            structural_history(&mut window, false);
            let grid = presenter(&mut window).table(id).expect("restored");
            assert_eq!(grid.order(), Some(&order));
            assert_eq!(grid.file_record(0), Some(1));
            assert_eq!(grid.file_record(1), order.filter.is_none().then_some(0));
            structural_history(&mut window, true);
        }
        structural_history(&mut window, false);
    }
}

#[test]
fn table_edit_undo_keeps_replace_on_a_visible_filtered_row() {
    use crate::presentation::TableEdit::Replace;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    select_row(&mut window, 0);
    structural_edit(&mut window, Replace("edited".into()));
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    let order = Order {
        sort: None,
        filter: Some((1, "3".into())),
    };
    let request = grid.start_order(order.clone()).expect("filter");
    grid.accept_order(request.run(|| false).expect("projection"))
        .expect("live");
    structural_history(&mut window, false);
    let grid = presenter(&mut window).table(id).expect("rebuilt");
    assert_eq!(grid.order(), Some(&order));
    assert_eq!(grid.selected, Some((2, 1)));
    structural_edit(&mut window, Replace("visible".into()));
    assert_eq!(
        presenter(&mut window).draft().expect("draft").text(),
        TEXT.replace(",3", ",visible")
    );
}

#[test]
fn range_edit_csv_copy_broadcast_clear_and_exact_history() {
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("tab");
    select_row(&mut window, 4);
    let grid = presenter(&mut window).table(id).expect("grid");
    let data = grid.clipboard((0..5).collect()).expect("mapping");
    let spans = [(2, 0..1), (4, 1..2)];
    assert_eq!(
        data.copy(&spans, || false).expect("tsv"),
        "\"港\r\n船\"\t\n\t2"
    );
    let paste = data
        .paste(&spans, "\"q\t\"\"r\"", || false)
        .expect("scalar");
    assert_eq!(paste.rectangle, None);
    for (change, expected) in [
        (
            paste.edit,
            "\u{feff}a,b\r\n1,2\n\"q\t\"\"r\",3\r1,2\n1,\"q\t\"\"r\"",
        ),
        (
            data.clear(&spans, || false).expect("clear"),
            "\u{feff}a,b\r\n1,2\n\"\",3\r1,2\n1,",
        ),
    ] {
        structural_edit(&mut window, change);
        let p = presenter(&mut window);
        assert_eq!(p.draft().expect("draft").text(), expected);
        assert_eq!(p.table(id).expect("grid").selected, Some((4, 1)));
        structural_history(&mut window, false);
        let p = presenter(&mut window);
        assert_eq!(p.draft().expect("restored").text(), TEXT);
        assert!(p.present().undo.activation.is_none());
    }
}

#[test]
fn range_edit_tsv_sorted_filtered_ragged_paste_and_exact_history() {
    use crate::surface::table::clipboard::Failure;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    const INPUT: &str = "\u{feff}name\tn\tv\r\nx1\t1\t\"a\"\nhidden\t3\tb\rx2\t2\tc";
    const FORMATS: &[Builtin] = &[Builtin::Delimited(&Delimited {
        format: Format {
            id: "tsv",
            extensions: &["tsv"],
        },
        delimiter: b'\t',
        quote: Some(b'"'),
        alternates: b"",
    })];
    let files = Files {
        formats: FORMATS,
        inspect: |_| {
            Inspection::scripted(Script::new(INPUT.len() as u64, |_, _| {
                Ok(INPUT.as_bytes().to_vec())
            }))
        },
        checked: CheckedFiles::Fixture(Fixture {
            probe: |_| Ok(DiskVersion::fixture(INPUT, 0)),
            same_destination: |_, _| unreachable!(),
            same_object: |_, _| unreachable!(),
            create: |_, _| unreachable!(),
            replace: |_, _, _| unreachable!(),
        }),
    };
    let mut window = WindowSessions::new(files.open("sample.tsv".into()).expect("open").into());
    let id = window.active_id().expect("active");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    grid.set_header(true);
    let order = grid
        .start_order(Order {
            sort: Some((1, Direction::Descending)),
            filter: Some((0, "x".into())),
        })
        .expect("order");
    grid.accept_order(order.run(|| false).expect("project"))
        .expect("accept");
    grid.set_selected(Some((3, 2)));
    assert!(grid.clipboard(vec![0, 1, 3]).is_err());
    let data = grid.clipboard(vec![0, 3, 1]).expect("mapping");
    let spans = [(1, 2..3), (2, 1..2)];
    assert_eq!(data.copy(&spans, || false).expect("holes"), "\tc\n1\t");
    assert_eq!(
        data.paste(&spans, "1\t2\t3\t4\r\n5\n6", || false),
        Err(Failure::NoRoom {
            rows: 1,
            columns: 2
        })
    );
    assert_eq!(
        data.clear(&[(0, 0..1)], || false),
        Err(Failure::InvalidRange)
    );
    let paste = data
        .paste(&spans, "9\t\"q\t\"\"s\"\r\n8\n", || false)
        .expect("grid");
    assert_eq!(paste.rectangle, Some((1..3, 1..3)));
    structural_edit(&mut window, paste.edit);
    let p = presenter(&mut window);
    assert_eq!(p.table(id).expect("grid").file_record(1), Some(3));
    assert_eq!(
        p.draft().expect("edited").text(),
        "\u{feff}name\tn\tv\r\nx1\t8\t\"a\"\nhidden\t3\tb\rx2\t9\t\"q\t\"\"s\""
    );
    structural_history(&mut window, false);
    let p = presenter(&mut window);
    assert_eq!(p.draft().expect("restored").text(), INPUT);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn range_edit_refuses_stale_unsafe_hidden_and_read_only_without_history() {
    use crate::{presentation::TableEdit, surface::table::clipboard::Failure};
    use pell_format_tabular::CellValue;
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let (screen, script) = opened();
    let mut window = WindowSessions::new(screen);
    let id = window.active_id().expect("active");
    let surface = select_row(&mut window, 2);
    let grid = presenter(&mut window).table(id).expect("grid");
    let data = grid.clipboard((0..5).collect()).expect("mapping");
    let spans = [(2, 0..2)];
    assert_eq!(data.copy(&spans, || true), Err(Failure::Canceled));
    assert_eq!(
        data.clear(&[(2, 0..2), (2, 1..2)], || false),
        Err(Failure::InvalidRange)
    );
    assert_eq!(
        data.paste(&spans, &"x".repeat(EDITABLE_LIMIT), || false),
        Err(Failure::TooLarge)
    );
    assert_eq!(
        data.paste(&spans, &"\t".repeat(4096), || false),
        Err(Failure::NoRoom {
            rows: 0,
            columns: 4095
        })
    );
    let unsafe_edit = data
        .paste(&spans, "ok\tbad\0text", || false)
        .expect("plan")
        .edit;
    let reply = window
        .start_table_edit(surface, unsafe_edit)
        .expect("edit")
        .run(|| false)
        .expect("plan");
    assert_eq!(window.deliver_table_move(reply), Err(Rejection::RawControl));
    let clear = data.clear(&spans, || false).expect("clear");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    grid.begin_range((2, 1), crate::surface::table::RangeMode::Replace);
    grid.drag_range((2, 0));
    grid.end_range(true);
    assert_eq!(grid.selection_count(), 2);
    let reply = window
        .start_table_edit(surface, clear.clone())
        .expect("edit")
        .run(|| false)
        .expect("plan");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    assert!(grid.escape_range());
    assert_eq!(grid.selected, Some((2, 1)));
    assert_eq!(window.deliver_table_move(reply), Err(Rejection::Stale));
    let reply = window
        .start_table_edit(surface, clear.clone())
        .expect("edit")
        .run(|| false)
        .expect("plan");
    select_row(&mut window, 1);
    select_row(&mut window, 2);
    assert_eq!(window.deliver_table_move(reply), Err(Rejection::Stale));
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    let order = grid
        .start_order(Order {
            sort: None,
            filter: Some((1, "2".into())),
        })
        .expect("order");
    grid.accept_order(order.run(|| false).expect("project"))
        .expect("accept");
    grid.set_selected(Some((1, 1)));
    let surface = grid.surface_key();
    let mixed = TableEdit::ReplaceCells(vec![
        CellValue {
            record: 1,
            column: 1,
            text: "ok".into(),
        },
        CellValue {
            record: 2,
            column: 1,
            text: "hidden".into(),
        },
    ]);
    let reply = window
        .start_table_edit(surface, mixed)
        .expect("edit")
        .run(|| false)
        .expect("plan");
    assert_eq!(
        window.deliver_table_move(reply),
        Err(Rejection::InvalidRange)
    );
    let p = presenter(&mut window);
    assert_eq!(p.draft().expect("unchanged").text(), TEXT);
    assert!(p.present().undo.activation.is_none());

    let mut inspection = Inspection::scripted(script)
        .with_path("sample.csv".into())
        .with_formats(TYPES);
    let read = inspection.take_read().expect("read");
    assert!(inspection.deliver(read.execute()));
    let id = window.replace_active(Screen::Inspection(inspection));
    let Some(Screen::Inspection(p)) = window.active_mut() else {
        unreachable!()
    };
    let mut grid = p.table_mut(id).expect("grid");
    grid.set_selected(Some((2, 1)));
    let data = grid.clipboard((0..5).collect()).expect("mapping");
    assert_eq!(data.copy(&spans, || false).expect("tsv"), "\"港\r\n船\"\t3");
    let surface = grid.surface_key();
    assert!(matches!(
        window.start_table_edit(surface, clear),
        Err(Rejection::Unavailable)
    ));
}

#[test]
fn range_sort_rechecks_retained_projection_across_edits_history_and_heading_changes() {
    use crate::presentation::{TableEdit::Replace, table_tools::Choices};
    let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
    let mut window = WindowSessions::new(opened().0);
    let id = window.active_id().expect("active");
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    grid.set_header(true);
    grid.set_selected(Some((0, 1)));
    let mut choices = Choices::new(&grid);
    let reply = choices
        .cycle_sort(&mut grid, 1)
        .expect("ascending")
        .run(|| false)
        .expect("reply");
    grid.accept_order(reply).expect("accept");
    assert_eq!(grid.file_record(1), Some(1));

    // Record zero has the last ordinary rank. Ignore its edited key only
    // while it is a heading, even when toggling without a rebuild.
    structural_edit(&mut window, Replace("0".into()));
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    assert!(!grid.sort_stale());
    grid.set_header(false);
    assert!(grid.sort_stale());
    grid.set_header(true);
    grid.set_selected(Some((1, 1)));
    structural_edit(&mut window, Replace("1".into()));
    assert!(
        !presenter(&mut window)
            .table(id)
            .expect("ordered")
            .sort_stale()
    );
    let grid = presenter(&mut window).table(id).expect("grid");
    let data = grid.clipboard(vec![0, 1, 3, 4, 2]).expect("mapping");
    let edit = data
        .clear(&[(1, 1..2), (2, 1..2)], || false)
        .expect("clear");
    let surface = grid.surface_key();
    let reply = window
        .start_table_edit(surface, edit)
        .expect("edit")
        .run(|| false)
        .expect("plan");
    assert_eq!(window.deliver_table_move(reply), Ok(true));
    let job = work(&mut window);
    assert!(job.requires_background());
    assert_eq!(window.deliver_table(job.execute()), Accepted::Visible);
    let grid = presenter(&mut window).table(id).expect("grid");
    assert!(grid.sort_stale());
    assert_eq!(grid.file_record(1), Some(1));
    structural_history(&mut window, false);
    assert!(!presenter(&mut window).table(id).expect("undo").sort_stale());
    structural_history(&mut window, true);
    let mut grid = presenter(&mut window).table_mut(id).expect("grid");
    assert!(grid.sort_stale());
    let mut choices = Choices::new(&grid);
    for (direction, first) in [
        (Some(Direction::Ascending), 4),
        (Some(Direction::Descending), 2),
        (None, 1),
    ] {
        assert_eq!(grid.next_sort(1), direction);
        let reply = choices
            .cycle_sort(&mut grid, 1)
            .expect("cycle")
            .run(|| false)
            .expect("reply");
        grid.accept_order(reply).expect("current");
        assert_eq!(choices.direction, direction);
        assert!(!grid.sort_stale());
        assert_eq!(grid.file_record(1), Some(first));
        assert_eq!(grid.selected, Some((1, 1)));
    }
}
