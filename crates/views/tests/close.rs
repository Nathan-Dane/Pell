use pell_actions::Session;
use pell_views::{
    SAMPLE,
    operations::{Continuation, Decision, Transition},
    presentation::{
        CloseAnswer::{Cancel, Discard},
        Content, Inspection, Line, Presenter,
        SourceCommand::{Redo, SelectAll, Undo},
        SourceInput, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files, Opened},
    },
};
use std::path::Path;

fn sample() -> Presenter {
    Presenter::sample(Session::new(SAMPLE.into()))
}

fn source() -> Presenter {
    let mut presenter = sample();
    presenter.activate(presenter.present().modes[1].activation.expect("source"));
    presenter
}

fn input(presenter: &Presenter) -> SourceInput {
    presenter.source_input().expect("source input")
}

fn edit(presenter: &mut Presenter) {
    presenter
        .replace_source(&input(presenter), "x")
        .expect("insert");
}

#[test]
fn committed_bytes_decide_even_with_history_or_preedit() {
    let mut p = source();
    assert!(p.request_close().is_none());
    p.source_command(&input(&p), SelectAll).expect("select");
    p.replace_source(&input(&p), SAMPLE).expect("no-op");
    assert!(p.request_close().is_none());
    p.mark_source(&input(&p), None, "draft", None)
        .expect("mark");
    assert!(p.request_close().is_none());
    p.unmark_source(&input(&p)).expect("commit");
    let request = p.request_close().expect("dirty");
    assert!(!p.answer_close(&request, Cancel));
    p.source_command(&input(&p), Undo).expect("undo");
    assert!(p.request_close().is_none());
    p.source_command(&input(&p), Redo).expect("redo");
    assert!(p.request_close().is_some());
    p.source_command(&input(&p), SelectAll).expect("select");
    p.replace_source(&input(&p), SAMPLE).expect("restore bytes");
    assert!(p.request_close().is_none());
    assert!(p.present().undo.activation.is_some());
}

#[test]
fn preedit_that_looks_clean_cannot_hide_committed_changes() {
    let mut p = source();
    edit(&mut p);
    p.source_command(&input(&p), SelectAll).expect("select");
    p.mark_source(&input(&p), None, SAMPLE, None).expect("mark");
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.request_close().is_some());
}

#[test]
fn repeated_close_shares_one_decision_and_cancel_retires_it() {
    let mut p = sample();
    let Content::Note { lines, .. } = p.present().content else {
        panic!("expected note");
    };
    let toggle = lines.into_iter().find_map(|line| match line {
        Line::Task(task) => task.activation,
        _ => None,
    });
    p.activate(toggle.expect("task"));
    let first = p.request_close().expect("dirty note");
    assert_eq!(first.title(false), "Discard unsaved changes?");
    assert_eq!(
        p.close_item(&first),
        Some(("Sample note".into(), "Unsaved edits", None))
    );
    let repeat = p.request_close().expect("still dirty");
    assert_eq!(repeat.id(), first.id());
    assert_eq!(p.pending_close().expect("redraw").id(), first.id());
    assert!(!p.answer_close(&first, Cancel));
    assert!(p.close_item(&first).is_none());
    assert!(p.pending_close().is_none());
    let next = p.request_close().expect("still dirty after cancel");
    assert_ne!(next.id(), first.id());
    assert!(!p.answer_close(&repeat, Discard));
    assert!(p.answer_close(&next, Discard));
    assert!(!p.answer_close(&next, Discard));
}

#[test]
fn new_keeps_the_untitled_item_and_ignores_close_answers() {
    let mut p = Presenter::untitled();
    edit(&mut p);
    let request = p.request_new().expect("dirty untitled");
    assert_eq!(request.title(true), "Save before starting a new note?");
    assert_eq!(
        p.close_item(&request),
        Some(("Untitled".into(), "Unsaved edits", None))
    );
    assert!(!p.answer_close(&request, Discard));
    assert!(p.answer_new(&request, Discard));
}

fn inspection() -> Inspection {
    Inspection::new(|_| {
        Ok(SourcePage {
            offset: 0,
            more: false,
            spans: vec![SourceSpan::Text("loaded".into())],
            editable: Some((b"", "loaded".into())),
        })
    })
}

const FILES: Files = Files {
    inspect: |_| inspection(),
    save_new: |_, _| unreachable!(),
    checked: Some(CheckedFiles {
        same_destination: |bound, path| Ok(bound == path),
        probe: |_| Ok(DiskVersion::new("loaded".into(), ())),
        create: |_, _| unreachable!(),
        replace: |_, _, _| unreachable!(),
    }),
};

#[test]
fn close_identifies_a_temporary_copy() {
    let mut i = inspection();
    let read = i.take_read().expect("read");
    assert!(i.deliver(read.execute()));
    let (control, _) = i.present().edit_copy.expect("copy");
    let mut p = i
        .promote(control.activation.expect("edit copy"))
        .expect("presenter");
    edit(&mut p);
    let request = p.request_close().expect("dirty copy");
    assert_eq!(
        p.close_item(&request),
        Some(("Copy".into(), "Temporary copy · Unsaved edits", None))
    );
}

#[test]
fn open_shows_the_current_path_and_keeps_the_staged_destination() {
    let root = if cfg!(windows) {
        r"C:\drafts"
    } else {
        "/drafts"
    };
    let parent = Path::new(root).join("archive".repeat(30));
    let filename = format!("{}.txt", "ø".repeat(200));
    let path = parent.join(&filename);
    let Some(Opened::Editable(mut p)) = FILES.open(path.clone()) else {
        panic!("current document");
    };
    edit(&mut p);
    let next = FILES.open("another.txt".into()).expect("staged file");
    let Transition::Confirm(decision) = Decision::start(&mut p, Continuation::Open(next)) else {
        panic!("dirty document must prompt");
    };
    let request = decision.request();
    assert_eq!(request.title(true), "Save before opening another file?");
    assert_eq!(
        p.close_item(&request),
        Some((filename, "Unsaved edits", Some(path.as_path())))
    );
    assert!(matches!(
        Decision::start(&mut p, Continuation::Close),
        Transition::Stay
    ));
    let Transition::Proceed(Continuation::Open(Opened::Editable(next))) =
        decision.answer(&mut p, request, Discard)
    else {
        panic!("expected the staged file");
    };
    assert_eq!(next.destination(), Some(Path::new("another.txt")));
}

#[test]
fn new_retains_a_short_relative_filename_and_its_native_path() {
    let path = Path::new("notes").join("agenda.md");
    let Some(Opened::Editable(mut p)) = FILES.open(path.clone()) else {
        panic!("current document");
    };
    edit(&mut p);
    let request = p.request_new().expect("dirty document");
    assert_eq!(
        p.close_item(&request),
        Some(("agenda.md".into(), "Unsaved edits", Some(path.as_path())))
    );
}

#[test]
fn leave_identity_preserves_a_long_stem_tail_and_extension() {
    let parent = Path::new("notes").join("archive".repeat(20));
    let stem = "survey".repeat(24);
    let extension = "draft".repeat(18);

    for tail in ["east", "west"] {
        let filename = format!("{stem}-{tail}.{extension}");
        let path = parent.join(&filename);
        let Some(Opened::Editable(mut p)) = FILES.open(path.clone()) else {
            panic!("current document");
        };
        edit(&mut p);
        let request = p.request_close().expect("dirty document");
        assert_eq!(
            p.close_item(&request),
            Some((filename, "Unsaved edits", Some(path.as_path())))
        );
    }
}

#[cfg(unix)]
#[test]
fn leave_identity_distinguishes_invalid_native_bytes_from_each_other_and_literal_escapes() {
    use pell_views::presentation::CloseRequest;
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    for (native_byte, escaped) in [(0xfe, "FE"), (0xff, "FF")] {
        let parent = [b'd', native_byte];
        let basename = [b'n', native_byte, b'.', b'm', b'd'];
        let parent = OsStr::from_bytes(&parent);
        let path = Path::new(parent).join(OsStr::from_bytes(&basename));
        let Some(Opened::Editable(mut p)) = FILES.open(path.clone()) else {
            panic!("current document");
        };
        edit(&mut p);
        let request = p.request_close().expect("dirty document");
        let (name, state, origin) = p.close_item(&request).expect("current identity");
        let full = format!(r"\!d\x{escaped}/n\x{escaped}.md");
        assert_eq!(name, format!(r"\!n\x{escaped}.md"));
        assert_eq!(state, "Unsaved edits");
        assert_eq!(
            CloseRequest::native_label(parent),
            format!(r"\!d\x{escaped}")
        );
        assert_eq!(
            CloseRequest::native_label(
                origin
                    .expect("native path for the opened document")
                    .as_os_str()
            ),
            full
        );
        assert_eq!(
            CloseRequest::native_label(OsStr::new(&full)),
            format!(r"\!{full}")
        );
    }

    for normal in ["notes.md", "Øresund.md", r"n\xFE.md"] {
        assert_eq!(CloseRequest::native_label(OsStr::new(normal)), normal);
    }
}

#[test]
fn leave_identity_makes_invisible_formatting_and_controls_visible() {
    use pell_views::presentation::CloseRequest;
    use std::ffi::OsStr;

    for (name, expected) in [
        ("notes.md", "notes.md"),
        ("no\u{200B}tes.md", r"\!no\u{200B}tes.md"),
        (r"no\u{200B}tes.md", r"no\u{200B}tes.md"),
        (r"\!no\u{200B}tes.md", r"\!\!no\u{200B}tes.md"),
        (
            "C:\\work\\no\u{202E}tes.md",
            r"\!C:\\work\\no\u{202E}tes.md",
        ),
        (r"C:\work\notes.md", r"C:\work\notes.md"),
        (
            "\\\\server\\資料\\Cafe\u{0301}.md",
            "\\\\server\\資料\\Cafe\u{0301}.md",
        ),
        ("notes\n\t\u{7F}.md", r"\!notes\u{A}\u{9}\u{7F}.md"),
    ] {
        assert_eq!(CloseRequest::native_label(OsStr::new(name)), expected);
    }

    let path = Path::new("notes").join("no\u{200B}tes.md");
    let Some(Opened::Editable(mut p)) = FILES.open(path) else {
        panic!("current document");
    };
    edit(&mut p);
    let request = p.request_close().expect("dirty document");
    let (name, _, _) = p.close_item(&request).expect("current identity");
    assert_eq!(name, r"\!no\u{200B}tes.md");
}

#[test]
fn editable_leave_without_save_asks_about_discard() {
    let mut p = Presenter::untitled();
    edit(&mut p);
    let close = p.request_close().expect("dirty untitled");
    assert_eq!(close.title(false), "Discard unsaved changes?");
    assert_eq!(close.title(true), "Save before closing?");
    assert_eq!(close.summary(false), close.warning());
    assert_eq!(
        close.summary(true),
        "Discarded edits cannot be recovered. Save As creates a new file."
    );
    assert!(!p.answer_close(&close, Cancel));

    let new = p.request_new().expect("still dirty");
    assert_eq!(new.title(false), "Discard unsaved changes?");
}

#[test]
fn foreign_reply_at_the_same_revision_cannot_consume_a_request() {
    let mut p = source();
    let mut other = source();
    edit(&mut p);
    edit(&mut other);
    let local = p.request_close().expect("local");
    let foreign = other.request_close().expect("foreign");
    assert!(!p.answer_close(&foreign, Discard));
    assert!(p.answer_close(&local, Discard));
}

#[test]
fn intervening_edit_replaces_the_pending_close_request() {
    let mut p = source();
    edit(&mut p);
    let stale = p.request_close().expect("dirty");
    edit(&mut p);
    let latest = p.request_close().expect("new revision");
    assert_ne!(latest.id(), stale.id());
    assert!(!p.answer_close(&stale, Cancel));
    assert!(p.answer_close(&latest, Discard));
}
