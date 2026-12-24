use pell_views::{
    CloseStep,
    operations::{FileKind, FileLifecycle, OpenResult, OpenWork, PickerCompletion},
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
    let source = sessions.file_source();
    let picker = flow
        .start_picker(FileKind::Open, source)
        .expect("open picker");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, source, Ok::<_, ()>(Some(path.into())))
    else {
        panic!("expected an open job");
    };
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
        assert!(sessions.cancel_open(generation));
        assert!(!sessions.cancel_open(generation));
        let reply = launch.execute(FILES);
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
    assert!(
        matches!(sessions.finish_open(missing.execute(FILES)), OpenResult::Failed(path, _) if path == Path::new("missing"))
    );
    assert!(!sessions.cancel_open(generation));
    assert!(!sessions.opening());
    assert!(sessions.active().is_none());
    let (generation, pending) = start(&mut sessions, "note");
    sessions.begin_window_close();
    assert_eq!(sessions.finish_close(), CloseStep::Window);
    assert!(!sessions.cancel_open(generation));
    assert!(matches!(
        sessions.finish_open(pending.execute(FILES)),
        OpenResult::Ignore
    ));
}
