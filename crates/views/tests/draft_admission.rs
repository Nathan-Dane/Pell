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
