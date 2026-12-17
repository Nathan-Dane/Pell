use pell_views::presentation::{
    CloseAnswer::{Cancel, Discard},
    Presenter,
    SourceCommand::{Redo, SelectAll, Undo},
    SourceInput,
};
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
fn new_rechecks_revision_and_byte_limit() {
    let mut p = Presenter::untitled();
    type_text(&mut p, &"a".repeat(8192));
    assert!(p.insert_source(&input(&p), None, "b").is_err());
    assert_eq!(input(&p).text.len(), 8192);
    let old = p.request_new().expect("dirty");
    p.source_command(&input(&p), Undo).expect("undo");
    assert!(!p.answer_new(&old, Discard));
    assert!(p.request_new().is_none());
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
    assert!(p.saved(draft, "saved.txt".into()));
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
    let saved = p.draft().expect("committed text");
    assert!(p.saved(saved, "saved.txt".into()));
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
    let saved = p.draft().expect("committed text");
    assert!(p.saved(saved, "saved.txt".into()));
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
fn delayed_save_cannot_authorize_another_decision_revision_or_session() {
    let mut p = Presenter::untitled();
    let mut other = Presenter::untitled();
    assert!(!other.saved(p.draft().expect("valid test fixture"), "late".into()));
    type_text(&mut p, "abc");
    let old = p.draft().expect("valid test fixture");
    type_text(&mut p, "d");
    assert!(!p.saved(old, "late".into()));
    let first = p.request_new().expect("valid test fixture");
    let stale = p.draft().expect("valid test fixture");
    assert!(!p.answer_new(&first, Cancel));
    let second = p.request_close().expect("valid test fixture");
    assert!(!p.saved(stale, "late".into()));
    assert_eq!(
        p.pending_close().expect("valid test fixture").id(),
        second.id()
    );
    let current = p.draft().expect("valid test fixture");
    assert!(p.saved(current, "ok.txt".into()));
    assert!(p.pending_close().is_none());
    assert!(!p.answer_close(&second, Discard));
}

#[test]
fn canceling_a_picker_preserves_the_decision_and_undo_invalidates_it() {
    let mut p = Presenter::untitled();
    type_text(&mut p, "a");
    type_text(&mut p, "b");
    let request = p.request_close().expect("dirty");
    drop(p.draft().expect("start picker"));
    assert_eq!(
        p.pending_close().expect("still deciding").id(),
        request.id()
    );
    assert_eq!(input(&p).text, "ab");
    assert!(p.destination().is_none());
    let pending = p.draft().expect("retry");
    p.source_command(&input(&p), Undo)
        .expect("intervening undo");
    assert!(p.draft().is_none());
    assert!(!p.saved(pending, "late".into()));
    assert!(!p.answer_close(&request, Discard));
    assert_eq!(input(&p).text, "a");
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
