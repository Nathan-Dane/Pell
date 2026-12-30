use pell_actions::OpenId;
use pell_views::{
    operations::{ClosePoll, CloseScope, FileError, FileLifecycle, OpenReply, OpenResult},
    presentation::{
        SourceCommand,
        files::{Files, Opened},
    },
    surface::{Builtin, PLAIN_TEXT},
    window::{Screen, WindowSessions},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn files() -> Files {
    static FORMATS: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT)];
    Files::native(FORMATS)
}

fn fixture(case: &str) -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().canonicalize()?.join(format!(
        "pell-{case}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    fs::create_dir(&dir)?;
    Ok(dir)
}

fn picker(w: &mut WindowSessions, path: &Path) -> OpenReply {
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = flow
        .open_path(w.file_source(), path.to_owned())
        .expect("picker");
    w.start_open(&mut flow, job)
        .expect("admitted")
        .execute(files())
}

fn settle(w: &mut WindowSessions, mut reply: OpenReply) -> OpenResult {
    for _ in 0..=8 {
        match w.finish_open(reply) {
            OpenResult::Retry(work) => reply = work.execute(files()),
            result => return result,
        }
    }
    panic!("ownership failed to settle within eight retries")
}

fn install(w: &mut WindowSessions, reply: OpenReply) -> OpenId {
    let OpenResult::Opened(Opened::Editable(p), _) = settle(w, reply) else {
        panic!("expected editable file")
    };
    w.add(Screen::Example(p))
}

fn rename_case(case: &str, x_first: bool, competing: bool) -> io::Result<()> {
    let dir = fixture(case)?;
    let (x, y) = (dir.join("x.txt"), dir.join("y.txt"));
    fs::write(&x, b"original")?;
    let mut w = WindowSessions::empty();
    let x_reply = picker(&mut w, &x);
    assert!(x_reply.succeeded());
    fs::rename(&x, &y)?;
    let y_reply = if case.starts_with("listed") {
        let target = displayed(&mut w, &dir, "y.txt");
        listed(&mut w, &target)
    } else {
        picker(&mut w, &y)
    };
    assert!(y_reply.succeeded());
    let (first, late) = if x_first {
        (x_reply, y_reply)
    } else {
        (y_reply, x_reply)
    };
    let id = install(&mut w, first);
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editable")
    };
    p.source_command(
        &p.source_input().expect("source input"),
        SourceCommand::Newline,
    )
    .expect("edit");
    let draft = p.draft().expect("draft").text().to_owned();
    assert_ne!(draft, "original");
    let replacement = if competing {
        fs::write(&x, b"replacement")?;
        let replacement = picker(&mut w, &x);
        let other = install(&mut w, replacement);
        assert_ne!(other, id);
        let Some(Screen::Example(p)) = w.active_mut() else {
            panic!("replacement")
        };
        p.source_command(&p.source_input().expect("source"), SourceCommand::Newline)
            .expect("edit replacement");
        Some((
            other,
            p.draft().expect("replacement draft").text().to_owned(),
        ))
    } else {
        None
    };
    let outcome = settle(&mut w, late);
    let Some((_, Screen::Example(p))) = w.items().find(|(key, _)| *key == id) else {
        panic!("lost original")
    };
    assert_eq!(p.draft().expect("draft").text(), draft);
    assert_eq!(w.items().count(), 1 + usize::from(competing));
    assert_eq!(fs::read(y)?, b"original");
    if let Some((other, expected)) = replacement {
        let Some((_, Screen::Example(p))) = w.items().find(|(key, _)| *key == other) else {
            panic!("lost replacement")
        };
        assert_eq!(p.draft().expect("replacement draft").text(), expected);
        assert_eq!(fs::read(x)?, b"replacement");
        assert!(
            matches!(outcome, OpenResult::Failed(_, FileError::Ambiguous)),
            "late X must refuse two owners"
        );
    } else {
        assert!(!x.try_exists()?);
        assert!(
            matches!(outcome, OpenResult::Activate(existing, _) if existing == id),
            "late reply must activate the edited tab"
        );
    }
    Ok(())
}

#[test]
fn a_rename_during_open_never_makes_a_second_session() -> io::Result<()> {
    rename_case("y-first", false, false)?;
    rename_case("listed-y-first", false, false)
}

#[test]
fn delivering_the_original_name_first_preserves_the_edit() -> io::Result<()> {
    rename_case("x-first", true, false)?;
    rename_case("listed-x-first", true, false)
}

#[test]
fn a_late_open_with_two_claims_installs_nothing() -> io::Result<()> {
    rename_case("two-claims", false, true)?;
    rename_case("listed-two-claims", false, true)
}

fn displayed(
    w: &mut WindowSessions,
    dir: &Path,
    name: &str,
) -> pell_views::presentation::sidebar::Target {
    let b = w.browser_mut();
    let choice = b.begin_choice();
    assert!(b.finish_choice(choice, Some(dir.to_owned())));
    while let Some(work) = b.next_work() {
        b.deliver(work.run());
    }
    b.rows(0..b.count())
        .find(|row| row.label == name)
        .expect("visible file")
        .target
}

fn listed(w: &mut WindowSessions, target: &pell_views::presentation::sidebar::Target) -> OpenReply {
    w.start_listed_open(target, false)
        .expect("listed read")
        .execute(files())
}

fn edit(w: &mut WindowSessions, cmd: SourceCommand) -> String {
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editable tab")
    };
    p.source_command(&p.source_input().expect("editable note"), cmd)
        .expect("edit");
    p.draft().expect("editable note").text().to_owned()
}

fn replacement(dir: &Path, old_path: &Path, large: bool) -> io::Result<()> {
    let path = dir.join("note.txt");
    let original = vec![b'a'; pell_actions::EDITABLE_LIMIT + 1];
    fs::write(&path, &original)?;
    let missing_spelling = !old_path.try_exists()?;
    if missing_spelling {
        fs::rename(&path, old_path)?;
    }
    let mut w = WindowSessions::empty();
    let reply = picker(&mut w, old_path);
    let OpenResult::Opened(Opened::ReadOnly(old), _) = settle(&mut w, reply) else {
        panic!("expected inspection")
    };
    let old_id = w.add(Screen::Inspection(old));
    let before = (!missing_spelling).then(|| displayed(&mut w, dir, "note.txt"));
    let moved = dir.join("previous.txt");
    fs::rename(old_path, &moved)?;
    let next = vec![b'b'; if large { original.len() } else { 5 }];
    let incoming = dir.join("incoming.txt");
    fs::write(&incoming, &next)?;
    fs::rename(incoming, &path)?;
    let target = before.unwrap_or_else(|| displayed(&mut w, dir, "note.txt"));
    let reply = listed(&mut w, &target);
    assert!(matches!(
        settle(&mut w, reply),
        OpenResult::Failed(_, FileError::EarlierVersion)
    ));
    assert_eq!(w.count(), 1);
    assert_eq!(w.active_id(), Some(old_id));
    assert_eq!(fs::read(&path)?, next);
    assert_eq!(fs::read(&moved)?, original);
    let now = std::time::Instant::now();
    let check = w
        .begin_close_check(CloseScope::Tab, now)
        .expect("close inspection");
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert!(matches!(w.finish_close(),pell_actions::CloseStep::Removed(id) if id == old_id));
    assert_eq!(w.count(), 0);
    let reply = listed(&mut w, &target);
    if large {
        assert!(matches!(
            settle(&mut w, reply),
            OpenResult::Opened(Opened::ReadOnly(_), _)
        ));
        assert_eq!(fs::read(&path)?, next);
        return Ok(());
    }
    let id = install(&mut w, reply);
    let draft = edit(&mut w, SourceCommand::Newline);
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = flow.start_save(w.file_source()).expect("save");
    let delivery = w
        .start_write(&mut flow, job)
        .expect("authorized")
        .execute(files());
    assert!(
        matches!(w.deliver_write(&mut flow,delivery),Some((owner,pell_views::operations::FileCompletion::Saved)) if owner==id)
    );
    assert_eq!(fs::read(&path)?, draft.as_bytes());
    let reply = listed(&mut w, &target);
    assert!(matches!(settle(&mut w,reply),OpenResult::Activate(tab,_) if tab==id));
    assert_eq!(w.count(), 1);
    assert_eq!(edit(&mut w, SourceCommand::Undo).as_bytes(), next);
    assert_eq!(fs::read(&path)?, draft.as_bytes());
    Ok(())
}

#[test]
fn a_replaced_read_only_file_is_refused_under_any_spelling() -> io::Result<()> {
    for large in [false, true] {
        let dir = fixture("same")?;
        replacement(&dir, &dir.join("note.txt"), large)?;
        #[cfg(unix)]
        {
            let folder = fixture("linked")?;
            let real = folder.join("real");
            fs::create_dir(&real)?;
            std::os::unix::fs::symlink(&real, folder.join("alias"))?;
            replacement(&real, &folder.join("alias/note.txt"), large)?;
        }
    }
    Ok(())
}

#[test]
fn closing_the_earlier_version_lets_the_new_file_open_and_save() -> io::Result<()> {
    for large in [false, true] {
        let folder = fixture("case")?;
        let real = folder.join("notes");
        fs::create_dir(&real)?;
        if folder.join("NOTES").try_exists()? {
            eprintln!("checking case aliases, large={large}");
            replacement(&real, &folder.join("NOTES/note.txt"), large)?;
            let dir = fixture("case-leaf")?;
            replacement(&dir, &dir.join("NOTE.txt"), large)?;
        } else {
            eprintln!("case-sensitive directory, aliases unverified");
            #[cfg(any(target_os = "macos", windows))]
            {
                let dir = fixture("missing-case")?;
                replacement(&dir, &dir.join("NOTE.txt"), large)?;
                assert!(
                    std::env::var_os("GITHUB_ACTIONS").is_none(),
                    "case-insensitive macOS and Windows coverage requires a fixture volume that resolves alternate spellings"
                );
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            replacement(&real, &real.join("note.txt"), large)?;
        }
    }
    Ok(())
}

#[test]
fn a_path_exchange_between_lookup_and_load_reuses_the_held_file() -> io::Result<()> {
    let dir = fixture("exchange")?;
    let x = dir.join("x.txt");
    let y = dir.join("y.txt");
    fs::write(&x, b"other")?;
    fs::write(&y, b"original")?;
    let mut w = WindowSessions::empty();
    let reply = picker(&mut w, &y);
    let id = install(&mut w, reply);
    let draft = edit(&mut w, SourceCommand::Newline);
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = flow.open_path(w.file_source(), x.clone()).expect("picker");
    let work = w.start_open(&mut flow, job).expect("admitted");
    let mut loader = files();
    loader.inspect = |path| {
        fs::rename(&path, path.with_file_name("previous.txt")).expect("move other");
        fs::rename(path.with_file_name("y.txt"), &path).expect("move original");
        pell_views::presentation::Inspection::from_path(path)
    };
    assert!(matches!(settle(&mut w,work.execute(loader)),OpenResult::Activate(tab,_) if tab==id));
    assert_eq!(w.count(), 1);
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    assert_eq!(p.draft().expect("draft").text(), draft);
    assert_eq!(fs::read(x)?, b"original");
    Ok(())
}

#[test]
fn activation_retry_preserves_original_evidence_for_a_second_retry() -> io::Result<()> {
    let dir = fixture("second-retry")?;
    let x = dir.join("x.txt");
    let y = dir.join("y.txt");
    fs::write(&x, "original")?;
    let mut w = WindowSessions::empty();
    let late = picker(&mut w, &x);
    fs::rename(&x, &y)?;
    let reply = picker(&mut w, &y);
    let original = install(&mut w, reply);
    let first = edit(&mut w, SourceCommand::Newline);
    let OpenResult::Retry(work) = w.finish_open(late) else {
        panic!("Y changed targets")
    };
    let activation = work.execute(files());
    assert!(activation.succeeded());
    fs::write(&x, "replacement")?;
    let reply = picker(&mut w, &x);
    let other = install(&mut w, reply);
    let second = edit(&mut w, SourceCommand::Newline);
    assert!(matches!(
        settle(&mut w, activation),
        OpenResult::Failed(_, FileError::Ambiguous)
    ));
    assert_eq!(w.count(), 2);
    for (id, expected) in [(original, first), (other, second)] {
        let Some((_, Screen::Example(p))) = w.items().find(|(key, _)| *key == id) else {
            panic!("lost editor")
        };
        assert_eq!(p.draft().expect("draft").text(), expected);
    }
    assert_eq!(fs::read(x)?, b"replacement");
    assert_eq!(fs::read(y)?, b"original");
    Ok(())
}

#[test]
fn pending_listed_reply_cannot_duplicate_a_replacement_under_an_alias() -> io::Result<()> {
    let dir = fixture("late-alias")?;
    let path = dir.join("note.txt");
    let alias = dir.join("NOTE.txt");
    fs::write(&path, "original")?;
    let mut w = WindowSessions::empty();
    let target = displayed(&mut w, &dir, "note.txt");
    let late = listed(&mut w, &target);
    assert!(late.succeeded());
    let insensitive = alias.try_exists()?;
    fs::rename(&path, dir.join("old.txt"))?;
    fs::write(&path, "replacement")?;
    let reply = picker(&mut w, if insensitive { &alias } else { &path });
    let owner = install(&mut w, reply);
    let draft = edit(&mut w, SourceCommand::Newline);
    assert!(matches!(settle(&mut w,late),OpenResult::Activate(tab,_) if tab==owner));
    assert_eq!(w.count(), 1);
    let Some(Screen::Example(p)) = w.active_mut() else {
        panic!("editor")
    };
    assert_eq!(p.draft().expect("draft").text(), draft);
    assert_eq!(fs::read(path)?, b"replacement");
    Ok(())
}

#[test]
fn late_listed_reply_refuses_a_replacement_inspection_under_an_alias() -> io::Result<()> {
    for linked in [false, true] {
        let root = fixture("late-inspection")?;
        let dir = root.join("notes");
        fs::create_dir(&dir)?;
        let path = dir.join("note.txt");
        fs::write(&path, "original")?;
        let mut w = WindowSessions::empty();
        let target = displayed(&mut w, &dir, "note.txt");
        let late = listed(&mut w, &target);
        assert!(late.succeeded());
        let mut alias = dir.join("NOTE.txt");
        if linked {
            let link = root.join("alias");
            #[cfg(unix)]
            std::os::unix::fs::symlink(&dir, &link)?;
            #[cfg(windows)]
            {
                let status = std::process::Command::new("cmd")
                    .current_dir(&root)
                    .args(["/d", "/c", "mklink", "/J", "alias", "notes"])
                    .status()?;
                assert!(status.success());
            }
            alias = link.join("note.txt");
        } else if !alias.try_exists()? {
            alias = path.clone();
        }
        fs::rename(&path, dir.join("old.txt"))?;
        let replacement = vec![b'x'; pell_actions::EDITABLE_LIMIT + 1];
        fs::write(&path, &replacement)?;
        let reply = picker(&mut w, &alias);
        let OpenResult::Opened(Opened::ReadOnly(old), _) = settle(&mut w, reply) else {
            panic!("expected inspection")
        };
        let owner = w.add(Screen::Inspection(old));
        assert!(matches!(
            settle(&mut w, late),
            OpenResult::Failed(_, FileError::EarlierVersion)
        ));
        assert_eq!(w.count(), 1);
        assert_eq!(w.active_id(), Some(owner));
        assert_eq!(fs::read(path)?, replacement);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn replacing_a_parent_cannot_hide_a_late_destination_conflict() -> io::Result<()> {
    for linked in [true, false] {
        let root = fixture("late-parent")?;
        let dir = root.join("notes");
        fs::create_dir(&dir)?;
        let path = dir.join("note.txt");
        fs::write(&path, "original")?;
        let alias = if linked {
            let folder = root.join("alias");
            std::os::unix::fs::symlink(&dir, &folder)?;
            folder.join("note.txt")
        } else {
            let alias = root.join("NOTES/note.txt");
            if !alias.try_exists()? {
                continue;
            }
            alias
        };
        let mut w = WindowSessions::empty();
        let target = displayed(&mut w, &dir, "note.txt");
        let late = listed(&mut w, &target);
        assert!(late.succeeded());
        fs::rename(&dir, root.join("previous"))?;
        fs::create_dir(&dir)?;
        let bytes = vec![
            b'x';
            if linked {
                pell_actions::EDITABLE_LIMIT + 1
            } else {
                5
            }
        ];
        fs::write(&path, &bytes)?;
        let now = picker(&mut w, &alias);
        let OpenResult::Opened(item, _) = settle(&mut w, now) else {
            panic!("replacement")
        };
        assert_eq!(matches!(item, Opened::ReadOnly(_)), linked);
        let id = w.add(item.into());
        assert!(matches!(
            settle(&mut w, late),
            OpenResult::Failed(_, FileError::Unverified)
        ));
        assert_eq!(w.active_id(), Some(id));
        assert_eq!(w.count(), 1);
        assert_eq!(fs::read(path)?, bytes);
        assert_eq!(fs::read(root.join("previous/note.txt"))?, b"original");
    }
    Ok(())
}
