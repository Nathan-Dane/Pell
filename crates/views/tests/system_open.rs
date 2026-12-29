use pell_views::{
    operations::{
        ClosePoll, CloseScope, FileCompletion, FileLifecycle, FileSource, OpenResult, OpenWork,
    },
    presentation::{
        Inspection, Presenter, ReadError, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files},
    },
    window::{Screen, WindowSessions},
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
                editable: Some((b"", "note".into())),
            })
        })
    },
    checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
        same_destination: |a, b| Ok(a.as_os_str().eq_ignore_ascii_case(b.as_os_str())),
        same_object: |_, _| Ok(false),
        probe: |_| Ok(DiskVersion::fixture("note", 1)),
        create: |_, _| panic!("unexpected create"),
        replace: |_, _, (prefix, content)| {
            let mut text = prefix.to_owned();
            text.extend(content.chunks(0..content.len_bytes()).expect("draft"));
            Ok(DiskVersion::fixture(text, 2))
        },
    }),
};

fn submit(sessions: &mut WindowSessions, work: OpenWork, files: Files) {
    assert!(sessions.stage_system_reply(work.execute(files)).is_none());
}

fn next(sessions: &mut WindowSessions) -> OpenResult {
    loop {
        match sessions.next_system_result().expect("ready reply").1 {
            OpenResult::Retry(work) => submit(
                sessions,
                work,
                Files {
                    inspect: |_| panic!("ownership retry reread the document"),
                    ..FILES
                },
            ),
            result => return result,
        }
    }
}

fn begin_close(sessions: &mut WindowSessions) {
    let now = std::time::Instant::now();
    let check = sessions
        .begin_close_check(CloseScope::Window, now)
        .expect("close");
    loop {
        match sessions.poll_close_check(check, now) {
            ClosePoll::Ready => return,
            ClosePoll::Work(read) => {
                assert!(sessions.deliver_close_check(read.execute(FILES), now))
            }
            _ => panic!("synchronous close should finish"),
        }
    }
}

#[test]
fn twelve_paths_keep_order_across_saturation_reversed_workers_failure_and_aliases() {
    let mut sessions = WindowSessions::empty();
    let names = [
        "a", "missing", "b", "A", "c", "d", "e", "f", "g", "h", "i", "a",
    ];
    for name in names {
        assert!(sessions.queue_system_open(name.into()));
    }
    for count in [8, 4] {
        let work: Vec<_> = std::iter::from_fn(|| sessions.start_system_open()).collect();
        assert_eq!(work.len(), count);
        for (index, job) in work.into_iter().rev().enumerate() {
            submit(&mut sessions, job, FILES);
            if index + 1 < count {
                assert!(sessions.next_system_result().is_none());
            }
        }
        for _ in 0..count {
            match next(&mut sessions) {
                OpenResult::Failed(path, _) => assert_eq!(path, Path::new("missing")),
                OpenResult::Opened(item, focus) => {
                    assert_eq!(focus, sessions.active().is_none());
                    if focus {
                        sessions.add(item.into());
                    } else {
                        sessions.add_background(item.into());
                    }
                }
                OpenResult::Activate(id, false) => assert_eq!(Some(id), sessions.active_id()),
                _ => panic!("unexpected delivery"),
            }
        }
    }
    let paths = sessions
        .items()
        .map(|(_, screen)| screen.path().expect("file"))
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        ["a", "b", "c", "d", "e", "f", "g", "h", "i"].map(std::path::PathBuf::from)
    );
    assert!(!sessions.opening());
}

fn type_letter(sessions: &mut WindowSessions) {
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("editor")
    };
    p.insert_source(&p.source_input().expect("input"), None, "x")
        .expect("type");
}

#[test]
fn only_the_latest_unchanged_source_can_take_focus() {
    for edit in [false, true] {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        assert!(sessions.queue_system_open("first".into()));
        assert!(sessions.queue_system_open("second".into()));
        let first = sessions.start_system_open().expect("first");
        let second = sessions.start_system_open().expect("second");
        submit(&mut sessions, second, FILES);
        if edit {
            type_letter(&mut sessions);
        }
        submit(&mut sessions, first, FILES);
        let OpenResult::Opened(item, false) = next(&mut sessions) else {
            panic!("background")
        };
        sessions.add_background(item.into());
        assert!(matches!(next(&mut sessions), OpenResult::Opened(_, focus) if focus != edit));
        assert_eq!(sessions.active().expect("note").dirty(), edit);
    }
}

#[test]
fn requests_wait_through_save_and_close_without_recapturing_focus() {
    let item = FILES.open("note".into()).expect("note");
    let mut sessions = WindowSessions::new(item.into());
    type_letter(&mut sessions);
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let FileSource::Document(p) = sessions.file_source() else {
        panic!("editor")
    };
    let job = flow.start_save(FileSource::Document(p)).expect("save");
    let write = sessions.start_write(&mut flow, job).expect("writer");
    assert!(sessions.queue_system_open("during save".into()));
    assert!(sessions.start_system_open().is_none());
    type_letter(&mut sessions);
    assert!(matches!(
        sessions.deliver_write(&mut flow, write.execute(FILES)),
        Some((_, FileCompletion::Saved))
    ));
    let work = sessions.start_system_open().expect("released");
    submit(&mut sessions, work, FILES);
    assert!(matches!(next(&mut sessions), OpenResult::Opened(_, false)));
    begin_close(&mut sessions);
    assert!(sessions.queue_system_open("during close".into()));
    assert!(sessions.start_system_open().is_none());
    assert!(sessions.cancel_close().is_some());
    let work = sessions.start_system_open().expect("cancelled close");
    submit(&mut sessions, work, FILES);
    assert!(matches!(next(&mut sessions), OpenResult::Opened(_, true)));
}

#[test]
fn abandoned_workers_charge_capacity_without_blocking_a_new_batch_after_cancel() {
    let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
    type_letter(&mut sessions);
    for name in ["slow", "ready"] {
        assert!(sessions.queue_system_open(name.into()));
    }
    let late = sessions.start_system_open().expect("slow");
    let ready = sessions.start_system_open().expect("ready");
    submit(&mut sessions, ready, FILES);
    begin_close(&mut sessions);
    for index in 0..8 {
        assert!(sessions.queue_system_open(index.to_string().into()));
    }
    assert!(sessions.start_system_open().is_none());
    assert!(sessions.cancel_close().is_some());
    let mut jobs = Vec::new();
    while let Some(work) = sessions.start_system_open() {
        jobs.push(work);
    }
    assert_eq!(jobs.len(), 7);
    submit(&mut sessions, jobs.remove(0), FILES);
    assert!(matches!(next(&mut sessions), OpenResult::Opened(_, false)));
    let late = sessions
        .stage_system_reply(late.execute(FILES))
        .expect("retired generation");
    assert!(matches!(sessions.finish_open(late), OpenResult::Ignore));
    assert!(sessions.start_system_open().is_some());
}

#[test]
fn cancel_window_close_restores_earlier_paths_before_new_requests() {
    let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
    type_letter(&mut sessions);
    for index in 0..12 {
        assert!(sessions.queue_system_open(index.to_string().into()));
    }
    let late: Vec<_> = std::iter::from_fn(|| sessions.start_system_open()).collect();
    assert_eq!(late.len(), 8);
    begin_close(&mut sessions);
    assert!(sessions.queue_system_open("fresh".into()));
    assert!(sessions.start_system_open().is_none());
    assert!(sessions.cancel_close().is_some());
    assert!(sessions.start_system_open().is_none());

    let mut resumed = Vec::new();
    for work in late {
        let reply = sessions
            .stage_system_reply(work.execute(FILES))
            .expect("abandoned read");
        assert!(matches!(sessions.finish_open(reply), OpenResult::Ignore));
        resumed.push(sessions.start_system_open().expect("one free slot"));
        assert!(sessions.start_system_open().is_none());
        assert!(sessions.next_system_result().is_none());
    }
    for work in resumed.into_iter().rev() {
        submit(&mut sessions, work, FILES);
    }
    for index in 0..12 {
        if index >= 8 {
            let work = sessions.start_system_open().expect("waiting path");
            submit(&mut sessions, work, FILES);
        }
        let OpenResult::Opened(item, false) = next(&mut sessions) else {
            panic!("earlier path must open in the background");
        };
        let screen = Screen::from(item);
        assert_eq!(screen.path(), Some(index.to_string().into()));
    }
    let fresh = sessions.start_system_open().expect("fresh");
    let reply = fresh.execute(FILES);
    assert_eq!(reply.path(), Path::new("fresh"));
    assert!(sessions.stage_system_reply(reply).is_none());
    assert!(matches!(next(&mut sessions), OpenResult::Opened(_, true)));
    assert!(sessions.start_system_open().is_none());
    assert!(sessions.next_system_result().is_none());
    assert!(sessions.active().expect("original note").dirty());
    assert!(!sessions.opening());
}
