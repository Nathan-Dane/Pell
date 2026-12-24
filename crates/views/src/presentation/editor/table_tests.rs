use super::*;
use crate::{
    presentation::{
        Inspection,
        files::{CheckedFiles, DiskVersion, Files},
    },
    surface::{
        Builtin,
        table::{Accepted, TABLE_JOB_TEST, TableWork},
    },
    window::{Screen, WindowSessions},
};
use pell_actions::{
    Edit,
    files::{Fixture, Script},
};
use pell_format_core::Format;
use pell_format_tabular::Delimited;

const TEXT: &str = "\u{feff}a,b\r\n1,2";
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
