use pell_actions::{
    CloseStep, EDITABLE_LIMIT,
    command::{Access, FILES_LIST, ListedOpen, OPEN_LISTED, OpenFailure},
};
use pell_mcp::files::{Client, Grant, Refusal, Request};
use pell_views::{
    operations::{ClosePoll, CloseScope, OpenResult, OpenWork},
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
    assert!(pell_mcp::commands().ends_with(&[FILES_LIST, OPEN_LISTED]));
    let note = target(&mut w, &grant, "note.txt");
    let request = start(&mut w, &grant, note);
    deliver(&mut w, &request);
    let opened = Client::new(&grant, w.files_port())
        .outcome(&request)
        .expect("authorized")
        .expect("installed");
    assert!(!opened.already_open);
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
fn empty_and_closing_windows_cannot_install_a_late_result() -> io::Result<()> {
    let folder = Folder::new("closing")?;
    let mut w = window();
    let grant = folder.browse(&mut w);
    let note = target(&mut w, &grant, "note.txt");
    let request = start(&mut w, &grant, note);
    let now = std::time::Instant::now();
    assert!(w.begin_close_check(CloseScope::Tab, now).is_none());
    assert!(matches!(w.finish_close(), CloseStep::Stale));
    let check = w
        .begin_close_check(CloseScope::Window, now)
        .expect("close window");
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    deliver(&mut w, &request);
    assert_eq!(
        Client::new(&grant, w.files_port()).outcome(&request),
        Err(Refusal::Rejected(OpenFailure::Stale))
    );
    assert_eq!(w.count(), 1);
    w.cancel_close();
    let check = w
        .begin_close_check(CloseScope::Tab, now)
        .expect("close tab");
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert!(matches!(w.finish_close(), CloseStep::Removed(_)));
    assert!(matches!(
        Client::new(&grant, w.files_port()).open_listed(note),
        Err(Refusal::Rejected(OpenFailure::Unavailable))
    ));
    assert!(w.take_listed_work().is_none());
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
