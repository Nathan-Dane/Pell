//! Exercise the host's mount and write policies with actual close decisions.
use super::Notices;
use crate::desktop::Mount;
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

fn mount(sessions: &mut WindowSessions, notices: &mut Notices, id: OpenId, reason: Mount) {
    reason.before_switch(sessions, id);
    if sessions.active_id() != Some(id) {
        assert!(sessions.activate(id));
    }
    reason.finish(notices);
}

fn cancel(sessions: &mut WindowSessions, notices: &mut Notices, decision: Decision) {
    let request = decision.request();
    assert!(matches!(
        sessions.answer_decision(decision, request, CloseAnswer::Cancel),
        Transition::Stay
    ));
    if let Some(origin) = sessions.cancel_close() {
        mount(sessions, notices, origin, Mount::CancelClose);
    }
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
fn window_close_asks_about_a_missing_parked_file_without_a_prior_comparison() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pell-parked-{}-{unique}", std::process::id()));
    fs::create_dir(&dir).expect("new directory");
    let dir = dir.canonicalize().expect("folder");
    let front = dir.join("front.txt");
    let parked = dir.join("parked.txt");
    fs::write(&front, "front").expect("front note");
    fs::write(&parked, "parked").expect("parked note");
    let files = Files::native(&[]);
    let mut sessions = WindowSessions::new(files.open(front).expect("front").into());
    let id = sessions.add_background(files.open(parked.clone()).expect("parked").into());
    fs::remove_file(&parked).expect("remove only the parked file");

    sessions.begin_window_close();
    assert!(matches!(
        Decision::start(editor(&mut sessions), Continuation::Close),
        Transition::Proceed(Continuation::Close)
    ));
    let step = sessions.finish_close();
    fs::remove_dir_all(dir).expect("remove fixtures");
    assert_eq!(step, CloseStep::Review(id));
    mount(&mut sessions, &mut Notices::default(), id, Mount::Automatic);
    let request = prompt(&mut sessions).request();
    assert!(!request.has_edits());
    let (_, _, path) = editor(&mut sessions)
        .close_item(&request)
        .expect("question");
    assert_eq!(path, Some(parked.as_path()));
}

#[test]
fn cancel_close_preserves_focus_only_for_an_unchanged_automatic_restore() {
    for window in [false, true] {
        for (edit_after, choose_again) in [(false, false), (true, false), (false, true)] {
            let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
            let mut notices = Notices::default();
            edit(editor(&mut sessions));
            if window {
                sessions.begin_window_close();
            } else {
                sessions.begin_tab_close();
            }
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
                mount(&mut sessions, &mut notices, id, Mount::Choose);
                assert!(notices.as_ref().is_none());
            }
            assert_eq!(delivery_focus(&mut sessions), !edit_after && !choose_again);
        }
    }
}

#[test]
fn replacement_notice_survives_a_child_save_and_only_an_exact_cancel_releases_focus() {
    let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
    edit(editor(&mut sessions));
    let old = prompt(&mut sessions);
    let stale = old.request();
    assert!(matches!(
        sessions.answer_decision(old, stale, CloseAnswer::Cancel),
        Transition::Stay
    ));
    let Transition::Confirm(replace) = Decision::start(editor(&mut sessions), Continuation::New)
    else {
        panic!("replace dirty note")
    };
    let mut flow = FileLifecycle::default();
    flow.set_decision(replace);
    let mut notices = Notices::default();
    notices.refuse();
    notices.start_job(&flow);
    assert!(notices.as_ref().is_some());
    assert!(sessions.queue_system_open("Cargo.toml".into()));
    let replace = flow.take_decision().expect("replacement");
    let Transition::Confirm(replace) =
        sessions.answer_decision(replace, stale, CloseAnswer::Cancel)
    else {
        panic!("stale answer changed the decision")
    };
    let current = replace.request();
    assert!(matches!(
        sessions.answer_decision(replace, current, CloseAnswer::Cancel),
        Transition::Stay
    ));
    assert!(delivery_focus(&mut sessions));
    notices.start_job(&flow);
    assert!(notices.as_ref().is_none());
}

#[derive(Clone, Copy)]
enum Action {
    Discard,
    Save,
    Conflict,
}

fn answer_first(
    sessions: &mut WindowSessions,
    notices: &mut Notices,
    first: Decision,
    action: Action,
    path: &std::path::Path,
) {
    if matches!(action, Action::Discard) {
        let request = first.request();
        assert!(matches!(
            sessions.answer_decision(first, request, CloseAnswer::Discard),
            Transition::Proceed(Continuation::Close)
        ));
        return;
    }
    let mut flow = FileLifecycle::default();
    flow.set_decision(first);
    let job = flow.start_save(sessions.file_source()).expect("save");
    notices.start_job(&flow);
    let work = sessions.start_write(&mut flow, job).expect("write");
    if matches!(action, Action::Conflict) {
        fs::write(path, "changed elsewhere").expect("external edit");
    }
    let (_, result) = sessions
        .deliver_write(&mut flow, work.execute(Files::native(&[])))
        .expect("receipt");
    if matches!(action, Action::Conflict) {
        assert!(matches!(result, FileCompletion::Failed));
        cancel(sessions, notices, flow.take_decision().expect("prompt"));
    } else {
        assert!(matches!(
            result,
            FileCompletion::Proceed(Continuation::Close)
        ));
    }
}

#[test]
fn close_notice_survives_discard_save_and_failed_save_with_a_successor_or_empty_window() {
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
    for (window, successor) in [(true, true), (false, true), (false, false)] {
        for action in [Action::Discard, Action::Save, Action::Conflict] {
            fs::write(&path, "original").expect("first file");
            let mut sessions = WindowSessions::empty();
            if successor {
                sessions.add(Screen::Example(Presenter::untitled()));
                edit(editor(&mut sessions));
            }
            let origin = sessions.add(files.open(path.clone()).expect("first").into());
            edit(editor(&mut sessions));
            if window {
                sessions.begin_window_close();
            } else {
                sessions.begin_tab_close();
            }
            let first = prompt(&mut sessions);
            let mut notices = Notices::default();
            notices.refuse();
            assert!(sessions.queue_system_open(fresh.clone()));
            answer_first(&mut sessions, &mut notices, first, action, &path);
            let conflict = matches!(action, Action::Conflict);
            if conflict {
                assert_eq!(sessions.active_id(), Some(origin));
            } else if window {
                let CloseStep::Review(next) = sessions.finish_close() else {
                    panic!("second dirty note")
                };
                mount(&mut sessions, &mut notices, next, Mount::Automatic);
                let second = prompt(&mut sessions);
                cancel(&mut sessions, &mut notices, second);
                assert_eq!(sessions.active_id(), Some(origin));
            } else {
                assert_eq!(sessions.finish_close(), CloseStep::Removed(origin));
                assert_eq!(sessions.active_id().is_some(), successor);
                Mount::Automatic.finish(&mut notices);
            }
            assert!(notices.as_ref().is_some());
            let empty = sessions.active().is_none();
            assert_eq!(delivery_focus(&mut sessions), empty);
        }
    }
    fs::remove_dir_all(dir).expect("remove fixtures");
}

#[cfg(windows)]
mod native {
    use super::*;
    use gpui::{Context, Window};
    use pell_views::presentation::files::{Opened, labels};
    use std::{cell::Cell, path::Path, rc::Rc};

    fn check_host(
        check: impl FnOnce(&mut crate::Host, &mut Window, &mut Context<crate::Host>, &Path) + 'static,
    ) {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pell-close-check-{}-{unique}", std::process::id()));
        fs::create_dir(&dir).expect("new directory");
        let path = dir.canonicalize().expect("folder").join("note.txt");
        fs::write(&path, "original").expect("note");
        let files = Files::native(&[]);
        let mut sessions = WindowSessions::new(files.open(path.clone()).expect("note").into());
        edit(editor(&mut sessions));
        let completed = Rc::new(Cell::new(false));
        let done = completed.clone();
        let title = "Close checks";
        pell_platform::run(title, move |window, cx| {
            let mut host =
                crate::build_host(title, sessions, Some((files, None)), None)(window, cx);
            check(&mut host, window, cx, &path);
            window.defer(cx, move |_, cx| {
                done.set(true);
                cx.quit();
            });
            host
        });
        fs::remove_dir_all(dir).expect("remove fixtures");
        assert!(completed.get());
    }

    #[test]
    #[ignore = "requires a Windows desktop session"]
    fn a_missing_comparison_after_cancel_waits_for_the_mark_to_commit() {
        check_host(|host, window, cx, path| {
            host.sessions.begin_window_close();
            let d = prompt(&mut host.sessions);
            let request = d.request();
            let flow = &mut host.file_lifecycle;
            flow.set_decision(d);
            let job = flow.start_save(host.sessions.file_source()).expect("save");
            let work = host.sessions.start_write(flow, job).expect("writer");
            assert!(matches!(
                flow.answer_leave(&mut host.sessions, request, CloseAnswer::Cancel),
                Some(Transition::Stay)
            ));
            let p = editor(&mut host.sessions);
            p.mark_source(&p.source_capture().expect("target"), Some(0..1), "日", None)
                .expect("compose");
            let marked = p.source_capture().expect("mark");
            fs::remove_file(path).expect("missing");
            host.file_result(work.execute(Files::native(&[])), window, cx);
            assert!(editor(&mut host.sessions).original_unavailable());
            assert!(host.panel.is_none());
            assert_eq!(host.background_file_feedback(), Some(labels::FILE_MISSING));
            let palette = crate::window_palette(window);
            assert!(host.save_review(palette, window, cx).is_none());
            let p = editor(&mut host.sessions);
            assert!(p.source_input().expect("mark").marked.is_some());
            p.unmark_source(&marked).expect("commit");
            assert!(host.save_review(palette, window, cx).is_some());
            assert!(
                host.file_review_focus()
                    .is_some_and(|focus| focus.is_focused(window))
            );
            assert_eq!(
                editor(&mut host.sessions)
                    .source_input()
                    .expect("text")
                    .text,
                "日original"
            );
        });
    }

    #[test]
    #[ignore = "requires a Windows desktop session"]
    fn stale_discard_returns_to_the_changed_tab_and_explains_once() {
        check_host(|host, window, cx, path| {
            let first = host.sessions.active_id().expect("first");
            let mut second = Presenter::untitled();
            edit(&mut second);
            host.add_background_document(Opened::Editable(second));
            let work = host.sessions.start_recheck().expect("comparison");
            fs::remove_file(path).expect("missing");
            let reply = work.execute(Files::native(&[]));
            host.sessions.begin_window_close();
            let d = prompt(&mut host.sessions);
            let request = d.request();
            assert!(matches!(
                host.sessions
                    .answer_decision(d, request, CloseAnswer::Discard),
                Transition::Proceed(Continuation::Close)
            ));
            host.finish_desktop_close(window, cx);
            assert_ne!(host.sessions.active_id(), Some(first));
            assert!(host.sessions.finish_recheck(reply));
            let request = host.file_lifecycle.decision().expect("second").request();
            assert!(matches!(
                host.file_lifecycle
                    .answer_leave(&mut host.sessions, request, CloseAnswer::Discard),
                Some(Transition::Proceed(Continuation::Close))
            ));
            host.dialog = None;
            host.finish_desktop_close(window, cx);
            assert_eq!(host.sessions.count(), 2);
            assert_eq!(host.sessions.active_id(), Some(first));
            assert_eq!(
                host.file_messages(None)
                    .filter(|m| &*m.text
                        == "This note changed while you were closing. Close again to check it.")
                    .count(),
                1
            );
            assert_eq!(
                editor(&mut host.sessions)
                    .source_input()
                    .expect("text")
                    .text,
                "xoriginal"
            );
            assert!(host.sessions.items().all(|(_, screen)| screen.dirty()));
        });
    }
}
