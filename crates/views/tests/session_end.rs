use pell_actions::{command::FilesPort, files::Fixture};
use pell_views::{
    operations::{ClosePoll, CloseScope, FileCompletion, FileLifecycle, OpenResult, WriteWork},
    presentation::{
        CloseAnswer, Inspection, Presenter, SourceCommand, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files},
    },
    surface::{Builtin, PLAIN_TEXT},
    window::{Screen, SessionEndBlocker, WindowSessions},
};
use std::{fs, path::PathBuf, time::Instant};

const TEXT: &str = "note";
const FILES: Files = Files {
    formats: &[],
    inspect: |_| {
        Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                more: false,
                spans: vec![SourceSpan::Text(TEXT.into())],
                editable: Some((b"", TEXT.into())),
            })
        })
    },
    checked: CheckedFiles::Fixture(Fixture {
        same_destination: |a, b| Ok(a == b),
        same_object: |_, _| Ok(false),
        probe: |_| Ok(DiskVersion::fixture(TEXT, 1)),
        create: |_, _| unreachable!(),
        replace: |_, _, (prefix, body)| {
            let mut text = prefix.to_owned();
            text.extend(body.chunks(0..body.len_bytes()).expect("body"));
            Ok(DiskVersion::fixture(text, 1))
        },
    }),
};

fn note() -> Screen {
    FILES.open("note.txt".into()).expect("open note").into()
}

fn editor(w: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    p
}

fn edit(p: &mut Presenter) {
    p.insert_source(&p.source_input().expect("source"), None, "more")
        .expect("edit");
}

fn save(w: &mut WindowSessions, flow: &mut FileLifecycle) -> WriteWork {
    let job = flow.start_save(w.file_source()).expect("save");
    w.start_write(flow, job).expect("write")
}

fn check(w: &WindowSessions, expected: Option<SessionEndBlocker>) {
    let active = w.active_id();
    let count = w.count();
    let attempt = w.draft_close_check();
    let verification = w.verification_deadline();
    for _ in 0..2 {
        assert_eq!(w.session_end_blocker(), expected);
        assert_eq!(w.active_id(), active);
        assert_eq!(w.count(), count);
        assert!(w.draft_close_check() == attempt);
        assert_eq!(w.verification_deadline(), verification);
    }
}

#[test]
fn empty_and_clean_windows_allow_session_end() {
    let mut w = WindowSessions::empty();
    check(&w, None);
    w.add(note());
    w.add(Screen::Example(Presenter::untitled()));
    check(&w, None);
}

#[test]
fn pending_search_can_still_deliver_its_result() {
    use pell_views::presentation::find::{Case, Hits};

    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("note");
    let key = editor(&mut w).surface_key(id).expect("surface").content;
    let work = w.find_search(id, key, TEXT, Case::Exact).expect("search");
    check(&w, None);
    let reply = work.run(|| false).expect("scan").expect("reply");
    let result = w.deliver_find(reply).expect("delivery");
    assert!(matches!(result.hits(), Hits::Text(hits) if hits.len() == 1));
}

#[test]
fn changed_text_requires_confirmation_even_in_the_background() {
    let mut w = WindowSessions::new(note());
    edit(editor(&mut w));
    check(&w, Some(SessionEndBlocker::NeedsConfirmation));
    w.add(Screen::Example(Presenter::untitled()));
    check(&w, Some(SessionEndBlocker::NeedsConfirmation));
}

#[test]
fn composition_precedes_confirmation_and_survives_the_query_on_either_tab() {
    for parked in [false, true] {
        for edited in [false, true] {
            let mut p = Presenter::untitled();
            if edited {
                edit(&mut p);
            }
            p.mark_source(&p.source_capture().expect("source"), None, "字", None)
                .expect("preedit");
            let before = p.source_input().expect("marked input");
            let mut w = WindowSessions::empty();
            if parked {
                w.add(note());
            }
            let owner = w.add_background(Screen::Example(p));
            check(&w, Some(SessionEndBlocker::Composing));
            let (_, Screen::Example(p)) = w.at(w.position(owner).expect("tab")).expect("editor")
            else {
                panic!("missing editor")
            };
            let after = p.source_input().expect("still marked");
            assert!(after.binding.same_binding(before.binding));
            assert_eq!(
                after.change_from(&before),
                pell_views::presentation::SourceChange::Unchanged
            );
            assert_eq!(after.text, before.text);
            assert_eq!(after.marked, before.marked);
            assert_eq!(after.selection, before.selection);
            assert!(p.pending_close().is_none());
            assert!(w.writer().is_none());
        }
    }
}

#[test]
fn session_query_leaves_the_only_write_and_its_notice_alone() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.replace = |_, _, _| {
        WRITES.fetch_add(1, Ordering::Relaxed);
        Ok(DiskVersion::settled_fixture(TEXT, 2))
    };
    let mut w = WindowSessions::new(note());
    let mut flow = FileLifecycle::default();
    let work = save(&mut w, &mut flow);
    let writer = w.active_id();
    let generation = flow.generation();
    let notice = w.take_close_notice();
    let writes = WRITES.load(Ordering::Relaxed);
    for parked in [false, true] {
        if parked {
            w.add(Screen::Example(Presenter::untitled()));
        }
        check(&w, Some(SessionEndBlocker::Writing));
        assert_eq!(w.writer(), writer);
        assert_eq!(w.take_close_notice(), notice);
        assert_eq!(flow.generation(), generation);
        assert_eq!(WRITES.load(Ordering::Relaxed), writes);
    }
    let _ = w.deliver_write(&mut flow, work.execute(files));
    assert_eq!(WRITES.load(Ordering::Relaxed), writes + 1);
    check(&w, None);
}

#[test]
fn undo_to_saved_text_still_waits_for_the_write_receipt() {
    let mut w = WindowSessions::new(note());
    let mut flow = FileLifecycle::default();
    let work = save(&mut w, &mut flow);
    let p = editor(&mut w);
    edit(p);
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo");
    assert!(!p.needs_confirmation());
    check(&w, Some(SessionEndBlocker::Writing));

    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.replace = |_, _, _| Ok(DiskVersion::settled_fixture(TEXT, 2));
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(files)),
        Some((_, FileCompletion::Saved))
    ));
    check(&w, None);
}

#[test]
fn unconfirmed_folder_sync_requires_confirmation_without_a_text_change() {
    let mut w = WindowSessions::new(note());
    let mut flow = FileLifecycle::default();
    let work = save(&mut w, &mut flow);
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(FILES)),
        Some((_, FileCompletion::Saved))
    ));
    assert!(!w.active().expect("note").dirty());
    check(&w, Some(SessionEndBlocker::NeedsConfirmation));
}

#[test]
fn refused_save_review_precedes_document_confirmation() {
    let mut w = WindowSessions::new(note());
    let owner = w.active_id().expect("owner");
    edit(editor(&mut w));
    let mut flow = FileLifecycle::default();
    let work = save(&mut w, &mut flow);
    w.add(Screen::Example(Presenter::untitled()));
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.probe = |_| Ok(DiskVersion::fixture("outside", 2));
    fixture.replace = |_, _, _| Err(std::io::ErrorKind::AlreadyExists.into());
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(files)),
        Some((_, FileCompletion::Failed))
    ));
    assert_eq!(w.pending_review(), Some(owner));
    check(&w, Some(SessionEndBlocker::SaveReview));
    assert!(w.activate(owner));
    check(&w, Some(SessionEndBlocker::SaveReview));
    assert!(w.take_review(owner).is_some());
    check(&w, Some(SessionEndBlocker::NeedsConfirmation));
}

#[test]
fn open_question_outside_a_close_walk_counts_on_either_tab() {
    for parked in [false, true] {
        let mut p = Presenter::untitled();
        edit(&mut p);
        let request = p.request_close().expect("question");
        let mut w = WindowSessions::empty();
        if parked {
            w.add(note());
        }
        let owner = w.add_background(Screen::Example(p));
        check(&w, Some(SessionEndBlocker::Closing));
        assert!(w.activate(owner));
        assert!(editor(&mut w).pending_close() == Some(request));
        assert!(!editor(&mut w).answer_close(&request, CloseAnswer::Cancel));
        check(&w, Some(SessionEndBlocker::NeedsConfirmation));
    }
}

#[test]
fn close_check_and_captured_walk_survive_until_cancel() {
    let mut w = WindowSessions::new(note());
    let now = Instant::now();
    let attempt = w.begin_close_check(CloseScope::Window, now).expect("check");
    let ClosePoll::Work(read) = w.poll_close_check(attempt, now) else {
        panic!("file check")
    };
    let later = now + std::time::Duration::from_millis(200);
    let (notice, announce) = w.close_wait_notice(attempt, later).expect("checking");
    assert!(announce);
    check(&w, Some(SessionEndBlocker::Closing));
    assert_eq!(w.close_wait_notice(attempt, later), Some((notice, false)));
    assert!(w.deliver_close_check(read.execute(FILES), later));
    assert!(matches!(
        w.poll_close_check(attempt, later),
        ClosePoll::Ready
    ));
    check(&w, Some(SessionEndBlocker::Closing));
    assert_eq!(w.take_close_notice(), None);
    assert_eq!(w.cancel_close(), w.active_id());
    check(&w, None);
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temporary directory")
            .join(format!("pell-session-end-{name}-{}", std::process::id()));
        fs::create_dir(&path).expect("fresh directory");
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pending_listed_open_still_completes_in_the_background() {
    static FORMATS: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT)];
    let folder = Folder::new("listed");
    fs::write(folder.0.join("listed.txt"), TEXT).expect("file");
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let active = w.active_id();
    let browser = w.browser_mut();
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some(folder.0.clone())));
    check(&w, None);
    while let Some(work) = w.browser_mut().next_work() {
        w.browser_mut().deliver(work.run());
    }
    let target = w.files_port().list(0..1).rows[0].target;
    let request = w.files_port().start(target).expect("listed open");
    assert!(w.opening());
    check(&w, None);
    let work = w.take_listed_work().expect("queued read");
    assert_eq!(work.generation(), request.id);
    let reply = work.execute(Files::native(FORMATS));
    assert!(matches!(w.finish_open(reply), OpenResult::Ignore));
    let opened = request.outcome().expect("success").expect("completed");
    assert!(!opened.already_open);
    assert_eq!(w.position(opened.open), Some(1));
    assert_eq!(w.active_id(), active);
    check(&w, None);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn copy_renewal_and_verification_survive_until_timeout_or_commit() {
    use pell_actions::draft::{Keeper, Setting};
    use pell_views::{CloseStep, operations::Transition};
    use std::{sync::mpsc, time::Duration};

    for timeout in [false, true] {
        let folder = Folder::new(if timeout { "timeout" } else { "commit" });
        let (wake, events) = mpsc::channel();
        let keeper = Keeper::start(
            folder.0.join("drafts"),
            || Ok(Setting::On),
            move || {
                let _ = wake.send(());
            },
        )
        .expect("keeper");
        let mut w = WindowSessions::new_with_keeper(note(), keeper);
        edit(editor(&mut w));
        let now = Instant::now();
        let end = now + Duration::from_secs(10);
        let wait = || {
            events
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .expect("keeper notification");
        };
        let attempt = w.begin_close_check(CloseScope::Window, now).expect("check");
        loop {
            match w.poll_close_check(attempt, now) {
                ClosePoll::Wait => wait(),
                ClosePoll::Ready => break,
                _ => panic!("expected a recovery checkpoint for changed text"),
            }
        }
        let Transition::Confirm(decision) = w.close_decision() else {
            panic!("question")
        };
        let original = decision.request();
        let mut flow = FileLifecycle::default();
        flow.set_decision(decision);
        check(&w, Some(SessionEndBlocker::Closing));
        assert!(flow.decision().expect("question").request() == original);
        let work = save(&mut w, &mut flow);
        check(&w, Some(SessionEndBlocker::Writing));
        assert!(matches!(
            w.deliver_write(&mut flow, work.execute(FILES)),
            Some((_, FileCompletion::Saved))
        ));
        let deadline = flow.renewal_deadline().expect("renewal");
        check(&w, Some(SessionEndBlocker::Closing));
        assert_eq!(flow.renewal_deadline(), Some(deadline));
        assert!(flow.decision().expect("renewing").request() == original);
        assert_eq!(w.take_close_notice(), None);
        let now = deadline - Duration::from_secs(1);
        while w.poll_renewal(&mut flow, now).is_some() {
            wait();
        }
        let renewed = flow.decision().expect("renewed").request();
        assert_ne!(renewed.id(), original.id());
        assert!(w.answer_close_anyway(&mut flow, renewed));
        assert_eq!(w.poll_finish_close(attempt, now), None);
        let verification = w.verification_deadline().expect("verification");
        check(&w, Some(SessionEndBlocker::Closing));
        assert_eq!(w.take_close_notice(), None);
        if timeout {
            assert_eq!(
                w.poll_finish_close(attempt, verification),
                Some(CloseStep::Stale)
            );
            check(&w, Some(SessionEndBlocker::NeedsConfirmation));
            assert!(w.take_close_notice().is_some());
        } else {
            loop {
                if let Some(step) = w.poll_finish_close(attempt, now) {
                    assert_eq!(step, CloseStep::Window);
                    break;
                }
                wait();
            }
            assert!(w.is_terminal());
            assert!(w.active().expect("retained tab").needs_confirmation());
            check(&w, None);
        }
    }
}
