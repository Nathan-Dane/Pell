use pell_actions::{
    CloseStep, EDITABLE_LIMIT,
    command::{Access, FILES_LIST, ListedOpen, OPEN_LISTED, OpenFailure},
};
use pell_mcp::files::{Client, Grant, Refusal, Request};
use pell_views::{
    operations::{ClosePoll, CloseRefusal, CloseScope, OpenResult, OpenWork, Transition},
    presentation::{Presenter, files::Files, sidebar::Target},
    surface::{Builtin, PLAIN_TEXT},
    window::{HostInput, Screen, WindowSessions, browser::Browser},
};
use std::{fs, io, path::PathBuf};

struct Folder(PathBuf);

impl Folder {
    fn new(case: &str) -> io::Result<Self> {
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-files-mcp-{case}-{}", std::process::id()));
        fs::create_dir(&path)?;
        let folder = Self(path);
        fs::write(folder.0.join("note.txt"), "saved")?;
        Ok(folder)
    }

    fn browse(&self, window: &mut WindowSessions) -> Grant {
        let browser = window.browser_mut();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(self.0.clone())));
        settle(window);
        Grant::new(&window.files_port()).expect("folder grant")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn files() -> Files {
    static TYPES: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT)];
    Files::native(TYPES)
}

fn window() -> WindowSessions {
    WindowSessions::new(Screen::Example(Presenter::untitled()))
}

fn step(browser: &mut Browser) -> bool {
    let Some(work) = browser.next_work() else {
        return false;
    };
    let reply = std::thread::spawn(move || work.run())
        .join()
        .expect("browser worker");
    browser.deliver(reply);
    true
}

fn settle(window: &mut WindowSessions) {
    while step(window.browser_mut()) {}
}

fn target(w: &mut WindowSessions, grant: &Grant, name: &str) -> Target {
    let row = Client::new(grant, w.files_port())
        .list(0)
        .expect("list")
        .rows
        .into_iter()
        .find(|row| row.name == name)
        .expect("visible row");
    assert_eq!(row.id, row.target.key().id());
    row.target
}

fn start(w: &mut WindowSessions, grant: &Grant, row: Target) -> Request {
    let mut client = Client::new(grant, w.files_port());
    let request = client.open_listed(row).expect("start");
    assert_eq!(client.outcome(&request), Ok(None));
    request
}

fn deliver(w: &mut WindowSessions, request: &Request) {
    let work = w.take_listed_work().expect("queued read");
    assert_eq!(work.generation(), request.id());
    assert!(matches!(w.finish_open(execute(work)), OpenResult::Ignore));
    settle(w);
}

fn installed(w: &mut WindowSessions, grant: &Grant, request: &Request) -> ListedOpen {
    let opened = Client::new(grant, w.files_port())
        .outcome(request)
        .expect("authorized")
        .expect("installed");
    assert!(!opened.already_open);
    opened
}

fn execute(work: OpenWork) -> pell_views::operations::OpenReply {
    std::thread::spawn(move || work.execute(files()))
        .join()
        .expect("worker")
}

#[test]
fn listed_open_reuses_dirty_owner_without_focus_history_or_text_authority() -> io::Result<()> {
    let folder = Folder::new("dirty")?;
    let mut w = window();
    let initial = w.active_id().expect("initial");
    let document = pell_mcp::Grant::new(&w.document_port(initial, HostInput::Idle), Access::Read)
        .expect("initial document only");
    let grant = folder.browse(&mut w);
    assert_eq!(WindowSessions::OPEN_LISTED, OPEN_LISTED);
    assert_eq!(
        WindowSessions::REFRESH_FILES,
        pell_contracts::REFRESH.definition()
    );
    assert!(pell_mcp::commands().ends_with(&[
        FILES_LIST,
        OPEN_LISTED,
        pell_contracts::COLLAPSE_ALL.definition(),
        WindowSessions::REFRESH_FILES,
        pell_contracts::FULL.definition(),
        pell_contracts::RESTORE.definition(),
    ]));
    let note = target(&mut w, &grant, "note.txt");
    let request = start(&mut w, &grant, note);
    deliver(&mut w, &request);
    let opened = installed(&mut w, &grant, &request);
    assert_eq!(w.active_id(), Some(initial));
    assert_eq!(
        pell_mcp::Client::new(
            &document,
            &mut w.document_port(opened.open, HostInput::Idle)
        )
        .read(),
        Err(pell_mcp::Refusal::Denied)
    );

    assert!(w.activate(opened.open));
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    p.insert_source(&p.source_capture().expect("source"), None, "draft ")
        .expect("edit");
    let dirty = p.draft().expect("dirty").text().to_owned();
    assert!(w.activate(initial));
    fs::hard_link(folder.0.join("note.txt"), folder.0.join("other.txt"))?;
    w.browser_mut().refresh();
    settle(&mut w);
    let alias = target(&mut w, &grant, "other.txt");
    assert!(w.browser_mut().focus(&note));
    let focus = w.browser().focused_row();
    let again = start(&mut w, &grant, alias);
    deliver(&mut w, &again);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&again),
        Ok(Some(ListedOpen {
            already_open: true,
            ..opened
        }))
    );
    assert_eq!(w.count(), 2);
    assert_eq!(w.active_id(), Some(initial));
    assert_eq!(w.browser().focused_row(), focus);
    assert!(w.activate(opened.open));
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    assert_eq!(p.draft().expect("kept").text(), dirty);
    p.activate(p.present().undo.activation.expect("undo"));
    assert_eq!(p.draft().expect("original").text(), "saved");
    assert_eq!(fs::read(folder.0.join("note.txt"))?, b"saved");
    Ok(())
}

#[test]
fn sort_size_discovery_does_not_issue_window_authority() {
    use pell_views::window::{SidebarAction, SidebarMode};

    let mut w = window();
    let active = w.active_id().expect("initial");
    let read = pell_mcp::Grant::new(&w.document_port(active, HostInput::Idle), Access::Read)
        .expect("document only");
    let snapshot = |w: &mut WindowSessions| {
        pell_mcp::Client::new(&read, &mut w.document_port(active, HostInput::Idle))
            .read()
            .expect("same document")
    };
    let before = snapshot(&mut w);
    for (mode, action) in [
        (SidebarMode::Dock, SidebarAction::Full),
        (SidebarMode::Full, SidebarAction::Restore),
    ] {
        let binding = w.capture_sort(7, mode).expect("host menu");
        let definition = action.command().definition();
        assert!(pell_mcp::commands().contains(&definition));
        assert_eq!(definition.access, &[Access::View]);
        assert!(
            pell_mcp::Grant::new(
                &w.document_port(active, HostInput::Idle),
                definition.access[0],
            )
            .is_none()
        );
        assert!(Grant::new(&w.files_port()).is_none());
        assert_eq!(
            w.resize_sidebar(binding.resize, action, 7, mode, Some(HostInput::Idle)),
            Ok(action)
        );
        assert_eq!(w.active_id(), Some(active));
        assert_eq!(snapshot(&mut w), before);
        assert!(w.browser_mut().next_work().is_none());
    }
}

#[test]
fn open_never_authorizes_collapse_or_consumes_the_host_binding() -> io::Result<()> {
    let folder = Folder::new("collapse")?;
    fs::create_dir(folder.0.join("sub"))?;
    fs::write(folder.0.join("sub/inner.txt"), "saved")?;
    let mut w = window();
    let active = w.active_id();
    let mut grant = folder.browse(&mut w);
    let sub = target(&mut w, &grant, "sub");
    assert!(w.browser_mut().toggle(&sub));
    settle(&mut w);
    let inner = target(&mut w, &grant, "inner.txt");
    assert!(w.browser_mut().focus(&inner));
    let call = w.capture_collapse(7).expect("host option");
    assert_eq!(
        Client::new(&grant, w.files_port()).collapse_all(),
        Err(Refusal::Denied)
    );
    assert_eq!(target(&mut w, &grant, "inner.txt"), inner);
    grant.revoke();
    assert_eq!(
        Client::new(&grant, w.files_port()).collapse_all(),
        Err(Refusal::Denied)
    );
    let result = w
        .collapse_all(call, 7, Some(HostInput::Idle))
        .expect("host");
    assert!(result.changed);
    assert_eq!(result.focused, Some(sub.key().id()));
    assert_eq!(w.active_id(), active);
    assert!(!w.opening());
    Ok(())
}

#[test]
fn hidden_rows_and_retired_visits_never_authorize_an_open() -> io::Result<()> {
    let folder = Folder::new("visit")?;
    fs::create_dir(folder.0.join("sub"))?;
    let mut w = window();
    assert!(Grant::new(&w.files_port()).is_none());
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let sub = target(&mut w, &grant, "sub");
    let mut other = window();
    let other_grant = folder.browse(&mut other);
    assert!(matches!(
        Client::new(&grant, other.files_port()).list(0),
        Err(Refusal::Denied)
    ));
    assert!(matches!(
        Client::new(&other_grant, other.files_port()).open_listed(note),
        Err(Refusal::Rejected(OpenFailure::Stale))
    ));
    w.browser_mut().set_filter("sub");
    settle(&mut w);
    {
        let mut client = Client::new(&grant, w.files_port());
        let rows = client.list(0).expect("filtered").rows;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].folder.is_some());
        assert!(matches!(
            client.open_listed(note),
            Err(Refusal::Rejected(OpenFailure::Stale))
        ));
    }
    assert!(w.browser_mut().enter(&sub));
    assert!(w.browser_mut().back());
    settle(&mut w);
    {
        let mut retired = Client::new(&grant, w.files_port());
        assert!(matches!(retired.list(0), Err(Refusal::Denied)));
        assert!(matches!(retired.open_listed(note), Err(Refusal::Denied)));
    }
    assert!(!w.opening());
    assert_eq!(w.count(), 1);
    Ok(())
}

#[test]
fn only_the_initiating_live_grant_can_observe_a_request() -> io::Result<()> {
    let folder = Folder::new("grant")?;
    let mut w = window();
    let mut grant = folder.browse(&mut w);
    let second = Grant::new(&w.files_port()).expect("same visit");
    let note = target(&mut w, &grant, "note.txt");
    let request = start(&mut w, &grant, note);
    fs::rename(folder.0.join("note.txt"), folder.0.join("moved.txt"))?;
    deliver(&mut w, &request);
    assert_eq!(
        Client::new(&second, w.files_port()).outcome(&request),
        Err(Refusal::Denied)
    );
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Err(Refusal::Rejected(OpenFailure::Gone))
    );
    grant.revoke();
    {
        let mut client = Client::new(&grant, w.files_port());
        assert_eq!(client.outcome(&request), Err(Refusal::Denied));
        assert!(matches!(client.open_listed(note), Err(Refusal::Denied)));
        assert!(matches!(client.list(0), Err(Refusal::Denied)));
    }
    assert_eq!(w.count(), 1);
    assert!(!w.opening());
    Ok(())
}

#[test]
fn first_delivery_in_an_empty_window_stays_active_across_an_ownership_retry() -> io::Result<()> {
    let folder = Folder::new("empty")?;
    fs::write(folder.0.join("other.txt"), "other")?;
    let mut w = WindowSessions::empty();
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let other = target(&mut w, &grant, "other.txt");
    assert!(w.browser_mut().focus(&note));
    let focus = w.browser().focused_row();
    let first = start(&mut w, &grant, note);
    let second = start(&mut w, &grant, other);
    let pending = w.take_listed_work().expect("first read");
    assert_eq!(pending.generation(), first.id());
    let reply = execute(pending);
    assert_eq!(w.count(), 0);
    assert_eq!(w.active_id(), None);

    deliver(&mut w, &second);
    let active = installed(&mut w, &grant, &second);
    assert_eq!(w.count(), 1);
    assert_eq!(w.active_id(), Some(active.open));
    assert_eq!(w.browser().focused_row(), focus);
    let OpenResult::Retry(retry) = w.finish_open(reply) else {
        panic!("the newly installed owner needs checking")
    };
    settle(&mut w);
    assert_eq!(retry.generation(), first.id());
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&first),
        Ok(None)
    );
    assert!(matches!(w.finish_open(execute(retry)), OpenResult::Ignore));
    settle(&mut w);
    let background = installed(&mut w, &grant, &first);
    assert_ne!(background.open, active.open);
    assert_eq!(w.active_id(), Some(active.open));
    assert_eq!(w.count(), 2);
    assert_eq!(w.browser().focused_row(), focus);
    assert!(!w.opening());
    Ok(())
}

#[test]
fn window_close_abandons_a_listed_read_even_after_cancel() -> io::Result<()> {
    let folder = Folder::new("closing")?;
    let mut w = window();
    let initial = w.active_id();
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let request = start(&mut w, &grant, note);
    let work = w.take_listed_work().expect("queued read");
    assert_eq!(work.generation(), request.id());
    let reply = execute(work);
    assert!(reply.succeeded());
    let queued = start(&mut w, &grant, note);
    let paths = [folder.0.join("note.txt"), folder.0.join("other.txt")];
    fs::write(&paths[1], "other")?;
    for path in &paths {
        assert!(w.queue_system_open(path.clone()));
    }
    let now = std::time::Instant::now();
    assert!(w.begin_close_check(CloseScope::Tab, now).is_err());
    assert!(matches!(w.finish_close(), CloseStep::Stale));
    let check = w
        .begin_close_check(CloseScope::Window, now)
        .expect("close window");
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&queued),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Ok(None)
    );
    assert!(w.take_listed_work().is_none());
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert_eq!(w.count(), 1);
    w.cancel_close();
    assert!(!w.opening());
    for path in paths {
        let restored = execute(w.start_system_open().expect("restored path"));
        assert_eq!(restored.path(), path);
        assert!(w.stage_system_reply(restored).is_none());
        assert!(matches!(
            w.next_system_result(),
            Some((_, OpenResult::Opened(_, false)))
        ));
        settle(&mut w);
    }
    assert!(w.start_system_open().is_none());
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Ok(None)
    );
    assert!(matches!(w.finish_open(reply), OpenResult::Ignore));
    settle(&mut w);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    assert_eq!(w.count(), 1);
    assert_eq!(w.active_id(), initial);
    assert!(w.take_listed_work().is_none());
    assert!(w.start_system_open().is_none());
    let fresh = start(&mut w, &grant, note);
    deliver(&mut w, &fresh);
    installed(&mut w, &grant, &fresh);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&queued),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    Ok(())
}

#[test]
fn queued_reads_free_slots_at_close_but_a_retry_waits_for_delivery() -> io::Result<()> {
    let folder = Folder::new("slots")?;
    let mut w = WindowSessions::empty();
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let pending = start(&mut w, &grant, note);
    let reply = execute(w.take_listed_work().expect("first read"));
    let owner = start(&mut w, &grant, note);
    deliver(&mut w, &owner);
    let OpenResult::Retry(retry) = w.finish_open(reply) else {
        panic!("new owner")
    };
    settle(&mut w);
    assert_eq!(retry.generation(), pending.id());
    let now = std::time::Instant::now();
    let fill_and_cancel = |w: &mut WindowSessions, slots| {
        let queued: Vec<_> = (0..slots).map(|_| start(w, &grant, note)).collect();
        assert!(matches!(
            Client::new(&grant, w.files_port()).open_listed(note),
            Err(Refusal::Rejected(OpenFailure::Busy))
        ));
        w.begin_close_check(CloseScope::Window, now)
            .expect("preflight");
        w.cancel_close();
        assert!(w.take_listed_work().is_none());
        let client = Client::new(&grant, w.files_port());
        for request in queued {
            assert_eq!(
                client.outcome(&request),
                Err(Refusal::Rejected(OpenFailure::Cancelled))
            );
        }
    };
    // A second close reuses all seven queued slots while the retry is still out.
    fill_and_cancel(&mut w, 7);
    fill_and_cancel(&mut w, 7);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&pending),
        Ok(None)
    );
    assert!(matches!(w.finish_open(execute(retry)), OpenResult::Ignore));
    settle(&mut w);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&pending),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    fill_and_cancel(&mut w, 8);
    assert_eq!(w.count(), 1);
    Ok(())
}

#[test]
fn refused_window_close_leaves_the_listed_read_available() -> io::Result<()> {
    let folder = Folder::new("composition")?;
    let mut w = window();
    let active = w.active_id().expect("editor");
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let queued = start(&mut w, &grant, note);
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    p.mark_source(&p.source_capture().expect("source"), None, "日", None)
        .expect("composition");
    assert!(matches!(
        w.begin_close_check(CloseScope::Window, std::time::Instant::now()),
        Err(CloseRefusal::Composing(id)) if id == active
    ));
    assert!(w.opening());
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&queued),
        Ok(None)
    );
    deliver(&mut w, &queued);
    installed(&mut w, &grant, &queued);
    assert_eq!(w.active_id(), Some(active));
    Ok(())
}

#[test]
fn opening_after_last_tab_removal_does_not_transfer_document_access() -> io::Result<()> {
    let folder = Folder::new("removed")?;
    let mut w = window();
    let initial = w.active_id().expect("initial");
    let document = pell_mcp::Grant::new(&w.document_port(initial, HostInput::Idle), Access::Read)
        .expect("initial document only");
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let now = std::time::Instant::now();
    let check = w
        .begin_close_check(CloseScope::Tab, now)
        .expect("close tab");
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert_eq!(w.finish_close(), CloseStep::Removed(initial));
    assert_eq!(w.count(), 0);
    let request = start(&mut w, &grant, note);
    deliver(&mut w, &request);
    let opened = installed(&mut w, &grant, &request);
    assert_eq!(w.count(), 1);
    assert_eq!(w.active_id(), Some(opened.open));
    assert_eq!(
        pell_mcp::Client::new(
            &document,
            &mut w.document_port(opened.open, HostInput::Idle)
        )
        .read(),
        Err(pell_mcp::Refusal::Denied)
    );
    Ok(())
}

fn assert_busy(w: &mut WindowSessions, grant: &Grant, note: Target) {
    let active = w.active_id();
    let focus = w.browser().focused_row();
    assert!(matches!(
        Client::new(grant, w.files_port()).open_listed(note),
        Err(Refusal::Rejected(OpenFailure::Busy))
    ));
    assert!(!w.opening());
    assert!(w.take_listed_work().is_none());
    assert_eq!(w.active_id(), active);
    assert_eq!(w.browser().focused_row(), focus);
    assert_eq!(w.take_close_notice(), None);
}

#[test]
fn listed_open_preserves_close_preflight_and_the_live_question() -> io::Result<()> {
    let folder = Folder::new("busy")?;
    fs::write(folder.0.join("hidden.txt"), "hidden")?;
    for scope in [CloseScope::Tab, CloseScope::Window] {
        let mut w = window();
        let Some(Screen::Example(p)) = w.active_mut() else {
            panic!("editor")
        };
        p.insert_source(&p.source_capture().expect("source"), None, "draft")
            .expect("edit");
        let grant = folder.browse(&mut w);
        let mut revoked = Grant::new(&w.files_port()).expect("same visit");
        revoked.revoke();
        let hidden = target(&mut w, &grant, "hidden.txt");
        w.browser_mut().set_filter("note");
        settle(&mut w);
        let note = target(&mut w, &grant, "note.txt");
        assert!(w.browser_mut().focus(&note));
        let now = std::time::Instant::now();
        let check = w.begin_close_check(scope, now).expect("preflight");
        assert!(matches!(
            Client::new(&revoked, w.files_port()).open_listed(hidden),
            Err(Refusal::Denied)
        ));
        assert!(matches!(
            Client::new(&grant, w.files_port()).open_listed(hidden),
            Err(Refusal::Rejected(OpenFailure::Stale))
        ));
        assert_busy(&mut w, &grant, note);
        assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
        let Transition::Confirm(decision) = w.close_decision() else {
            panic!("dirty tab")
        };
        assert_busy(&mut w, &grant, note);
        let Some(Screen::Example(p)) = w.active() else {
            panic!("editor")
        };
        assert!(p.pending_close() == Some(decision.request()));
        assert!(matches!(w.finish_close(), CloseStep::Stale));
        w.cancel_close();
        let fresh = start(&mut w, &grant, note);
        deliver(&mut w, &fresh);
        installed(&mut w, &grant, &fresh);
        assert_eq!(w.count(), 2);
    }
    Ok(())
}

#[test]
fn empty_window_rejects_listed_open_after_close_commit() -> io::Result<()> {
    use pell_actions::draft::{Keeper, Setting};

    let folder = Folder::new("terminal")?;
    let keeper = Keeper::start(folder.0.join("drafts"), || Ok(Setting::Off), || {})?;
    let mut w = WindowSessions::empty_with_keeper(keeper);
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let taken = start(&mut w, &grant, note);
    let late = execute(w.take_listed_work().expect("dispatched read"));
    assert!(late.succeeded());
    let queued = start(&mut w, &grant, note);
    let now = std::time::Instant::now();
    let check = w
        .begin_close_check(CloseScope::Window, now)
        .expect("preflight");
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&queued),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    assert_busy(&mut w, &grant, note);
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert_busy(&mut w, &grant, note);
    let arrivals = [folder.0.join("one.txt"), folder.0.join("two.txt")];
    for path in &arrivals {
        assert!(w.queue_system_open(path.clone()));
    }
    assert_eq!(w.finish_close(), CloseStep::Window);
    assert!(w.is_terminal());
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&taken),
        Ok(None)
    );
    assert!(matches!(w.finish_open(late), OpenResult::Ignore));
    settle(&mut w);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&taken),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    assert_eq!(w.take_terminal_paths(), arrivals);
    assert!(w.take_terminal_paths().is_empty());
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&queued),
        Err(Refusal::Rejected(OpenFailure::Cancelled))
    );
    assert!(matches!(
        Client::new(&grant, w.files_port()).open_listed(note),
        Err(Refusal::Rejected(OpenFailure::Stale))
    ));
    assert!(!w.opening());
    assert_eq!(w.count(), 0);
    Ok(())
}

#[test]
fn retry_keeps_the_pin_and_refuses_a_replacement_inspection() -> io::Result<()> {
    let folder = Folder::new("alias")?;
    let path = folder.0.join("note.txt");
    let mut w = window();
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let request = start(&mut w, &grant, note);
    let work = w.take_listed_work().expect("queued read");
    let reply = execute(work);
    assert!(reply.succeeded());

    fs::rename(&path, folder.0.join("old.txt"))?;
    fs::write(&path, vec![b'x'; EDITABLE_LIMIT + 1])?;
    #[cfg(unix)]
    let alias = {
        let link = folder.0.join("alias");
        std::os::unix::fs::symlink(&folder.0, &link)?;
        link.join("note.txt")
    };
    #[cfg(not(unix))]
    let alias = folder.0.join("NOTE.txt");
    let inspection = files()
        .open(if alias.try_exists()? {
            alias
        } else {
            path.clone()
        })
        .expect("replacement");
    let owner = w.add(inspection.into());
    assert!(matches!(w.active(), Some(Screen::Inspection(_))));
    let OpenResult::Retry(retry) = w.finish_open(reply) else {
        panic!("ownership must be checked again")
    };
    assert_eq!(retry.generation(), request.id());
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Ok(None)
    );
    assert!(matches!(w.finish_open(execute(retry)), OpenResult::Ignore));
    settle(&mut w);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Err(Refusal::Rejected(OpenFailure::EarlierVersion))
    );
    assert_eq!(w.active_id(), Some(owner));
    assert_eq!(w.count(), 2);
    assert!(!w.opening());
    assert_eq!(fs::read(path)?, vec![b'x'; EDITABLE_LIMIT + 1]);
    Ok(())
}

#[test]
fn failed_worker_releases_its_slot_and_does_not_consume_a_native_reply() -> io::Result<()> {
    let folder = Folder::new("worker")?;
    let mut w = window();
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let native = w.start_listed_open(&note, true).expect("native request");
    let request = start(&mut w, &grant, note);
    let failed = w.take_listed_work().expect("client work");
    assert_eq!(failed.generation(), request.id());
    assert!(matches!(
        w.fail_open(failed.generation(), folder.0.join("note.txt")),
        OpenResult::Ignore
    ));
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Err(Refusal::Rejected(OpenFailure::Read))
    );
    assert!(matches!(
        w.finish_open(execute(native)),
        OpenResult::Opened(_, true)
    ));
    settle(&mut w);
    assert!(!w.opening());
    Ok(())
}

#[test]
fn refresh_retires_rows_even_before_the_filter_repaints() -> io::Result<()> {
    let folder = Folder::new("refresh")?;
    let retired = folder.0.join("retired");
    fs::create_dir(&retired)?;
    for i in 0..129 {
        fs::write(folder.0.join(format!("match-{i:03}.txt")), b"")?;
    }
    let mut w = window();
    let grant = folder.browse(&mut w);
    w.browser_mut().set_filter("match");
    settle(&mut w);
    let note = target(&mut w, &grant, "match-000.txt");
    for i in 0..128 {
        let name = format!("match-{i:03}.txt");
        fs::rename(folder.0.join(&name), retired.join(name))?;
    }
    let browser = w.browser_mut();
    browser.refresh();
    while browser.resolve_file(&note).is_some() {
        assert!(step(browser), "refresh pending");
    }
    assert!(browser.is_filter_pending());
    assert_eq!(browser.count(), 129);
    {
        let mut client = Client::new(&grant, w.files_port());
        let first = client.list(0).expect("retired page");
        assert!(first.rows.is_empty());
        assert_eq!(first.next_offset, Some(128));
        let last = client
            .list(first.next_offset.expect("more rows"))
            .expect("last page");
        assert_eq!(last.rows.len(), 1);
        assert_eq!(last.rows[0].name, "match-128.txt");
        assert_eq!(last.next_offset, None);
        assert!(matches!(
            client.open_listed(note),
            Err(Refusal::Rejected(OpenFailure::Stale))
        ));
    }
    assert!(!w.opening());
    settle(&mut w);
    Ok(())
}
