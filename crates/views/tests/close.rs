use pell_actions::Session;
use pell_views::{
    SAMPLE,
    presentation::{
        CloseAnswer::{Cancel, Discard},
        Content, Line, Presenter,
        SourceCommand::{Redo, SelectAll, Undo},
        SourceInput,
    },
};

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
    let repeat = p.request_close().expect("still dirty");
    assert_eq!(repeat.id(), first.id());
    assert_eq!(p.pending_close().expect("redraw").id(), first.id());
    assert!(!p.answer_close(&first, Cancel));
    assert!(p.pending_close().is_none());
    let next = p.request_close().expect("still dirty after cancel");
    assert_ne!(next.id(), first.id());
    assert!(!p.answer_close(&repeat, Discard));
    assert!(p.answer_close(&next, Discard));
    assert!(!p.answer_close(&next, Discard));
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
fn intervening_edit_and_undo_invalidate_discard_even_at_identical_bytes() {
    let mut p = source();
    edit(&mut p);
    let initial = input(&p).text;
    let old = p.request_close().expect("dirty");
    edit(&mut p);
    p.source_command(&input(&p), Undo).expect("undo");
    assert_eq!(input(&p).text, initial);
    assert!(!p.answer_close(&old, Discard));
    assert!(p.pending_close().is_none());

    let stale = p.request_close().expect("dirty");
    edit(&mut p);
    let latest = p.request_close().expect("new revision");
    assert_ne!(latest.id(), stale.id());
    assert!(!p.answer_close(&stale, Cancel));
    assert!(p.answer_close(&latest, Discard));
}
