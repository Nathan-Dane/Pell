use pell_actions::Delta;
use pell_views::presentation::{
    Direction::Previous,
    Presenter,
    SourceCommand::{Delete, Redo, Undo},
    SourceInput,
};
use std::ops::Range;

fn input(p: &Presenter) -> SourceInput {
    p.source_input().expect("active source")
}

fn seeded(text: &str) -> Presenter {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), text).expect("seed");
    p
}

fn check(p: &Presenter, before: &SourceInput, old: Range<usize>, new: Range<usize>) -> SourceInput {
    let current = input(p);
    let delta = p.source_splice(before, &current).expect("single splice");
    assert_eq!(delta, Delta { old, new });
    let mut patched = before.text.clone();
    patched.replace_range(delta.old, &current.text[delta.new]);
    assert_eq!(patched, current.text);
    current
}

#[test]
fn committed_ranges_survive_crlf_joins_splits_and_history() {
    let mut p = Presenter::untitled();
    let empty = input(&p);
    p.replace_source(&empty, "🌱\r\n").expect("insert");
    let joined = check(&p, &empty, 0..0, 0..6);
    p.insert_source(&joined, Some(3..3), "e\u{301}")
        .expect("split");
    let split = check(&p, &joined, 5..5, 5..8);
    p.source_command(&split, Undo).expect("undo");
    let undone = check(&p, &split, 5..8, 5..5);
    p.source_command(&undone, Redo).expect("redo");
    let redone = check(&p, &undone, 5..5, 5..8);
    p.source_command(&redone, Delete(Previous))
        .expect("delete grapheme");
    let deleted = check(&p, &redone, 5..8, 5..5);
    assert_eq!(deleted.text, joined.text);
    p.insert_source(&deleted, Some(4..4), "字").expect("append");
    check(&p, &deleted, 6..6, 6..9);
}

#[test]
fn native_range_overrides_selection_and_cancel_restores_covered_bytes() {
    let mut p = seeded("🌱\rX\nz");
    let original = input(&p);
    p.mark_source(&original, Some(3..4), "花", None)
        .expect("mark X");
    let marked = check(&p, &original, 5..6, 5..8);
    p.mark_source(&marked, None, "木", None).expect("same size");
    let updated = check(&p, &marked, 5..8, 5..8);
    assert_eq!(p.source_splice(&original, &marked), None);
    p.cancel_source(&updated).expect("cancel");
    let canceled = check(&p, &updated, 5..8, 5..6);
    assert_eq!(canceled.text, original.text);
    p.mark_source(&canceled, None, "🌱", None)
        .expect("mark EOF");
    let eof = check(&p, &canceled, 8..8, 8..12);
    assert_eq!(p.source_splice(&updated, &eof), None);
    p.unmark_source(&eof).expect("accept mark");
    check(&p, &eof, 8..12, 8..12);
}

#[test]
fn commit_replaces_visible_mark_and_undo_restores_committed_text() {
    let mut p = seeded("a🌱b");
    let original = input(&p);
    p.mark_source(&original, Some(1..3), "仮", None)
        .expect("mark");
    let marked = check(&p, &original, 1..5, 1..4);
    p.replace_source(&marked, "ok").expect("commit");
    let committed = check(&p, &marked, 1..4, 1..3);
    p.source_command(&committed, Undo).expect("undo");
    let undone = check(&p, &committed, 1..3, 1..5);
    assert_eq!(undone.text, original.text);
    p.mark_source(&undone, Some(1..3), "x", None)
        .expect("restart");
    let restarted = input(&p);
    p.replace_source(&restarted, "🌱")
        .expect("identical commit");
    check(&p, &restarted, 1..2, 1..5);
}

#[test]
fn only_the_current_target_must_be_live_and_only_one_edit_can_be_reused() {
    let mut p = seeded("a");
    let before = input(&p);
    p.replace_source(&before, "b").expect("append");
    let retired = input(&p);
    p.cancel_source(&retired).expect("retire");
    assert_eq!(p.source_splice(&before, &retired), None);
    let current = check(&p, &before, 1..1, 1..2);
    assert_eq!(p.source_splice(&retired, &current), None);
    p.insert_source(&current, Some(0..1), "a").expect("no-op");
    let unchanged = check(&p, &before, 1..1, 1..2);
    p.replace_source(&unchanged, "c").expect("second edit");
    let latest = input(&p);
    assert_eq!(p.source_splice(&before, &latest), None);
    let other = seeded("ab");
    assert_eq!(p.source_splice(&input(&other), &latest), None);
    assert_eq!(other.source_splice(&unchanged, &latest), None);
}

#[test]
fn unrelated_mark_and_edit_cannot_share_a_splice() {
    let mut p = seeded("ab");
    let original = input(&p);
    p.mark_source(&original, Some(0..1), "x", None)
        .expect("mark");
    let marked = input(&p);
    p.cancel_source(&marked).expect("cancel");
    p.replace_source(&input(&p), "c").expect("append");
    let edited = input(&p);
    assert_eq!(p.source_splice(&marked, &edited), None);
    p.mark_source(&edited, None, "y", None).expect("mark EOF");
    assert_eq!(p.source_splice(&original, &input(&p)), None);
}

#[test]
fn reattaching_the_same_session_retires_the_binding() {
    let mut p = Presenter::source_fixture();
    let before = input(&p);
    p.activate(p.present().modes[0].activation.expect("Note"));
    p.activate(p.present().modes[1].activation.expect("Source"));
    p.mark_source(&input(&p), None, "x", None).expect("mark");
    assert_eq!(p.source_splice(&before, &input(&p)), None);
}
