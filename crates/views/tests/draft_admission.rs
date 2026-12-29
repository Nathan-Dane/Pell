#![cfg(any(target_os = "linux", target_os = "macos"))]

use pell_actions::{
    OpenId, Rejection,
    draft::{DraftIdentity, Keeper, Protection, RestoredDraft, Setting, Unprotected},
};
use pell_format_core::Format;
use pell_format_tabular::Delimited;
use pell_views::{
    presentation::{Gallery, Inspection, Presenter, ReadError, TableEdit, files::Files},
    surface::Builtin,
    window::{
        Screen, WindowSessions,
        recovery::{DraftStatus, DraftWake},
    },
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(10);

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temp")
            .join(format!("pell-admission-{name}-{}", std::process::id()));
        fs::create_dir(&path).expect("fresh folder");
        Self(path)
    }

    fn keeper(
        &self,
        read: impl FnMut() -> Setting + Send + 'static,
    ) -> (Keeper, mpsc::Receiver<()>) {
        let (wake, events) = mpsc::channel();
        let mut read = read;
        let keeper = Keeper::start(
            self.0.join("drafts"),
            move || Ok(read()),
            move || {
                let _ = wake.send(());
            },
        )
        .expect("keeper");
        (keeper, events)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn note() -> Screen {
    Screen::Example(Presenter::untitled())
}

fn type_text(window: &mut WindowSessions, text: &str) {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("editor")
    };
    p.insert_source(&p.source_input().expect("input"), None, text)
        .expect("edit");
}

fn pass(window: &mut WindowSessions) -> Vec<DraftStatus> {
    let mut pass = window.draft_pass();
    std::iter::from_fn(|| window.refresh_draft(&mut pass)).collect()
}

fn wait_for<T>(events: &mpsc::Receiver<()>, mut condition: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(value) = condition() {
            return value;
        }
        let remaining = end
            .checked_duration_since(Instant::now())
            .expect("keeper timeout");
        events.recv_timeout(remaining).expect("keeper wake");
    }
}

fn status(window: &mut WindowSessions, open: OpenId) -> DraftStatus {
    pass(window)
        .into_iter()
        .find(|s| s.open == open)
        .expect("open tab")
}

fn attached(status: DraftStatus) -> Protection {
    status.protection.expect("eligible").expect("attached")
}

fn durable(
    window: &mut WindowSessions,
    open: OpenId,
    events: &mpsc::Receiver<()>,
) -> DraftIdentity {
    wait_for(events, || {
        let s = status(window, open);
        let p = attached(s);
        if p.owed || p.pending || p.lag != 0 || p.paused || p.failure.is_some() {
            return None;
        }
        assert_eq!(s.wake, None);
        p.draft
    })
}

fn restore(keeper: &Keeper, id: DraftIdentity) -> RestoredDraft {
    let end = Instant::now() + WAIT;
    loop {
        // The worker may still be releasing its lease after window drop.
        let reply = keeper
            .restore(id)
            .expect("request")
            .recv_timeout(WAIT)
            .expect("reply");
        match reply {
            Ok(copy) => return copy,
            Err(pell_actions::draft::RestoreError::Read(error))
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end => {}
            Err(error) => panic!("restore failed: {error:?}"),
        }
    }
}

#[test]
fn stalled_keeper_does_not_block_any_route_and_parked_edits_catch_up() {
    let folder = Folder::new("stall");
    let (release, gate) = mpsc::channel();
    let (entered, blocked) = mpsc::channel();
    let mut first = true;
    let (keeper, events) = folder.keeper(move || {
        if std::mem::take(&mut first) {
            entered.send(()).expect("signal");
            gate.recv_timeout(WAIT).expect("release");
        }
        Setting::On
    });
    keeper.check_setting();
    blocked.recv_timeout(WAIT).expect("stalled");
    let mut window = WindowSessions::new_with_keeper(note(), keeper.clone());
    let initial = window.active_id().expect("initial");
    type_text(&mut window, "a");
    type_text(&mut window, "b");
    let parked = window.add_background(note());
    assert_eq!(window.active_id(), Some(initial));
    assert!(window.activate(parked));
    type_text(&mut window, "parked");
    window.add(note());
    let replaced = window.replace_active(note());
    type_text(&mut window, "replacement");
    let mut other = WindowSessions::empty_with_keeper(keeper.clone());
    let added = other.add(note());
    type_text(&mut other, "added");

    let first = pass(&mut window);
    assert_eq!(first.len(), 3);
    assert_eq!(first[0].open, initial);
    assert_eq!(attached(first[0]).lag, 2);
    assert_eq!(first[0].wake, Some(DraftWake::Keeper));
    assert_eq!(attached(first[1]).lag, 1);
    assert_eq!(attached(first[2]).lag, 1);
    assert_eq!(pass(&mut window)[0].open, parked);
    assert_eq!(attached(status(&mut other, added)).lag, 1);

    // Saturate the mailbox without creating any more documents.
    let mut requests = Vec::new();
    while let Ok(request) = keeper.list() {
        requests.push(request);
    }
    let busy = other.add(note());
    type_text(&mut other, "during failure");
    let failed = status(&mut other, busy);
    assert_eq!(failed.protection, Some(Err(Unprotected::Busy)));
    assert_eq!(failed.wake, Some(DraftWake::Keeper));
    release.send(()).expect("resume");
    requests
        .last()
        .expect("queued")
        .recv_timeout(WAIT)
        .expect("mailbox drained")
        .expect("listing");
    let id = durable(&mut window, initial, &events);
    assert_eq!(window.active_id(), Some(replaced));
    durable(&mut other, busy, &events);
    drop(window);
    let p = Presenter::restored(restore(&keeper, id).session);
    assert_eq!(p.draft().expect("bytes").text(), "ab");
}

#[test]
fn temporary_failure_reports_a_deadline_and_retry_repairs_a_parked_draft() {
    let folder = Folder::new("retry");
    let missing = folder.0.join("missing");
    let (wake, events) = mpsc::channel();
    let keeper = Keeper::start(
        missing.join("drafts"),
        || Ok(Setting::On),
        move || {
            let _ = wake.send(());
        },
    )
    .expect("keeper");
    let mut window = WindowSessions::new_with_keeper(note(), keeper);
    let open = window.active_id().expect("note");
    type_text(&mut window, "before");
    let failed = wait_for(&events, || {
        let s = status(&mut window, open);
        attached(s).failure.map(|_| s)
    });
    assert_eq!(
        failed.wake,
        Some(DraftWake::RetryAt(
            attached(failed).retry_at.expect("deadline")
        ))
    );
    type_text(&mut window, " after");
    let front = window.add(note());
    fs::create_dir(missing).expect("repair");
    window.retry_drafts().expect("retry");
    durable(&mut window, open, &events);
    assert_eq!(window.active_id(), Some(front));
}

#[test]
fn excluded_screens_and_windows_without_a_keeper_do_no_work() {
    let folder = Folder::new("excluded");
    let (keeper, _) = folder.keeper(|| Setting::On);
    let mut window = WindowSessions::empty_with_keeper(keeper);
    window.add(Screen::Example(Presenter::source_fixture()));
    window.add(Screen::Example(Presenter::gallery(Gallery::default())));
    window.add_background(Screen::Inspection(Inspection::new(|_| {
        Err(ReadError::Failed)
    })));
    let statuses = pass(&mut window);
    assert_eq!(statuses.len(), 3);
    assert!(
        statuses
            .iter()
            .all(|s| s.protection.is_none() && s.wake.is_none())
    );
    let mut plain = WindowSessions::new(note());
    type_text(&mut plain, "plain");
    assert!(pass(&mut plain).is_empty());
    assert_eq!(plain.retry_drafts(), Err(Rejection::Unavailable));
    assert!(!folder.0.join("drafts").exists());
}

#[test]
fn table_capture_and_paused_restored_copy_keep_label_bom_and_record_endings() {
    const CSV: &[Builtin] = &[Builtin::Delimited(&Delimited {
        format: Format {
            id: "csv",
            extensions: &["csv"],
        },
        delimiter: b',',
        quote: Some(b'"'),
        alternates: b";",
    })];
    let folder = Folder::new("table");
    let on = Arc::new(AtomicBool::new(true));
    let setting = on.clone();
    let (keeper, events) = folder.keeper(move || {
        if setting.load(Ordering::Acquire) {
            Setting::On
        } else {
            Setting::Off
        }
    });
    let path = folder.0.join("rows.csv");
    let original = "\u{feff}name,size\r\na,1\r\nb,2\r\n";
    fs::write(&path, original).expect("fixture");
    let screen = Files::native(CSV).open(path.clone()).expect("open").into();
    let mut window = WindowSessions::new_with_keeper(screen, keeper.clone());
    let mut grid = window.active_table_mut().expect("table");
    grid.set_selected(Some((1, 0)));
    let key = grid.surface_key();
    let edit = window
        .start_table_edit(key, TableEdit::Replace("edited".into()))
        .expect("edit");
    assert_eq!(
        window.deliver_table_move(edit.run(|| false).expect("plan")),
        Ok(true)
    );
    let id = durable(&mut window, key.open, &events);
    drop(window);
    let recovered = restore(&keeper, id);
    assert_eq!(recovered.label, "rows.csv");
    on.store(false, Ordering::Release);
    keeper.check_setting();
    wait_for(&events, || keeper.paused().then_some(()));
    let mut window = WindowSessions::empty_with_keeper(keeper.clone());
    let copy = window.add_restored(recovered);
    assert!(window.active().expect("copy").dirty());
    assert!(window.active().expect("copy").path().is_none());
    let active = window.add(note());
    let s = status(&mut window, copy);
    let p = attached(s);
    assert!(p.paused && p.owed && !p.pending);
    assert_eq!(p.lag, 0);
    assert_eq!(s.wake, None);
    on.store(true, Ordering::Release);
    window.retry_drafts().expect("retry");
    let fresh = durable(&mut window, copy, &events);
    assert_ne!(id, fresh);
    assert_eq!(window.active_id(), Some(active));
    drop(window);
    let recovered = restore(&keeper, fresh);
    assert_eq!(recovered.label, "rows.csv");
    let p = Presenter::restored(recovered.session);
    assert_eq!(
        p.draft().expect("bytes").text(),
        "\u{feff}name,size\r\nedited,1\r\nb,2\r\n"
    );
    assert_eq!(fs::read(path).expect("original"), original.as_bytes());
}

#[test]
fn undo_to_empty_retires_the_durable_draft_on_the_next_pass() {
    let folder = Folder::new("undo");
    let (keeper, events) = folder.keeper(|| Setting::On);
    let mut window = WindowSessions::new_with_keeper(note(), keeper);
    let open = window.active_id().expect("note");
    type_text(&mut window, "temporary");
    durable(&mut window, open, &events);
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("editor")
    };
    p.source_command(
        &p.source_input().expect("source"),
        pell_views::presentation::SourceCommand::Undo,
    )
    .expect("undo");
    assert!(!p.needs_confirmation());
    for _ in 0..3 {
        let s = status(&mut window, open);
        let protection = attached(s);
        assert_eq!(protection.draft, None);
        assert!(!protection.pending && !protection.owed);
        assert_eq!(s.wake, None);
    }
}

fn ids(keeper: &Keeper) -> Vec<DraftIdentity> {
    keeper
        .list()
        .expect("list")
        .recv_timeout(WAIT)
        .expect("reply")
        .expect("listing")
        .ids
}

fn save_as(window: &mut WindowSessions) {
    use pell_views::{
        operations::{FileCompletion, FileKind, FileLifecycle, PickerCompletion},
        presentation::files::{CheckedFiles, DiskVersion},
    };
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let source = window.file_source();
    let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, source, Ok::<_, ()>(Some("renamed.txt".into())))
    else {
        panic!("save as")
    };
    let work = window.start_write(&mut flow, job).expect("admitted");
    let mut files = Files::native(&[]);
    files.checked = CheckedFiles::Fixture(pell_actions::files::Fixture {
        same_destination: |a, b| Ok(a == b),
        same_object: |_, _| Ok(false),
        probe: |_| Err(std::io::ErrorKind::NotFound.into()),
        replace: |_, _, _| unreachable!(),
        create: |_, (prefix, body)| {
            let mut text = prefix.to_owned();
            text.extend(body.chunks(0..body.len_bytes()).expect("chunks"));
            Ok(DiskVersion::settled_fixture(text, 1))
        },
    });
    assert!(matches!(
        window.deliver_write(&mut flow, work.execute(files)),
        Some((_, FileCompletion::Saved))
    ));
    assert!(!window.active().expect("saved").needs_confirmation());
}

#[test]
fn settled_save_as_rotates_idle_and_durable_captures_before_the_next_edit() {
    for old in [false, true] {
        let folder = Folder::new("rename");
        let (keeper, events) = folder.keeper(|| Setting::On);
        let mut window = WindowSessions::new_with_keeper(note(), keeper.clone());
        let open = window.active_id().expect("note");
        let previous = old.then(|| {
            type_text(&mut window, "before");
            durable(&mut window, open, &events)
        });
        save_as(&mut window);
        // No intervening pass. This edit must reach a different capture.
        type_text(&mut window, "after");
        let fresh = durable(&mut window, open, &events);
        assert_ne!(previous, Some(fresh));
        drop(window);
        let (reader, _) = folder.keeper(|| Setting::On);
        wait_for(&events, || (ids(&reader) == [fresh]).then_some(()));
        let copy = restore(&reader, fresh);
        assert_eq!(copy.label, "renamed.txt");
        assert_eq!(
            Presenter::restored(copy.session)
                .draft()
                .expect("text")
                .text(),
            if old { "beforeafter" } else { "after" }
        );
    }
}

#[test]
fn settled_rename_forgets_a_restored_label_still_waiting_for_admission() {
    let folder = Folder::new("label");
    let (writer, events) = folder.keeper(|| Setting::On);
    let mut source = WindowSessions::new_with_keeper(note(), writer.clone());
    let owner = source.active_id().expect("note");
    type_text(&mut source, "old");
    let original = durable(&mut source, owner, &events);
    drop(source);
    let restored = restore(&writer, original);
    let (release, gate) = mpsc::channel();
    let (entered, blocked) = mpsc::channel();
    let mut first = true;
    let (keeper, events) = folder.keeper(move || {
        if std::mem::take(&mut first) {
            entered.send(()).expect("entered");
            gate.recv_timeout(WAIT).expect("release");
        }
        Setting::On
    });
    keeper.check_setting();
    blocked.recv_timeout(WAIT).expect("stalled");
    let mut queued = Vec::new();
    while let Ok(reply) = keeper.list() {
        queued.push(reply);
    }
    let mut window = WindowSessions::empty_with_keeper(keeper.clone());
    let open = window.add_restored(restored);
    assert_eq!(
        status(&mut window, open).protection,
        Some(Err(Unprotected::Busy))
    );
    save_as(&mut window);
    type_text(&mut window, "new");
    release.send(()).expect("release");
    queued
        .last()
        .expect("queued")
        .recv_timeout(WAIT)
        .expect("drained")
        .expect("listing");
    let fresh = durable(&mut window, open, &events);
    drop(window);
    let (reader, _) = folder.keeper(|| Setting::On);
    assert_eq!(restore(&reader, fresh).label, "renamed.txt");
    assert!(ids(&reader).contains(&original));
}

#[test]
fn replacement_retires_only_the_emptied_note() {
    let folder = Folder::new("replace");
    let (keeper, events) = folder.keeper(|| Setting::On);
    let mut w = WindowSessions::new_with_keeper(note(), keeper.clone());
    let open = w.active_id().expect("note");
    type_text(&mut w, "keep");
    let keep = durable(&mut w, open, &events);
    let empty = w.replace_active(note());
    type_text(&mut w, "temporary");
    durable(&mut w, empty, &events);
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    p.source_command(
        &p.source_input().expect("input"),
        pell_views::presentation::SourceCommand::Undo,
    )
    .expect("undo");
    let path = folder.0.join("opened.txt");
    fs::write(&path, "opened").expect("fixture");
    w.replace_active(Files::native(&[]).open(path).expect("open").into());
    let (reader, _) = folder.keeper(|| Setting::On);
    wait_for(&events, || (ids(&reader) == [keep]).then_some(()));
    assert_eq!(
        Presenter::restored(restore(&reader, keep).session)
            .draft()
            .expect("bytes")
            .text(),
        "keep"
    );
}

#[test]
fn discarding_a_restored_tab_preserves_its_source_and_the_other_tab() {
    use pell_views::{
        CloseStep,
        operations::{ClosePoll, CloseScope, FileLifecycle, Transition},
        presentation::CloseAnswer,
        window::recovery::DiscardResult,
    };
    let folder = Folder::new("discard-copy");
    let (keeper, events) = folder.keeper(|| Setting::On);
    let mut source = WindowSessions::new_with_keeper(note(), keeper.clone());
    let owner = source.active_id().expect("owner");
    type_text(&mut source, "original");
    let original = durable(&mut source, owner, &events);
    drop(source);
    let mut w = WindowSessions::new_with_keeper(note(), keeper.clone());
    let parked = w.active_id().expect("parked");
    type_text(&mut w, "parked");
    let keep = durable(&mut w, parked, &events);
    let copy = w.add_restored(restore(&keeper, original));
    let discarded = durable(&mut w, copy, &events);
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Tab, now).expect("tab");
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    let Transition::Confirm(d) = w.close_decision() else {
        panic!("question")
    };
    let request = d.request();
    let mut flow = FileLifecycle::default();
    flow.set_decision(d);
    assert!(matches!(
        flow.answer_leave(&mut w, request, CloseAnswer::Discard),
        Some(Transition::Proceed(_))
    ));
    assert_eq!(w.finish_close(), CloseStep::Removed(copy));
    assert_eq!(
        wait_for(&events, || w.take_discard_result()),
        DiscardResult::Removed
    );
    assert_eq!(w.take_discard_result(), None);
    assert_eq!(durable(&mut w, parked, &events), keep);
    drop(w);
    let (reader, _) = folder.keeper(|| Setting::On);
    let remaining = ids(&reader);
    assert_eq!(remaining.len(), 2);
    assert!(!remaining.contains(&discarded));
    for (id, text) in [(original, "original"), (keep, "parked")] {
        assert!(remaining.contains(&id));
        assert_eq!(
            Presenter::restored(restore(&reader, id).session)
                .draft()
                .expect("bytes")
                .text(),
            text
        );
    }
    let mut terminal = WindowSessions::empty_with_keeper(keeper);
    let check = terminal
        .begin_close_check(CloseScope::Window, now)
        .expect("window");
    assert!(matches!(
        terminal.poll_close_check(check, now),
        ClosePoll::Ready
    ));
    assert_eq!(terminal.finish_close(), CloseStep::Window);
    assert!(terminal.poll_removals(now));
    terminal.add_restored(restore(&reader, original));
    assert!(terminal.is_terminal());
    assert!(pass(&mut terminal).is_empty());
}
