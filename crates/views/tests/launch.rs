use pell_views::{
    CloseStep,
    operations::{ClosePoll, CloseScope, FileLifecycle, OpenResult, OpenWork},
    presentation::{
        Inspection, ReadError, SourcePage, SourceSpan,
        files::{CheckedFiles, Files},
    },
    window::WindowSessions,
};
use std::path::Path;

const FILES: Files = Files {
    formats: &[],
    inspect: |path| {
        Inspection::new(move |_| {
            if path == Path::new("missing") {
                return Err(ReadError::Failed);
            }
            Ok(SourcePage {
                offset: 0,
                more: false,
                spans: vec![SourceSpan::Text("note".into())],
                editable: None,
            })
        })
    },
    checked: CheckedFiles::CreateOnly(|_, _| panic!("unexpected write")),
};

fn start(sessions: &mut WindowSessions, path: &str) -> (u64, OpenWork) {
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = flow
        .open_path(sessions.file_source(), path.into())
        .expect("open job");
    (
        flow.generation(),
        sessions.start_open(&mut flow, job).expect("admitted read"),
    )
}

#[test]
fn cancel_leaves_a_sibling_open_eligible_and_ignores_late_success_or_failure() {
    for name in ["note", "missing"] {
        let mut sessions = WindowSessions::empty();
        let (generation, launch) = start(&mut sessions, name);
        let (_, other) = start(&mut sessions, "other");
        let reply = launch.execute(FILES);
        assert!(sessions.cancel_open(generation));
        assert!(!sessions.cancel_open(generation));
        assert_eq!(reply.generation(), generation);
        assert!(matches!(sessions.finish_open(reply), OpenResult::Ignore));
        assert!(sessions.active().is_none());
        assert!(matches!(
            sessions.finish_open(other.execute(FILES)),
            OpenResult::Opened(_, true)
        ));
    }
}

#[test]
fn failure_leaves_no_document_and_close_retires_the_pending_read() {
    let mut sessions = WindowSessions::empty();
    let (generation, missing) = start(&mut sessions, "missing");
    let failed = missing.execute(FILES);
    assert!(!failed.succeeded());
    assert!(
        matches!(sessions.finish_open(failed), OpenResult::Failed(path, _) if path == Path::new("missing"))
    );
    assert!(!sessions.cancel_open(generation));
    assert!(!sessions.opening());
    assert!(sessions.active().is_none());
    let (generation, pending) = start(&mut sessions, "note");
    let held = pending.execute(FILES);
    assert!(held.succeeded());
    let now = std::time::Instant::now();
    let check = sessions
        .begin_close_check(CloseScope::Window, now)
        .expect("close");
    assert!(matches!(
        sessions.poll_close_check(check, now),
        ClosePoll::Ready
    ));
    assert_eq!(sessions.finish_close(), CloseStep::Window);
    assert!(!sessions.cancel_open(generation));
    assert!(matches!(sessions.finish_open(held), OpenResult::Ignore));
}

#[test]
fn a_held_reply_still_checks_for_a_competing_open_before_installing() {
    for name in ["note", "other"] {
        let mut sessions = WindowSessions::empty();
        let (_, initial) = start(&mut sessions, "note");
        let held = initial.execute(FILES);
        assert!(held.succeeded());
        let (_, competing) = start(&mut sessions, name);
        let OpenResult::Opened(first, true) = sessions.finish_open(competing.execute(FILES)) else {
            panic!("first arrival");
        };
        let active = sessions.add(first.into());
        let OpenResult::Retry(work) = sessions.finish_open(held) else {
            panic!("changed targets require revalidation");
        };
        let result = sessions.finish_open(work.execute(Files {
            inspect: |_| panic!("must reuse the held read"),
            ..FILES
        }));
        match result {
            OpenResult::Activate(id, false) if name == "note" => assert_eq!(id, active),
            OpenResult::Opened(item, false) if name == "other" => {
                sessions.add_background(item.into());
            }
            _ => panic!("late launch must respect ownership and focus"),
        }
        assert_eq!(sessions.active_id(), Some(active));
        assert_eq!(sessions.count(), if name == "note" { 1 } else { 2 });
    }
}

#[test]
fn losing_cancelled_workers_returns_each_slot_without_reporting_failure() {
    let mut sessions = WindowSessions::empty();
    for _ in 0..10 {
        let (generation, work) = start(&mut sessions, "note");
        assert!(sessions.cancel_open(generation));
        drop(work);
        assert!(matches!(
            sessions.fail_open(generation, "note".into()),
            OpenResult::Ignore
        ));
    }
    assert!(!sessions.opening());
}
