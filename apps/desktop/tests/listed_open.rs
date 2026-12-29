use pell_actions::OpenId;
use pell_views::{
    operations::{FileError, FileLifecycle, OpenReply, OpenResult},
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
    for _ in 0..=1 {
        match w.finish_open(reply) {
            OpenResult::Retry(work) => reply = work.execute(files()),
            result => return result,
        }
    }
    panic!("targets stayed fixed after the first retry")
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
    let y_reply = picker(&mut w, &y);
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
    rename_case("y-first", false, false)
}

#[test]
fn delivering_the_original_name_first_preserves_the_edit() -> io::Result<()> {
    rename_case("x-first", true, false)
}

#[test]
fn a_late_open_with_two_claims_installs_nothing() -> io::Result<()> {
    rename_case("two-claims", false, true)
}
