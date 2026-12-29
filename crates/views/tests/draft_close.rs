#![cfg(any(target_os = "linux", target_os = "macos"))]

use pell_actions::{
    DocumentResources, Session,
    draft::{Keeper, RestoreError, Setting},
    files::{Fixture, SaveError},
};
use pell_views::{
    CloseStep,
    operations::{
        CloseCheck, ClosePoll, CloseScope, Continuation, Decision, FileCommand, FileCompletion,
        FileKind, FileLifecycle, FileMenu, OpenResult, PickerCompletion, Transition,
    },
    presentation::{
        CloseAnswer, CloseRequest, Inspection, Presenter, SourceCommand, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files},
    },
    window::{Screen, WindowSessions},
};
use std::{
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const TEXT: &str = "\u{feff}note\r\n";
const WAIT: Duration = Duration::from_secs(10);
// DocumentResources registers process-wide. Other cases must not borrow its slots.
static RESOURCES: Mutex<()> = Mutex::new(());

const FILES: Files = Files {
    formats: &[],
    inspect: |_| {
        Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                more: false,
                spans: vec![SourceSpan::Text(TEXT.into())],
                editable: Some(("\u{feff}".as_bytes(), "note\r\n".into())),
            })
        })
    },
    checked: CheckedFiles::Fixture(Fixture {
        same_destination: |a, b| Ok(a == b),
        same_object: |_, _| Ok(false),
        probe: |_| Ok(DiskVersion::fixture(TEXT, 1)),
        create: |_, _| unreachable!(),
        // Both unsupported and failed folder sync arrive as !is_settled().
        replace: |_, _, parts| Ok(unsettled(parts)),
    }),
};

fn unsettled((prefix, body): (&str, &pell_actions::TextSnapshot)) -> DiskVersion {
    let mut text = prefix.to_owned();
    text.extend(body.chunks(0..body.len_bytes()).expect("body chunks"));
    DiskVersion::fixture(text, 1)
}

fn note(name: &str) -> Screen {
    FILES.open(name.into()).expect("open note").into()
}

fn editor(w: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    p
}

fn edit(w: &mut WindowSessions) {
    let p = editor(w);
    p.insert_source(&p.source_input().expect("source"), None, "more")
        .expect("edit");
}

fn write(w: &mut WindowSessions, flow: &mut FileLifecycle, files: Files) -> FileCompletion {
    let job = flow.start_save(w.file_source()).expect("save");
    let work = w.start_write(flow, job).expect("write");
    w.deliver_write(flow, work.execute(files))
        .expect("receipt")
        .1
}

fn outstanding(w: &mut WindowSessions) {
    assert!(matches!(
        write(w, &mut FileLifecycle::default(), FILES),
        FileCompletion::Saved
    ));
    assert!(w.active().expect("note").needs_confirmation());
}

struct Store {
    root: PathBuf,
    events: mpsc::Receiver<()>,
}

impl Store {
    fn new(
        read: impl FnMut() -> std::io::Result<Setting> + Send + 'static,
    ) -> (Self, WindowSessions) {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("temporary directory")
            .join(format!(
                "pell-close-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).expect("fresh directory");
        let (wake, events) = mpsc::channel();
        let keeper = Keeper::start(root.join("drafts"), read, move || {
            let _ = wake.send(());
        })
        .expect("keeper");
        (
            Self { root, events },
            WindowSessions::new_with_keeper(note("a"), keeper),
        )
    }

    fn wait<T>(&self, mut poll: impl FnMut() -> Option<T>) -> T {
        let end = Instant::now() + WAIT;
        loop {
            if let Some(value) = poll() {
                return value;
            }
            self.events
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .expect("keeper notification");
        }
    }

    fn check(&self, w: &mut WindowSessions, scope: CloseScope) -> CloseCheck {
        let now = Instant::now();
        let check = w.begin_close_check(scope, now).expect("check");
        self.wait(|| match w.poll_close_check(check, now) {
            ClosePoll::Wait => None,
            ClosePoll::Ready => Some(check),
            _ => panic!("protected notes need no file reads"),
        })
    }

    fn restored(&self, expected: &[&str]) {
        let keeper = Keeper::start(self.root.join("drafts"), || Ok(Setting::On), || {})
            .expect("fresh keeper");
        let ids = keeper
            .list()
            .expect("list")
            .recv_timeout(WAIT)
            .expect("list reply")
            .expect("listing")
            .ids;
        assert_eq!(ids.len(), expected.len());
        let end = Instant::now() + WAIT;
        let mut texts = Vec::new();
        for id in ids {
            loop {
                match keeper
                    .restore(id)
                    .expect("restore")
                    .recv_timeout(WAIT)
                    .expect("restore reply")
                {
                    Ok(draft) => {
                        texts.push(
                            Presenter::restored(draft.session)
                                .draft()
                                .expect("bytes")
                                .text()
                                .to_owned(),
                        );
                        break;
                    }
                    Err(RestoreError::Read(e))
                        if e.kind() == ErrorKind::WouldBlock && Instant::now() < end =>
                    {
                        continue;
                    }
                    Err(e) => panic!("restore failed {e:?}"),
                }
            }
        }
        texts.sort();
        assert_eq!(texts, expected);
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn question(w: &mut WindowSessions) -> (FileLifecycle, CloseRequest) {
    let Transition::Confirm(d) = w.close_decision() else {
        panic!("question")
    };
    let request = d.request();
    let mut flow = FileLifecycle::default();
    flow.set_decision(d);
    (flow, request)
}

fn accept(w: &mut WindowSessions) -> CloseRequest {
    let (mut flow, request) = question(w);
    assert!(request.offers_close_anyway());
    assert!(w.close_anyway_enabled(request));
    assert!(w.answer_close_anyway(&mut flow, request));
    request
}

fn discard(w: &mut WindowSessions) {
    let (mut flow, request) = question(w);
    assert!(matches!(
        flow.answer_leave(w, request, CloseAnswer::Discard),
        Some(Transition::Proceed(Continuation::Close))
    ));
}

#[test]
fn one_checkpoint_slot_serves_front_and_parked_then_both_restore() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let resources = DocumentResources::start().expect("resources");
    let (store, mut w) = Store::new(|| Ok(Setting::On));
    outstanding(&mut w);
    let first = w.active_id().expect("first note");
    w.add(note("b"));
    outstanding(&mut w);
    let mut held = Vec::new();
    for _ in 0..256 {
        let Ok(session) = Session::bounded(String::new(), 32) else {
            break;
        };
        held.push(session);
    }
    assert!(matches!(
        Session::bounded(String::new(), 32),
        Err(pell_actions::Rejection::Busy)
    ));
    let check = store.check(&mut w, CloseScope::Window);
    let request = accept(&mut w);
    assert_eq!(
        request.summary(true),
        "Close anyway keeps a recovery copy of this text. Discard doesn't."
    );
    assert!(request.opening_announcement("b", None).ends_with("Choose Save As to keep a copy, Close anyway to keep a recovery copy, or Discard to keep neither."));
    assert_eq!(w.finish_close(), CloseStep::Review(first));
    assert!(w.activate(first));
    accept(&mut w);
    let now = Instant::now();
    assert_eq!(w.finish_close(), CloseStep::Stale);
    assert_eq!(w.poll_finish_close(check, now), None);
    assert_eq!(
        w.verification_deadline(),
        Some(now + Duration::from_secs(2))
    );
    assert_eq!(
        store.wait(|| w.poll_finish_close(check, now)),
        CloseStep::Window
    );
    drop(w);
    drop(held);
    resources.shutdown().expect("shutdown");
    store.restored(&[TEXT, TEXT]);
}

#[test]
fn unclear_save_then_newer_text_restores_after_tab_close() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let (store, mut w) = Store::new(|| Ok(Setting::On));
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut f) = files.checked else {
        unreachable!()
    };
    f.replace = |_, _, _| Err(SaveError::unclear(ErrorKind::StorageFull.into()).into());
    assert!(matches!(
        write(&mut w, &mut FileLifecycle::default(), files),
        FileCompletion::Failed
    ));
    edit(&mut w);
    let current = editor(&mut w).draft().expect("draft").text().to_owned();
    let id = w.active_id().expect("owner");
    let check = store.check(&mut w, CloseScope::Tab);
    accept(&mut w);
    let now = Instant::now();
    assert_eq!(
        store.wait(|| w.poll_finish_close(check, now)),
        CloseStep::Removed(id)
    );
    drop(w);
    store.restored(&[&current]);
}

#[test]
fn secure_and_file_reads_share_one_deadline_and_one_announcement() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let (release, gate) = mpsc::channel();
    let mut first = true;
    let (store, mut w) = Store::new(move || {
        if std::mem::take(&mut first) {
            gate.recv_timeout(WAIT).expect("release");
        }
        Ok(Setting::On)
    });
    outstanding(&mut w);
    w.add_background(note("clean"));
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("check");
    let ClosePoll::Work(read) = w.poll_close_check(check, now) else {
        panic!("read")
    };
    assert_eq!(w.close_wait_notice(check, now), None);
    let later = now + Duration::from_millis(150);
    assert_eq!(
        w.close_wait_notice(check, later),
        Some(("Checking open files…", true))
    );
    assert!(w.deliver_close_check(read.execute(FILES), later));
    assert!(matches!(w.poll_close_check(check, later), ClosePoll::Wait));
    assert_eq!(
        w.close_wait_notice(check, later),
        Some(("Saving a recovery copy…", false))
    );
    assert!(matches!(
        w.poll_close_check(check, check.deadline()),
        ClosePoll::Ready
    ));
    let (mut flow, request) = question(&mut w);
    assert!(!request.offers_close_anyway());
    release.send(()).expect("release");
    store.events.recv_timeout(WAIT).expect("notification");
    assert!(!w.answer_close_anyway(&mut flow, request));
    w.end_attempt(&mut flow);
}

#[test]
fn failed_save_from_question_waits_for_a_new_checkpoint_or_its_own_timeout() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for timeout in [false, true] {
        let (store, mut w) = Store::new(|| Ok(Setting::On));
        edit(&mut w);
        store.check(&mut w, CloseScope::Tab);
        let (mut flow, old) = question(&mut w);
        assert!(!old.offers_close_anyway());
        assert!(matches!(
            write(&mut w, &mut flow, FILES),
            FileCompletion::Saved
        ));
        let deadline = flow.renewal_deadline().expect("busy");
        assert!(flow.answer_locked(CloseAnswer::Discard));
        assert_eq!(
            flow.decision().expect("busy question").request().id(),
            old.id()
        );
        let now = if timeout {
            deadline
        } else {
            deadline - Duration::from_secs(1)
        };
        store.wait(|| w.poll_renewal(&mut flow, now).is_none().then_some(()));
        let fresh = flow.decision().expect("renewed question").request();
        assert_ne!(fresh.id(), old.id());
        assert_eq!(fresh.offers_close_anyway(), !timeout);
        assert!(!w.answer_close_anyway(&mut flow, old));
        w.end_attempt(&mut flow);
    }
}

fn comparison(kind: &str) -> Files {
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut f) = files.checked else {
        unreachable!()
    };
    f.probe = match kind {
        "changed" => |_| Ok(DiskVersion::fixture("different", 1)),
        "replaced" => |_| Ok(DiskVersion::fixture(TEXT, 2)),
        "missing" => |_| Err(ErrorKind::NotFound.into()),
        "unknown" => |_| Err(ErrorKind::PermissionDenied.into()),
        _ => unreachable!(),
    };
    files
}

#[test]
fn save_as_discovers_missing_original_before_unsettled_recreation() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for destination in ["a", "new"] {
        let (store, mut w) = Store::new(|| Ok(Setting::On));
        edit(&mut w);
        store.check(&mut w, CloseScope::Tab);
        let (mut flow, old) = question(&mut w);
        assert!(old.has_edits());
        assert!(!old.has_protection());
        flow.open_menu();
        let source = w.file_source();
        let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, source, Ok::<_, ()>(Some(destination.into())))
        else {
            panic!("save as")
        };
        let work = w.start_write(&mut flow, job).expect("write");
        // Only the worker sees the missing path. Creating a new name is
        // different from recreating the note's original destination.
        let mut files = comparison("missing");
        let CheckedFiles::Fixture(ref mut f) = files.checked else {
            unreachable!()
        };
        f.create = |_, parts| Ok(unsettled(parts));
        f.replace = |_, _, _| panic!("create only");
        let reply = work.execute(files);
        assert!(editor(&mut w).disk_warning().is_none());
        assert!(matches!(
            w.deliver_write(&mut flow, reply),
            Some((_, FileCompletion::Saved))
        ));
        let original = destination == "a";
        assert_eq!(flow.renewal_deadline().is_none(), original);
        let now = Instant::now();
        store.wait(|| w.poll_renewal(&mut flow, now).is_none().then_some(()));
        let fresh = flow.decision().expect("renewed question").request();
        assert_ne!(fresh.id(), old.id());
        assert!(fresh.has_protection());
        assert_eq!(fresh.offers_close_anyway(), !original);
        assert_eq!(w.close_anyway_enabled(fresh), !original);
        assert!(w.active().expect("note").needs_confirmation());
        w.end_attempt(&mut flow);
    }
}

fn compare(w: &mut WindowSessions, kind: &str) {
    w.window_returned();
    let work = w.start_recheck().expect("comparison");
    w.finish_recheck(work.execute(comparison(kind)));
}

#[test]
fn original_conflicts_gate_offer_answer_and_commit_for_each_review_position() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for kind in ["changed", "replaced", "missing"] {
        for parked in [false, true] {
            for stage in ["start", "offer", "answer", "commit"] {
                let (store, mut w) = Store::new(|| Ok(Setting::On));
                outstanding(&mut w);
                let owner = w.active_id().expect("owner");
                if stage == "start" {
                    compare(&mut w, kind)
                }
                if parked {
                    w.add(Screen::Example(Presenter::untitled()));
                    edit(&mut w);
                }
                let check = store.check(&mut w, CloseScope::Window);
                if parked {
                    discard(&mut w);
                    assert_eq!(w.finish_close(), CloseStep::Review(owner));
                    assert!(w.activate(owner));
                }
                if stage == "offer" {
                    compare(&mut w, kind)
                }
                let (mut flow, request) = question(&mut w);
                match stage {
                    "start" | "offer" => {
                        assert!(!request.offers_close_anyway(), "{kind} {stage}");
                        assert!(!w.answer_close_anyway(&mut flow, request));
                    }
                    "answer" => {
                        assert!(request.offers_close_anyway());
                        compare(&mut w, kind);
                        w.refresh_file_decision(&mut flow);
                        let fresh = flow.decision().expect("live question").request();
                        assert!(fresh.offers_close_anyway());
                        assert!(!w.close_anyway_enabled(fresh));
                        assert!(!w.answer_close_anyway(&mut flow, fresh));
                        if kind != "missing" {
                            assert_eq!(fresh.id(), request.id());
                            assert!(matches!(
                                flow.answer_leave(&mut w, fresh, CloseAnswer::Discard),
                                Some(Transition::Proceed(_))
                            ));
                            assert_eq!(w.finish_close(), CloseStep::Window);
                        }
                    }
                    _ => {
                        assert!(w.answer_close_anyway(&mut flow, request));
                        let now = Instant::now();
                        assert_eq!(w.poll_finish_close(check, now), None);
                        compare(&mut w, kind);
                        assert_eq!(
                            store.wait(|| w.poll_finish_close(check, now)),
                            CloseStep::Changed(owner)
                        );
                        assert!(w.take_close_notice().is_some());
                    }
                }
                assert_eq!(w.count(), if parked { 2 } else { 1 });
            }
        }
    }
}

#[test]
fn ordinary_unknown_does_not_invent_a_conflict_but_a_refused_save_survives_same() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for refused in [false, true] {
        let (store, mut w) = Store::new(|| Ok(Setting::On));
        outstanding(&mut w);
        if refused {
            let mut files = comparison("replaced");
            let CheckedFiles::Fixture(ref mut f) = files.checked else {
                unreachable!()
            };
            f.replace = |_, _, _| Err(ErrorKind::AlreadyExists.into());
            assert!(matches!(
                write(&mut w, &mut FileLifecycle::default(), files),
                FileCompletion::Failed
            ));
            w.window_returned();
            let work = w.start_recheck().expect("comparison");
            w.finish_recheck(work.execute(FILES));
            assert!(editor(&mut w).disk_warning().is_some());
        } else {
            compare(&mut w, "unknown");
        }
        store.check(&mut w, CloseScope::Tab);
        assert_eq!(question(&mut w).1.offers_close_anyway(), !refused);
    }
}

#[test]
fn verification_timeout_or_damaged_copy_keeps_the_entire_walk() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for damage in ["timeout", "remove", "truncate", "share"] {
        let block = Arc::new(AtomicBool::new(false));
        let waiting = block.clone();
        let (entered, blocked) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (store, mut w) = Store::new(move || {
            if waiting.swap(false, Ordering::SeqCst) {
                entered.send(()).expect("signal");
                gate.recv_timeout(WAIT).expect("release");
            }
            Ok(Setting::On)
        });
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        assert!(w.activate(other));
        edit(&mut w);
        assert!(w.activate(w.at(0).expect("first note").0));
        outstanding(&mut w);
        let check = store.check(&mut w, CloseScope::Window);
        accept(&mut w);
        assert_eq!(w.finish_close(), CloseStep::Review(other));
        assert!(w.activate(other));
        let (mut flow, request) = question(&mut w);
        let root = store.root.join("drafts");
        if damage != "timeout" {
            let mut damaged = 0;
            for entry in fs::read_dir(&root).expect("store") {
                let dir = entry.expect("draft directory").path();
                if !dir.is_dir() {
                    continue;
                }
                for file in fs::read_dir(dir).expect("entries") {
                    let path = file.expect("journal").path();
                    if path.extension().is_none_or(|ext| ext != "draft") {
                        continue;
                    }
                    match damage {
                        "remove" => fs::remove_file(path).expect("remove"),
                        "truncate" => fs::write(path, []).expect("truncate"),
                        _ => fs::hard_link(path, store.root.join(format!("link-{damaged}")))
                            .expect("link"),
                    }
                    damaged += 1;
                }
            }
            assert!(damaged > 0);
        }
        assert!(matches!(
            flow.answer_leave(&mut w, request, CloseAnswer::Discard),
            Some(Transition::Proceed(_))
        ));
        block.store(damage == "timeout", Ordering::SeqCst);
        let now = Instant::now();
        assert_eq!(w.poll_finish_close(check, now), None);
        let end = if damage == "timeout" {
            blocked.recv_timeout(WAIT).expect("blocked worker");
            w.verification_deadline().expect("deadline")
        } else {
            now
        };
        assert_eq!(
            store.wait(|| w.poll_finish_close(check, end)),
            CloseStep::Stale
        );
        if damage == "timeout" {
            release.send(()).expect("release");
        }
        assert_eq!(
            w.take_close_notice(),
            Some("Nothing was closed. Pell couldn't confirm the recovery copy.")
        );
        assert_eq!(w.take_close_notice(), None);
        assert_eq!(w.count(), 2);
        assert!(w.items().all(|(_, screen)| screen.needs_confirmation()));
        assert!(editor(&mut w).pending_close().is_none());
    }
}

#[test]
fn activity_aborts_both_waits_and_a_repeated_close_never_answers() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for verifying in [false, true] {
        for activity in ["cancel", "edit", "switch", "open"] {
            let (store, mut w) = Store::new(|| Ok(Setting::On));
            let other = w.add_background(Screen::Example(Presenter::untitled()));
            outstanding(&mut w);
            let now = Instant::now();
            let check = if verifying {
                let check = store.check(&mut w, CloseScope::Tab);
                accept(&mut w);
                assert_eq!(w.poll_finish_close(check, now), None);
                check
            } else {
                w.begin_close_check(CloseScope::Tab, now).expect("check")
            };
            assert!(w.begin_close_check(CloseScope::Window, now).is_err());
            assert!(matches!(w.close_decision(), Transition::Stay));
            match activity {
                "cancel" => {
                    w.cancel_close();
                }
                "switch" => assert!(w.activate(other)),
                "edit" => {
                    edit(&mut w);
                    let p = editor(&mut w);
                    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
                        .expect("undo");
                    assert_eq!(p.draft().expect("draft").text(), TEXT);
                }
                _ => assert!(w.queue_system_open("another".into())),
            }
            assert!(matches!(w.poll_close_check(check, now), ClosePoll::Stale));
            assert_eq!(w.poll_finish_close(check, now), Some(CloseStep::Stale));
            assert_eq!(w.count(), 2);
            assert!(w.writer().is_none());
        }
    }
}

#[test]
fn a_new_attempt_never_reuses_an_old_answer_even_at_the_same_revision() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let (store, mut w) = Store::new(|| Ok(Setting::On));
    outstanding(&mut w);
    let first = store.check(&mut w, CloseScope::Tab);
    let old = accept(&mut w);
    w.cancel_close();
    let now = Instant::now();
    let next = w
        .begin_close_check(CloseScope::Tab, now)
        .expect("next check");
    assert!(matches!(
        w.poll_close_check(next, next.deadline()),
        ClosePoll::Ready
    ));
    let (mut flow, fresh) = question(&mut w);
    assert!(!fresh.offers_close_anyway());
    assert!(!w.answer_close_anyway(&mut flow, old));
    assert_eq!(w.poll_finish_close(first, now), Some(CloseStep::Stale));
    assert_eq!(w.count(), 1);
}

#[test]
fn unavailable_recovery_and_replacements_never_offer_a_copy() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for failure in ["disabled", "failed"] {
        let (store, mut w) = Store::new(move || {
            Ok(if failure == "disabled" {
                Setting::Off
            } else {
                Setting::On
            })
        });
        if failure == "failed" {
            fs::write(store.root.join("drafts"), "occupied").expect("occupy path");
        }
        outstanding(&mut w);
        store.check(&mut w, CloseScope::Window);
        assert!(!question(&mut w).1.offers_close_anyway());
        w.cancel_close();
    }
    for missing in [false, true] {
        for new in [false, true] {
            let (_store, mut w) = Store::new(|| Ok(Setting::On));
            if missing {
                compare(&mut w, "missing")
            } else {
                outstanding(&mut w)
            }
            let owner = w.active_id().expect("owner");
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let source = w.file_source();
            let scope = flow.scope();
            let command = if new {
                FileCommand::New
            } else {
                FileCommand::Open
            };
            assert!(
                FileMenu::Leading
                    .commands(source.target(scope), source, scope)
                    .any(|offered| offered == command)
            );
            let next = if new {
                w.yield_focus();
                flow.dismiss();
                Continuation::New
            } else {
                let job = flow
                    .open_path(source, "b".into())
                    .expect("picker selection");
                let work = w.start_open(&mut flow, job).expect("admitted open");
                let OpenResult::Opened(opened, true) = w.finish_open(work.execute(FILES)) else {
                    panic!("foreground open")
                };
                Continuation::Open(opened)
            };
            // Mounting the result belongs to the native host. Neither
            // portable command may consume the previous document.
            assert_eq!(w.active_id(), Some(owner));
            assert!(w.active().expect("original").needs_confirmation());
            assert!(editor(&mut w).pending_close().is_none());
            let Transition::Confirm(d) = Decision::start(editor(&mut w), next) else {
                panic!("protected")
            };
            let request = d.request();
            assert!(!request.offers_close_anyway());
            flow.set_decision(d);
            assert!(matches!(
                flow.answer_leave(&mut w, request, CloseAnswer::Cancel),
                Some(Transition::Stay)
            ));
            assert_eq!(w.active_id(), Some(owner));
            assert!(w.active().expect("original").needs_confirmation());
        }
    }
}

#[test]
fn verification_rechecks_the_parked_answer_and_preserves_a_discarded_draft() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let (store, mut w) = Store::new(|| Ok(Setting::On));
    outstanding(&mut w);
    let parked = w.active_id().expect("parked note");
    w.add(note("b"));
    outstanding(&mut w);
    let check = store.check(&mut w, CloseScope::Window);
    discard(&mut w);
    assert_eq!(w.finish_close(), CloseStep::Review(parked));
    assert!(w.activate(parked));
    accept(&mut w);
    let now = Instant::now();
    assert_eq!(w.poll_finish_close(check, now), None);
    compare(&mut w, "changed");
    assert_eq!(
        store.wait(|| w.poll_finish_close(check, now)),
        CloseStep::Changed(parked)
    );
    assert_eq!(w.count(), 2);
    drop(w);
    store.restored(&[TEXT, TEXT]);
}

#[test]
fn an_exact_copy_waits_for_the_other_read_and_is_reused_after_retry() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let (store, mut w) = Store::new(|| Ok(Setting::On));
    outstanding(&mut w);
    w.add_background(note("b"));
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("check");
    let ClosePoll::Work(read) = w.poll_close_check(check, now) else {
        panic!("read")
    };
    store.wait(|| {
        assert!(matches!(w.poll_close_check(check, now), ClosePoll::Wait));
        let mut pass = w.draft_pass();
        std::iter::from_fn(|| w.refresh_draft(&mut pass))
            .any(|s| matches!(s.protection,Some(Ok(p)) if p.draft.is_some()))
            .then_some(())
    });
    assert!(w.deliver_close_check(read.execute(FILES), now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    let (mut flow, old) = question(&mut w);
    assert!(old.offers_close_anyway());
    assert!(matches!(
        write(&mut w, &mut flow, FILES),
        FileCompletion::Saved
    ));
    assert!(flow.renewal_deadline().is_none());
    let new = flow.decision().expect("renewed question").request();
    assert_ne!(old.id(), new.id());
    assert!(w.close_anyway_enabled(new));
    w.end_attempt(&mut flow);
}

#[test]
fn abandoned_renewal_cannot_clear_the_next_question_on_the_same_flow() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    for switch in [false, true] {
        let (store, mut w) = Store::new(|| Ok(Setting::On));
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        edit(&mut w);
        store.check(&mut w, CloseScope::Tab);
        let (mut flow, old) = question(&mut w);
        assert!(matches!(
            write(&mut w, &mut flow, FILES),
            FileCompletion::Saved
        ));
        let late = flow.renewal_deadline().expect("pending renewal");
        if switch {
            assert!(w.activate(other));
        }
        edit(&mut w);
        let now = Instant::now();
        let check = w
            .begin_close_check(CloseScope::Tab, now)
            .expect("next attempt");
        assert!(matches!(
            w.poll_close_check(check, check.deadline()),
            ClosePoll::Ready
        ));
        let Transition::Confirm(next) = w.close_decision() else {
            panic!("next question")
        };
        let request = next.request();
        assert_ne!(request.id(), old.id());
        flow.set_decision(next);
        assert!(!flow.answer_locked(CloseAnswer::Discard));
        assert_eq!(w.poll_renewal(&mut flow, late), None);
        assert_eq!(
            flow.decision().expect("still displayed").request().id(),
            request.id()
        );
        assert!(matches!(
            flow.answer_leave(&mut w, request, CloseAnswer::Cancel),
            Some(Transition::Stay)
        ));
    }
}

#[test]
fn ordinary_write_retires_verification_before_the_worker_replies() {
    let _guard = RESOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let (store, mut w) = Store::new(|| Ok(Setting::On));
    outstanding(&mut w);
    let check = store.check(&mut w, CloseScope::Window);
    accept(&mut w);
    let now = Instant::now();
    assert_eq!(w.poll_finish_close(check, now), None);
    let mut flow = FileLifecycle::default();
    let job = flow.start_save(w.file_source()).expect("ordinary save");
    let work = w.start_write(&mut flow, job).expect("admitted");
    assert_eq!(w.verification_deadline(), None);
    assert_eq!(w.close_origin(), None);
    assert_eq!(w.poll_finish_close(check, now), Some(CloseStep::Stale));
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(FILES)),
        Some((_, FileCompletion::Saved))
    ));
    assert_eq!(w.poll_finish_close(check, now), Some(CloseStep::Stale));
    assert_eq!(w.count(), 1);
    let next = w
        .begin_close_check(CloseScope::Window, now)
        .expect("new attempt");
    assert!(matches!(
        w.poll_close_check(next, next.deadline()),
        ClosePoll::Ready
    ));
    assert!(!question(&mut w).1.offers_close_anyway());
    w.cancel_close();
}
