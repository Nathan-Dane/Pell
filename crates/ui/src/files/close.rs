//! Exercise the host's mount and write policies with actual close decisions.
use super::Notices;
use crate::desktop::TabSwitch;
use pell_views::{
    CloseStep,
    operations::{
        Continuation, Decision, FileCompletion, FileLifecycle, OpenId, OpenResult, Transition,
    },
    presentation::{CloseAnswer, Presenter, files::Files},
    window::{Screen, WindowSessions},
};
use std::fs;

fn editor(sessions: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("editor")
    };
    p
}

fn edit(p: &mut Presenter) {
    p.insert_source(&p.source_input().expect("input"), None, "x")
        .expect("edit");
}

fn prompt(sessions: &mut WindowSessions) -> Decision {
    let Transition::Confirm(decision) = Decision::start(editor(sessions), Continuation::Close)
    else {
        panic!("dirty note")
    };
    decision
}

fn mount(sessions: &mut WindowSessions, notices: &mut Notices, id: OpenId, reason: TabSwitch) {
    let pending = reason.prepare(sessions, id, notices);
    if sessions.active_id() != Some(id) {
        assert!(sessions.activate(id));
    }
    notices.replace(None);
    notices.restore_after_mount(pending);
}

fn cancel(sessions: &mut WindowSessions, notices: &mut Notices, decision: Decision) {
    let request = decision.request();
    assert!(matches!(
        decision.answer(editor(sessions), request, CloseAnswer::Cancel),
        Transition::Stay
    ));
    let origin = sessions.cancel_close().expect("window close");
    mount(sessions, notices, origin, TabSwitch::CancelClose);
}

fn delivery_focus(sessions: &mut WindowSessions) -> bool {
    let work = sessions.start_system_open().expect("resumed");
    let reply = work.execute(Files::native(&[]));
    assert!(sessions.stage_system_reply(reply).is_none());
    let Some((_, OpenResult::Opened(_, focus))) = sessions.next_system_result() else {
        panic!("expected file")
    };
    focus
}

#[test]
fn cancel_close_preserves_focus_only_for_an_unchanged_automatic_restore() {
    for (edit_after, choose_again) in [(false, false), (true, false), (false, true)] {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let mut notices = Notices::default();
        edit(editor(&mut sessions));
        sessions.begin_window_close();
        let decision = prompt(&mut sessions);
        assert!(sessions.queue_system_open("Cargo.toml".into()));
        notices.refuse();
        cancel(&mut sessions, &mut notices, decision);
        assert!(notices.as_ref().is_some());
        if edit_after {
            edit(editor(&mut sessions));
        }
        if choose_again {
            let id = sessions.active_id().expect("original");
            mount(&mut sessions, &mut notices, id, TabSwitch::Choose);
            assert!(notices.as_ref().is_none());
        }
        assert_eq!(delivery_focus(&mut sessions), !edit_after && !choose_again);
    }
}

#[test]
fn close_notice_survives_discard_save_and_failed_save_until_cancel() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pell-close-{}-{unique}", std::process::id()));
    fs::create_dir(&dir).expect("new directory");
    let dir = dir.canonicalize().expect("resolved directory");
    let path = dir.join("first.txt");
    let fresh = dir.join("fresh.txt");
    fs::write(&fresh, "fresh").expect("fresh file");
    let files = Files::native(&[]);
    for (save, conflict) in [(false, false), (true, false), (true, true)] {
        fs::write(&path, "original").expect("first file");
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        edit(editor(&mut sessions));
        let origin = sessions.add(files.open(path.clone()).expect("first").into());
        edit(editor(&mut sessions));
        sessions.begin_window_close();
        let first = prompt(&mut sessions);
        let mut notices = Notices::default();
        notices.refuse();
        assert!(sessions.queue_system_open(fresh.clone()));
        if save {
            let mut flow = FileLifecycle::default();
            flow.set_decision(first);
            let job = flow.start_save(sessions.file_source()).expect("save");
            notices.start_job(&flow);
            let work = sessions.start_write(&mut flow, job).expect("write");
            if conflict {
                fs::write(&path, "changed elsewhere").expect("external edit");
            }
            let (_, result) = sessions
                .deliver_write(&mut flow, work.execute(files))
                .expect("receipt");
            if conflict {
                assert!(matches!(result, FileCompletion::Failed));
                cancel(
                    &mut sessions,
                    &mut notices,
                    flow.take_decision().expect("prompt"),
                );
            } else {
                assert!(matches!(
                    result,
                    FileCompletion::Proceed(Continuation::Close)
                ));
            }
        } else {
            let request = first.request();
            assert!(matches!(
                first.answer(editor(&mut sessions), request, CloseAnswer::Discard),
                Transition::Proceed(Continuation::Close)
            ));
        }
        if !conflict {
            let CloseStep::Review(next) = sessions.finish_close() else {
                panic!("second dirty note")
            };
            mount(&mut sessions, &mut notices, next, TabSwitch::ReviewClose);
            let second = prompt(&mut sessions);
            cancel(&mut sessions, &mut notices, second);
        }
        assert_eq!(sessions.active_id(), Some(origin));
        assert!(notices.as_ref().is_some());
        assert!(!delivery_focus(&mut sessions));
    }
    fs::remove_dir_all(dir).expect("remove fixtures");
}
