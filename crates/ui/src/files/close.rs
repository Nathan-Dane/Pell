//! Exercise the host's mount and write policies with actual close decisions.
use super::Notices;
use crate::close::{Checking, checked_close, explain_refusal, refusal_owner};
use crate::desktop::Mount;
use pell_views::operations::{ClosePoll, CloseRefusal, CloseScope};
use pell_views::presentation::files::labels;
use pell_views::{
    CloseStep,
    operations::{
        Continuation, Decision, FileCompletion, FileLifecycle, OpenId, OpenResult, Transition,
    },
    presentation::{CloseAnswer, Presenter, files::Files},
    window::{Screen, WindowSessions},
};
use std::fs;
use std::time::{Duration, Instant};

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

// Close readers share a process limit. Keep the two-reader case independent
// of tests that deliberately hold a reply across the deadline.
static READS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn notes() -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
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
    (dir, front, parked)
}

#[test]
fn window_close_asks_about_a_missing_parked_file_without_a_prior_comparison() {
    let _guard = READS.lock().expect("readers");
    let (dir, front, parked) = notes();
    let files = Files::native(&[]);
    let mut sessions = WindowSessions::new(files.open(front).expect("front").into());
    let id = sessions.add_background(files.open(parked.clone()).expect("parked").into());
    fs::remove_file(&parked).expect("remove only the parked file");

    checked_close(&mut sessions, CloseScope::Window);
    assert!(matches!(
        Decision::start(editor(&mut sessions), Continuation::Close),
        Transition::Proceed(Continuation::Close)
    ));
    let step = sessions.finish_close();
    assert_eq!(step, CloseStep::Review(id));
    mount(&mut sessions, &mut Notices::default(), id, Mount::Automatic);
    let request = prompt(&mut sessions).request();
    assert!(!request.has_edits());
    let (_, _, path) = editor(&mut sessions)
        .close_item(&request)
        .expect("question");
    assert_eq!(path, Some(parked.as_path()));
    drop(sessions);
    fs::remove_dir_all(dir).expect("remove fixtures");
}

#[test]
fn close_checks_the_front_note_even_with_an_earlier_comparison_in_flight() {
    let _guard = READS.lock().expect("readers");
    for scope in [CloseScope::Window, CloseScope::Tab] {
        for comparing in [false, true] {
            let (dir, front, _) = notes();
            let files = Files::native(&[]);
            let mut sessions =
                WindowSessions::new(files.open(front.clone()).expect("front").into());
            let earlier =
                comparing.then(|| sessions.start_recheck().expect("comparison").execute(files));
            fs::remove_file(front).expect("missing");
            checked_close(&mut sessions, scope);
            if let Some(reply) = earlier {
                assert!(!sessions.finish_recheck(reply));
            }
            let decision = prompt(&mut sessions);
            assert!(!decision.request().has_edits());
            assert!(editor(&mut sessions).original_unavailable());
            drop(sessions);
            fs::remove_dir_all(dir).expect("remove fixtures");
        }
    }
}

#[test]
fn window_quit_abandons_a_slow_open_and_still_reviews_edits() {
    use pell_views::operations::{FileKind, PickerCompletion};
    for edited in [false, true] {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        if edited {
            edit(editor(&mut sessions));
        }
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let source = sessions.file_source();
        let picker = flow.start_picker(FileKind::Open, source).expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, source, Ok::<_, ()>(Some("note".into())))
        else {
            panic!("open job")
        };
        let _work = sessions.start_open(&mut flow, job).expect("accepted read");
        assert!(sessions.opening());
        checked_close(&mut sessions, CloseScope::Window);
        assert!(!sessions.opening());
        if edited {
            assert!(prompt(&mut sessions).request().has_edits());
        } else {
            assert_eq!(sessions.finish_close(), CloseStep::Window);
        }
    }
}

#[test]
fn abort_after_ready_releases_only_the_new_walk_and_allows_retry() {
    let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
    edit(editor(&mut sessions));
    checked_close(&mut sessions, CloseScope::Window);
    let owner = sessions.active_id().expect("note");
    assert_eq!(sessions.close_origin(), Some(owner));
    crate::close::abort_quit_check(&mut sessions, &mut None, false);
    assert_eq!(sessions.close_origin(), Some(owner));
    crate::close::abort_quit_check(&mut sessions, &mut None, true);
    assert_eq!(sessions.close_origin(), None);
    checked_close(&mut sessions, CloseScope::Window);
    assert!(prompt(&mut sessions).request().has_edits());
}

#[test]
fn abort_after_dialog_insertion_allows_retry_and_cancel() {
    use crate::close::StartingClose;
    let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
    edit(editor(&mut sessions));
    let mut flow = FileLifecycle::default();
    checked_close(&mut sessions, CloseScope::Window);
    let mut start = StartingClose::default();
    let mut dialog = None;
    let failure = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dialog = Some(start.install(&mut flow, prompt(&mut sessions)));
        panic!("focus after insertion");
    }));
    assert!(failure.is_err() && dialog.is_some() && flow.decision().is_some());
    start.retire(&mut flow, &mut dialog, |id| *id);
    crate::close::abort_quit_check(&mut sessions, &mut None, true);
    assert!(dialog.is_none() && flow.decision().is_none());

    checked_close(&mut sessions, CloseScope::Window);
    let retry = prompt(&mut sessions);
    let request = retry.request();
    assert!(request.has_edits());
    flow.set_decision(retry);
    dialog = Some(request.id());
    // An unrelated abort cannot remove a question it did not install.
    start.retire(&mut flow, &mut dialog, |id| *id);
    assert_eq!(dialog, Some(request.id()));
    assert!(matches!(
        flow.answer_leave(&mut sessions, request, CloseAnswer::Cancel),
        Some(Transition::Stay)
    ));
    assert!(flow.decision().is_none() && sessions.close_origin().is_none());
    assert_eq!(
        editor(&mut sessions).source_input().expect("text").text,
        "x"
    );
}

#[test]
fn aborted_quit_rejects_late_reads_even_before_the_host_installs_its_check() {
    let _guard = READS.lock().expect("readers");
    let (dir, front, _) = notes();
    let files = Files::native(&[]);
    for installed in [false, true] {
        let mut sessions = WindowSessions::new(files.open(front.clone()).expect("front").into());
        let now = Instant::now();
        let pending = Checking::begin(&mut sessions, CloseScope::Window, now).expect("check");
        let check = pending.check;
        let ClosePoll::Work(read) = sessions.poll_close_check(check, now) else {
            panic!("read")
        };
        let mut slot = installed.then_some(pending);
        crate::close::abort_quit_check(&mut sessions, &mut slot, true);
        assert!(slot.is_none() && !sessions.checking_close());
        assert!(!sessions.deliver_close_check(read.execute(files), now));
        assert!(matches!(
            sessions.poll_close_check(check, now),
            ClosePoll::Stale
        ));
    }
    fs::remove_dir_all(dir).expect("remove fixtures");
}

#[test]
fn close_survives_idle_frames_focus_loss_and_a_new_reading_position() {
    use pell_views::presentation::{Affinity, Anchor};
    let _guard = READS.lock().expect("readers");
    let (dir, front, _) = notes();
    let files = Files::native(&[]);
    let mut sessions = WindowSessions::new(files.open(front).expect("front").into());
    let now = Instant::now();
    let mut pending = Checking::begin(&mut sessions, CloseScope::Window, now).expect("check");
    let ClosePoll::Work(read) = sessions.poll_close_check(pending.check, now) else {
        panic!("read")
    };
    for byte in [0, 0, 2, 2] {
        assert_eq!(crate::editor::retire_source(&mut sessions), None);
        sessions.cancel_table_move();
        sessions.window_returned();
        assert!(sessions.start_recheck().is_none());
        let Some(Screen::Example(p)) = sessions.active() else {
            panic!("note")
        };
        let capture = p.source_capture().expect("text");
        sessions
            .adopt_source_frame(
                &capture,
                Anchor {
                    byte,
                    affinity: Affinity::After,
                },
            )
            .expect("frame");
        assert!(sessions.checking_close());
    }
    assert!(sessions.deliver_close_check(read.execute(files), now));
    assert!(matches!(
        sessions.poll_close_check(pending.check, now),
        ClosePoll::Ready
    ));
    assert!(!pending.reveal(now));
    assert_eq!(sessions.finish_close(), CloseStep::Window);
    drop(sessions);
    fs::remove_dir_all(dir).expect("remove fixtures");
}

#[test]
fn close_deadline_asks_without_a_reply_and_discard_does_not_wait() {
    let _guard = READS.lock().expect("readers");
    let (dir, front, _) = notes();
    let files = Files::native(&[]);
    let mut sessions = WindowSessions::new(files.open(front).expect("front").into());
    let now = Instant::now();
    let mut pending = Checking::begin(&mut sessions, CloseScope::Window, now).expect("check");
    let check = pending.check;
    let ClosePoll::Work(read) = sessions.poll_close_check(check, now) else {
        panic!("read")
    };
    assert!(matches!(
        sessions.poll_close_check(check, now),
        ClosePoll::Wait
    ));
    assert!(!pending.reveal(now + Duration::from_millis(149)));
    assert!(pending.reveal(now + Duration::from_millis(150)));
    assert!(!pending.reveal(now + Duration::from_millis(151)));
    assert!(Checking::begin(&mut sessions, CloseScope::Window, now).is_err());
    assert!(matches!(
        sessions.poll_close_check(check, check.deadline()),
        ClosePoll::Ready
    ));
    let decision = prompt(&mut sessions);
    let request = decision.request();
    assert!(matches!(
        sessions.file_source().leave_save(request),
        Some(pell_views::operations::FileCommand::SaveAs)
    ));
    assert!(matches!(
        sessions.answer_decision(decision, request, CloseAnswer::Discard),
        Transition::Proceed(Continuation::Close)
    ));
    assert_eq!(sessions.finish_close(), CloseStep::Window);
    drop(sessions);
    let _late = read.execute(files);
    fs::remove_dir_all(dir).expect("remove fixtures");
}

#[test]
fn cancel_or_typing_retires_the_read_and_allows_an_immediate_retry() {
    let _guard = READS.lock().expect("readers");
    for delay in [None, Some(0), Some(150)] {
        let (dir, front, _) = notes();
        let files = Files::native(&[]);
        let mut sessions = WindowSessions::new(files.open(front).expect("front").into());
        let now = Instant::now();
        let mut pending = Checking::begin(&mut sessions, CloseScope::Window, now).expect("check");
        let ClosePoll::Work(read) = sessions.poll_close_check(pending.check, now) else {
            panic!("read")
        };
        if let Some(ms) = delay {
            assert_eq!(pending.reveal(now + Duration::from_millis(ms)), ms == 150);
            sessions.cancel_close_check();
            assert!(sessions.start_recheck().is_some());
        } else {
            edit(editor(&mut sessions));
            assert!(
                editor(&mut sessions)
                    .source_input()
                    .expect("input")
                    .text
                    .contains('x')
            );
        }
        assert!(!sessions.deliver_close_check(read.execute(files), now));
        assert!(matches!(
            sessions.poll_close_check(pending.check, now),
            ClosePoll::Stale
        ));
        checked_close(&mut sessions, CloseScope::Window);
        if delay.is_none() {
            assert!(prompt(&mut sessions).request().has_edits());
        } else {
            assert_eq!(sessions.finish_close(), CloseStep::Window);
        }
        drop(sessions);
        fs::remove_dir_all(dir).expect("remove fixtures");
    }
}

#[test]
fn dropped_window_read_cannot_answer_a_new_window() {
    let _guard = READS.lock().expect("readers");
    let (dir, front, _) = notes();
    let files = Files::native(&[]);
    let open = || WindowSessions::new(files.open(front.clone()).expect("front").into());
    let now = Instant::now();
    let mut first = open();
    let old = Checking::begin(&mut first, CloseScope::Window, now).expect("first");
    let ClosePoll::Work(read) = first.poll_close_check(old.check, now) else {
        panic!("read")
    };
    drop(first);
    let mut next = open();
    let current = Checking::begin(&mut next, CloseScope::Window, now).expect("second");
    assert!(!next.deliver_close_check(read.execute(files), now));
    assert!(matches!(
        next.poll_close_check(current.check, now),
        ClosePoll::Work(_)
    ));
    drop(next);
    fs::remove_dir_all(dir).expect("remove fixtures");
}

#[test]
fn refused_window_check_identifies_the_parked_question() {
    for parked in [true, false] {
        let mut note = Presenter::untitled();
        edit(&mut note);
        let _question = note.request_close().expect("question");
        let (mut sessions, owner) = with_owner(note, parked);
        let reason = refused(&mut sessions, owner);
        assert_eq!(reason, CloseRefusal::Question(owner));
        assert!(editor(&mut sessions).pending_close().is_some());
        assert_eq!(
            explain_refusal(&mut sessions, reason),
            labels::CLOSE_CHANGED
        );
        assert!(editor(&mut sessions).pending_close().is_none());
        checked_close(&mut sessions, CloseScope::Window);
        assert!(prompt(&mut sessions).request().has_edits());
    }
}

fn with_owner(note: Presenter, parked: bool) -> (WindowSessions, OpenId) {
    if parked {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let owner = sessions.add_background(Screen::Example(note));
        (sessions, owner)
    } else {
        let sessions = WindowSessions::new(Screen::Example(note));
        let owner = sessions.active_id().expect("front");
        (sessions, owner)
    }
}

fn refused(sessions: &mut WindowSessions, owner: OpenId) -> CloseRefusal {
    let Err(reason) = Checking::begin(sessions, CloseScope::Window, Instant::now()) else {
        panic!("close must wait")
    };
    assert_eq!(refusal_owner(reason), Some(owner));
    if sessions.active_id() != Some(owner) {
        mount(sessions, &mut Notices::default(), owner, Mount::Choose);
    }
    reason
}

#[test]
fn refused_close_preserves_composition_and_explains_busy_work() {
    for parked in [true, false] {
        let mut note = Presenter::untitled();
        note.mark_source(&note.source_capture().expect("target"), None, "日", None)
            .expect("compose");
        let (mut sessions, owner) = with_owner(note, parked);
        let reason = refused(&mut sessions, owner);
        assert_eq!(reason, CloseRefusal::Composing(owner));
        assert_eq!(
            explain_refusal(&mut sessions, reason),
            labels::CLOSE_COMPOSING
        );
        let p = editor(&mut sessions);
        let marked = p.source_capture().expect("composition");
        assert!(marked.marked().is_some());
        p.unmark_source(&marked).expect("commit");
        assert_eq!(p.source_input().expect("text").text, "日");
        checked_close(&mut sessions, CloseScope::Window);
        assert!(prompt(&mut sessions).request().has_edits());
        assert_eq!(
            explain_refusal(&mut sessions, CloseRefusal::Saving),
            labels::SAVE_BUSY
        );
        assert_eq!(
            explain_refusal(&mut sessions, CloseRefusal::Opening),
            labels::FILES_BUSY
        );
    }
}

#[test]
fn unmark_before_tab_close_keeps_source_and_cell_edits() {
    use pell_views::presentation::field::Field;

    let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let p = editor(&mut sessions);
    p.mark_source(&p.source_capture().expect("target"), None, "日", None)
        .expect("compose");
    p.unmark_source(&p.source_capture().expect("mark"))
        .expect("finish");
    checked_close(&mut sessions, CloseScope::Tab);
    assert!(prompt(&mut sessions).request().has_edits());
    let text = editor(&mut sessions).source_input().expect("note");
    assert_eq!(text.text, "日");
    assert!(text.marked.is_none());

    let mut cell = Field::cell("old").expect("cell");
    cell.mark(&cell.target(), Some(0..0), "日", None)
        .expect("compose");
    assert_eq!(cell.value(), "old");
    assert_eq!(cell.submittable(), None);
    assert!(cell.unmark(&cell.target()).expect("finish"));
    assert_eq!(cell.submittable(), Some("日old"));
}

#[test]
fn cancel_close_preserves_focus_only_for_an_unchanged_automatic_restore() {
    for window in [false, true] {
        for (edit_after, choose_again) in [(false, false), (true, false), (false, true)] {
            let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
            let mut notices = Notices::default();
            edit(editor(&mut sessions));
            if window {
                checked_close(&mut sessions, CloseScope::Window);
            } else {
                checked_close(&mut sessions, CloseScope::Tab);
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
                checked_close(&mut sessions, CloseScope::Window);
            } else {
                checked_close(&mut sessions, CloseScope::Tab);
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
            window.defer(cx, move |window, _| {
                done.set(true);
                window.remove_window();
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
            checked_close(&mut host.sessions, CloseScope::Window);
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
            checked_close(&mut host.sessions, CloseScope::Window);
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
