mod support;

use pell_views::{
    operations::{Continuation, Decision, FileError, FileSource::Document, Picker, Transition},
    presentation::{
        CloseAnswer::{Cancel, Discard},
        Presenter,
        SourceCommand::{Redo, SelectAll, Undo},
        SourceInput,
        files::Files,
    },
};
use std::path::Path;
use support::{job, receipt};

const FILES: Files = Files {
    inspect: |_| panic!("Save As should not inspect"),
    save_new: |_, _| Ok(()),
};

fn save(p: &mut Presenter) {
    let delivery = job(1, Document(p), true, "saved.txt").execute(FILES);
    assert!(receipt(delivery, 1, "saved.txt", p).record(p));
}

fn input(p: &Presenter) -> SourceInput {
    p.source_input().expect("active editor")
}
fn type_text(p: &mut Presenter, s: &str) {
    p.insert_source(&input(p), None, s).expect("type");
}

#[test]
fn first_input_and_history_drive_identity_without_moving_between_sessions() {
    let mut p = Presenter::untitled();
    assert!(p.present().modes.is_empty());
    assert!(p.request_new().is_none());
    let initial = input(&p);
    let intent = p
        .present()
        .new_note
        .expect("new")
        .activation
        .expect("enabled");
    assert!(p.accepts_document_intent(intent));
    type_text(&mut p, "a");
    type_text(&mut p, "🌱");
    assert_eq!(input(&p).text, "a🌱");
    assert!(!p.accepts_document_intent(intent));
    assert!(p.present().identity.expect("identity").modified);
    for _ in 0..2 {
        p.source_command(&input(&p), Undo).expect("undo");
    }
    assert_eq!(input(&p).text, "");
    assert!(p.request_close().is_none());
    assert!(!p.present().identity.expect("identity").modified);
    p.source_command(&input(&p), Redo).expect("redo");
    assert!(p.request_new().is_some());
    let mut other = Presenter::untitled();
    assert!(!other.accepts_document_intent(intent));
    assert!(other.insert_source(&initial, None, "late").is_err());
    assert_eq!(input(&other).text, "");
}

#[test]
fn new_cannot_be_retargeted_or_replayed_and_cancel_preserves_history() {
    let mut p = Presenter::untitled();
    type_text(&mut p, "ab");
    type_text(&mut p, "c");
    p.source_command(&input(&p), Undo).expect("undo");
    let before = input(&p);
    let request = p.request_new().expect("dirty");
    assert!(request.is_new());
    assert_eq!(request.id(), p.request_close().expect("same prompt").id());
    assert!(!p.answer_close(&request, Discard));
    assert!(!p.answer_new(&request, Cancel));
    assert_eq!(input(&p).selection, before.selection);
    assert_eq!(input(&p).text, "ab");
    p.source_command(&input(&p), Redo).expect("redo");
    assert_eq!(input(&p).text, "abc");
    let current = p.request_new().expect("dirty again");
    assert!(!p.answer_new(&request, Discard));
    assert!(p.answer_new(&current, Discard));
    assert!(!p.answer_new(&current, Discard));
}

#[test]
fn held_inspection_new_expires_on_page_change() {
    use pell_views::presentation::{Inspection, SourcePage, SourceSpan};
    let mut i = Inspection::new(|_| {
        Ok(SourcePage {
            offset: 0,
            more: true,
            spans: vec![SourceSpan::Text("one".into())],
            editable: None,
        })
    });
    let read = i.take_read().expect("initial").execute();
    assert!(i.deliver(read));
    let held = i.new_note().activation.expect("new");
    let page = i.page_id();
    assert!(i.accepts_new(held));
    let next = i.present().navigation[1].activation.expect("next");
    i.activate(next);
    assert_ne!(i.page_id(), page);
    assert!(!i.accepts_new(held));
    assert!(i.accepts_new(i.new_note().activation.expect("fresh")));
}

#[test]
fn save_baseline_follows_bytes_without_resetting_history() {
    let mut p = Presenter::untitled();
    type_text(&mut p, "a🌱\r\nb");
    let draft = p.draft().expect("valid test fixture");
    assert_eq!(draft.text(), "a🌱\r\nb");
    save(&mut p);
    assert!(p.request_close().is_none());
    assert_eq!(
        p.file_identity().expect("valid test fixture").name,
        "saved.txt"
    );
    p.source_command(&input(&p), Undo)
        .expect("valid test fixture");
    assert!(p.file_identity().expect("valid test fixture").modified);
    p.source_command(&input(&p), Redo)
        .expect("valid test fixture");
    assert!(!p.file_identity().expect("valid test fixture").modified);
}

#[test]
fn selection_retires_input_but_preserves_the_saved_revision_and_redo() {
    let mut p = Presenter::untitled();
    type_text(&mut p, "a🌱");
    save(&mut p);
    type_text(&mut p, "b");
    p.source_command(&input(&p), Undo).expect("undo");

    let draft = p.draft().expect("back at saved bytes");
    let before = input(&p);
    p.source_command(&before, SelectAll).expect("select all");
    assert_eq!(input(&p).selected(), 0.."a🌱".len());
    assert!(p.insert_source(&before, None, "late").is_err());
    assert!(p.accepts_draft(&draft));
    assert!(!p.file_identity().expect("saved identity").modified);
    assert!(p.request_close().is_none());

    p.source_command(&input(&p), Redo).expect("redo");
    assert_eq!(input(&p).text, "a🌱b");
    assert!(p.file_identity().expect("saved identity").modified);
}

#[test]
fn same_length_change_and_undo_agree_across_title_identity_and_exit() {
    let mut p = Presenter::untitled();
    let prefix = "\u{1f331}\r\n".repeat(1000);
    type_text(&mut p, &format!("{prefix}a"));
    save(&mut p);
    let title = p.title();
    p.source_command(&input(&p), SelectAll).expect("select all");
    type_text(&mut p, &format!("{prefix}b"));
    assert_ne!(p.title(), title);
    assert!(p.file_identity().expect("saved identity").modified);
    let request = p.request_close().expect("last byte changed");
    assert!(!p.answer_close(&request, Cancel));
    p.source_command(&input(&p), Undo).expect("undo");
    assert_eq!(p.title(), title);
    assert!(!p.file_identity().expect("saved identity").modified);
    assert!(p.request_new().is_none());
    assert!(p.request_close().is_none());
}

#[test]
fn pending_close_requires_a_receipt_for_its_exact_decision_and_revision() {
    let mut p = Presenter::untitled();
    let other = Presenter::untitled();
    let foreign = job(1, Document(&other), true, "foreign.txt").execute(FILES);
    assert!(matches!(
        foreign.finish(1, Some(Path::new("foreign.txt")), Document(&p)),
        Some(Err(FileError::Stale))
    ));

    type_text(&mut p, "abc");
    let picker = Picker::start(2, Document(&p), true).expect("picker before edit");
    let old = job(3, Document(&p), true, "before-edit.txt").execute(FILES);
    type_text(&mut p, "d");
    assert!(
        picker
            .picked(2, Document(&p), Ok::<_, ()>(Some("late.txt".into())))
            .is_none()
    );

    let first = p.request_new().expect("dirty New");
    let picker = Picker::start(4, Document(&p), true).expect("New picker");
    let stale = job(5, Document(&p), true, "from-new.txt").execute(FILES);
    assert!(!p.answer_new(&first, Cancel));
    let Transition::Confirm(close) = Decision::start(&mut p, Continuation::Close) else {
        panic!("dirty Close");
    };
    let request = close.request();
    assert!(
        picker
            .picked(4, Document(&p), Ok::<_, ()>(Some("late.txt".into())))
            .is_none()
    );

    let old = receipt(old, 3, "before-edit.txt", &p);
    let Transition::Confirm(close) = close.written(&mut p, old) else {
        panic!("earlier revision cannot complete Close");
    };
    assert!(p.pending_close() == Some(request));
    assert!(p.file_identity().expect("saved identity").modified);
    let stale = receipt(stale, 5, "from-new.txt", &p);
    let Transition::Confirm(close) = close.written(&mut p, stale) else {
        panic!("canceled New cannot complete Close");
    };
    assert!(p.pending_close() == Some(request));
    assert!(!p.file_identity().expect("saved identity").modified);

    let current = job(6, Document(&p), true, "ok.txt").execute(FILES);
    let current = receipt(current, 6, "ok.txt", &p);
    assert!(matches!(
        close.written(&mut p, current),
        Transition::Proceed(Continuation::Close)
    ));
    assert!(p.pending_close().is_none());
    assert!(!p.answer_close(&request, Discard));
}

#[test]
fn picker_return_cannot_retarget_input_received_before_completion() {
    let mut p = Presenter::untitled();
    let draft = p.draft().expect("before picker");
    assert!(p.accepts_draft(&draft));
    type_text(&mut p, "a");
    assert!(!p.accepts_draft(&draft));
    p.source_command(&input(&p), Undo).expect("undo");
    assert!(!p.accepts_draft(&draft));
    let before_mark = p.draft().expect("ready");
    p.mark_source(&input(&p), None, "a", None).expect("preedit");
    assert!(!p.accepts_draft(&before_mark));
}
