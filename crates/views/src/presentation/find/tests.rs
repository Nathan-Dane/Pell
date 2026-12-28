use super::*;
use crate::presentation::{Content, SourceCommand};
use pell_actions::Snapshot;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize},
    mpsc,
};
use std::thread;

// Multibyte text before and between matches keeps byte offsets honest.
const TEXT: &str = "Ø beta\r\n星 beta\nbeta";
const FIRST: Range<usize> = 3..7;
const SECOND: Range<usize> = 13..17;
const LAST: Range<usize> = 18..22;

fn source(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

fn note() -> Presenter {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), TEXT).expect("insert");
    p
}

fn editor(p: &Presenter) -> &crate::presentation::Editor {
    let Model::Editor(editor) = &p.0 else {
        panic!("expected editor");
    };
    editor
}

/// Bytes, revision, dirty state and both history directions.
fn document(p: &Presenter) -> (String, Snapshot, bool, bool, bool) {
    let editor = editor(p);
    let redo = match p.present().content {
        Content::Source { redo, .. } => redo.activation.is_some(),
        _ => panic!("expected source"),
    };
    (
        editor.session.text(),
        editor.session.actions.snapshot(),
        editor.modified(),
        p.present().undo.activation.is_some(),
        redo,
    )
}

/// The worker sees only the moved request, as the host's thread would.
fn search(request: FindRequest) -> Option<FindReply> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || tx.send(request.run(|| false)).expect("deliver"));
    rx.recv().expect("reply").expect("in range")
}

fn reply(p: &Presenter, find: &mut Find, direction: Direction) -> FindReply {
    search(p.find_request(find, direction).expect("request")).expect("complete")
}

/// Activate with a capture taken at the moment of the jump.
fn jump(result: &FindReply, find: &Find, p: &mut Presenter) -> Result<(), Rejection> {
    let current = source(p);
    result.jump(find, p, &current)
}

fn selected_text(p: &Presenter) -> String {
    let input = p.source_input().expect("source");
    input.text[input.selected()].to_owned()
}

#[test]
fn requests_and_replies_move_to_a_worker() {
    fn is_send<T: Send>() {}
    is_send::<FindRequest>();
    is_send::<FindReply>();
}

#[test]
fn fresh_jump_selects_utf8_bytes_without_touching_history() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let before = document(&p);
    assert!(before.2 && before.3, "an edited draft is dirty with undo");

    let result = reply(&p, &mut find, Direction::Next);
    let current = source(&p);
    assert!(result.matches(&find, &current));
    // The insert left the caret at the end, so the first search wraps.
    assert_eq!((result.hit(), result.wrapped()), (Some(FIRST), true));
    result.jump(&find, &mut p, &current)?;
    assert_eq!(source(&p).selected(), FIRST);
    assert_eq!(selected_text(&p), "beta");

    // Next starts after the selected match, Previous before it.
    let result = reply(&p, &mut find, Direction::Next);
    jump(&result, &find, &mut p)?;
    assert_eq!(source(&p).selected(), SECOND);
    let result = reply(&p, &mut find, Direction::Previous);
    jump(&result, &find, &mut p)?;
    assert_eq!(source(&p).selected(), FIRST);
    let result = reply(&p, &mut find, Direction::Previous);
    assert_eq!((result.hit(), result.wrapped()), (Some(LAST), true));
    jump(&result, &find, &mut p)?;
    assert_eq!(source(&p).selected(), LAST);

    assert_eq!(document(&p), before);
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert!(editor(&p).session.text().is_empty());
    assert!(p.present().undo.activation.is_none());
    Ok(())
}

#[test]
fn a_clean_document_stays_clean_after_a_jump() -> Result<(), Rejection> {
    let mut p = Presenter::source_fixture();
    let text = editor(&p).session.text();
    let needle = &text[text.len() / 2..][..1];
    let mut find = Find::open(needle);
    let before = document(&p);
    assert!(!before.2 && !before.3, "fixture starts clean");
    let result = reply(&p, &mut find, Direction::Next);
    jump(&result, &find, &mut p)?;
    assert_eq!(selected_text(&p), needle);
    assert_eq!(document(&p), before);
    Ok(())
}

/// Delivery and jump refuse the reply, and the refused jump changes nothing.
fn assert_stale(result: &FindReply, find: &Find, p: &mut Presenter) {
    let current = source(p);
    let selection = current.selection();
    let before = document(p);
    assert!(!result.matches(find, &current));
    assert_eq!(result.jump(find, p, &current), Err(Rejection::Stale));
    assert_eq!(source(p).selection(), selection);
    assert_eq!(document(p), before);
}

#[test]
fn another_session_with_identical_text_is_stale() {
    let p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    let mut other = note();
    assert_eq!(editor(&other).session.text(), TEXT);
    assert_stale(&result, &find, &mut other);
}

#[test]
fn edits_and_undo_to_identical_text_are_stale() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    p.replace_source(&source(&p), "!")?;
    assert_stale(&result, &find, &mut p);
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(editor(&p).session.text(), TEXT);
    assert_stale(&result, &find, &mut p);
    Ok(())
}

#[test]
fn query_away_and_back_retires_the_request() {
    let mut p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    find.set_query("gamma");
    assert_stale(&result, &find, &mut p);
    find.set_query("beta");
    assert_stale(&result, &find, &mut p);
    // A reply never matches a different Find with the same query.
    assert_stale(&result, &Find::open("beta"), &mut p);
    let fresh = reply(&p, &mut find, Direction::Next);
    assert!(fresh.matches(&find, &source(&p)));
}

#[test]
fn an_episode_starts_insensitive_with_wraparound() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    // KELVIN SIGN is three bytes, so the hit is wider than the query.
    p.replace_source(&source(&p), "Beta \u{212A}appa")?;
    let mut find = Find::open("BETA");
    assert_eq!((find.case(), find.wraps()), (Case::Insensitive, true));
    let result = reply(&p, &mut find, Direction::Next);
    assert_eq!((result.hit(), result.wrapped()), (Some(0..4), true));
    find.set_query("kappa");
    let result = reply(&p, &mut find, Direction::Previous);
    assert_eq!(result.hit(), Some(5..12));
    let before = document(&p);
    jump(&result, &find, &mut p)?;
    assert_eq!(selected_text(&p), "\u{212A}appa");
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn exact_case_and_no_wrap_are_opt_outs() {
    let p = note();
    let mut find = Find::open("BETA");
    find.set_case(Case::Exact);
    assert_eq!(reply(&p, &mut find, Direction::Next).hit(), None);
    find.set_case(Case::Insensitive);
    // The caret is at the end, so only wraparound finds a match.
    find.set_wrap(false);
    assert!(!find.wraps());
    assert_eq!(reply(&p, &mut find, Direction::Next).hit(), None);
    find.set_wrap(true);
    let result = reply(&p, &mut find, Direction::Next);
    assert_eq!((result.hit(), result.wrapped()), (Some(FIRST), true));
}

#[test]
fn option_changes_retire_the_request_even_when_restored() {
    let mut p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    find.set_case(Case::Exact);
    assert_stale(&result, &find, &mut p);
    find.set_case(Case::Insensitive);
    assert_stale(&result, &find, &mut p);

    let result = reply(&p, &mut find, Direction::Next);
    find.set_wrap(false);
    find.set_wrap(true);
    assert_stale(&result, &find, &mut p);

    // A request in flight keeps the options it was issued with.
    let pending = request(&p, &mut find, Direction::Next);
    find.set_case(Case::Exact);
    let late = search(pending).expect("complete");
    assert_eq!(late.hit(), Some(FIRST));
    assert_stale(&late, &find, &mut p);

    // Options set while dismissed apply after reopening, which retires.
    find.dismiss();
    find.set_case(Case::Insensitive);
    find.set_wrap(false);
    assert!(!find.is_open());
    find.reopen();
    let fresh = reply(&p, &mut find, Direction::Next);
    assert_eq!(fresh.hit(), None, "no wraparound from the end");
    assert!(fresh.matches(&find, &source(&p)));
}

#[test]
fn dismissal_and_reopening_retire_the_request() {
    let mut p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    find.dismiss();
    assert!(!find.is_open());
    assert_stale(&result, &find, &mut p);
    assert!(matches!(
        p.find_request(&mut find, Direction::Next),
        Err(Rejection::Stale)
    ));
    // A query edit while dismissed does not reopen Find.
    find.set_query("beta");
    assert!(!find.is_open());
    find.reopen();
    assert_stale(&result, &find, &mut p);
    let fresh = reply(&p, &mut find, Direction::Next);
    assert!(fresh.matches(&find, &source(&p)));
}

#[test]
fn returning_to_source_retires_the_previous_binding() {
    let mut p = Presenter::source_fixture();
    let mut find = Find::open("e");
    let result = reply(&p, &mut find, Direction::Next);
    for _ in 0..2 {
        let view = p.present().view_destination().expect("other view");
        p.activate(view.activation.expect("switch"));
    }
    let current = source(&p);
    assert_eq!(current.binding().snapshot(), result.binding.snapshot());
    assert_stale(&result, &find, &mut p);
}

#[test]
fn a_reply_delivered_fresh_can_go_stale_before_the_jump() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    assert!(result.matches(&find, &source(&p)));
    // A capture taken before an edit is refused by the pane itself.
    let early = source(&p);
    p.replace_source(&source(&p), "x")?;
    let before = document(&p);
    assert_eq!(result.jump(&find, &mut p, &early), Err(Rejection::Stale));
    assert_eq!(document(&p), before);
    assert_stale(&result, &find, &mut p);

    let result = reply(&p, &mut find, Direction::Next);
    assert!(result.matches(&find, &source(&p)));
    find.set_query("beta");
    assert_stale(&result, &find, &mut p);
    Ok(())
}

#[test]
fn composition_refuses_requests_and_jumps_and_keeps_its_preedit() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let result = reply(&p, &mut find, Direction::Next);
    p.mark_source(&source(&p), None, " beta", None)?;
    let marked = source(&p);
    let input = p.source_input().expect("source");
    let committed = editor(&p).session.actions.snapshot();

    assert!(matches!(
        p.find_request(&mut find, Direction::Next),
        Err(Rejection::Stale)
    ));
    assert!(!result.matches(&find, &marked));
    assert_eq!(result.jump(&find, &mut p, &marked), Err(Rejection::Stale));

    let after = source(&p);
    assert!(after.is_marked());
    assert_eq!(after.marked(), marked.marked());
    assert_eq!(after.selection(), marked.selection());
    assert_eq!(p.source_input().expect("source").text, input.text);
    assert_eq!(editor(&p).session.actions.snapshot(), committed);
    assert_eq!(editor(&p).session.text(), TEXT);

    // The mark replaced the target, so the reply stays retired afterwards.
    p.cancel_source(&source(&p))?;
    assert!(!source(&p).is_marked());
    assert_stale(&result, &find, &mut p);
    Ok(())
}

#[test]
fn missing_and_invalid_hits_are_refused() {
    let mut p = note();
    let mut find = Find::open("absent");
    let none = reply(&p, &mut find, Direction::Next);
    assert!(none.matches(&find, &source(&p)));
    assert_eq!(none.hit(), None);
    let before = document(&p);
    let selection = source(&p).selection();
    assert_eq!(jump(&none, &find, &mut p), Err(Rejection::InvalidRange));

    // Hits the engine cannot produce: inside a scalar, past the end, empty.
    let mut find = Find::open("beta");
    let valid = reply(&p, &mut find, Direction::Next);
    for range in [1..3, 0..TEXT.len() + 1, 3..3] {
        let mut hit = valid.hit.clone().expect("hit");
        hit.range = range;
        let invalid = FindReply {
            binding: valid.binding,
            ticket: valid.ticket,
            request: valid.request,
            target: valid.target.clone(),
            hit: Some(hit),
        };
        let current = source(&p);
        assert!(invalid.matches(&find, &current));
        assert_eq!(
            invalid.jump(&find, &mut p, &current),
            Err(Rejection::InvalidRange)
        );
        assert_eq!(source(&p).selection(), selection);
        assert_eq!(document(&p), before);
    }
}

#[test]
fn cancellation_returns_nothing_and_releases_the_text() {
    let mut p = Presenter::untitled();
    let long = format!("{}needle", "a".repeat(find::POLL_BYTES * 64));
    p.replace_source(&source(&p), &long).expect("insert");
    let mut find = Find::open("needle");

    // Cancelled before it starts, on a real worker.
    let cancel = Arc::new(AtomicBool::new(true));
    let request = p.find_request(&mut find, Direction::Next).expect("request");
    let flag = cancel.clone();
    let result = thread::spawn(move || request.run(|| flag.load(Ordering::Relaxed)))
        .join()
        .expect("worker");
    assert!(matches!(result, Ok(None)));

    // Cancelled mid-scan: polls continue until the host cancels.
    let polls = Arc::new(AtomicUsize::new(0));
    let request = p.find_request(&mut find, Direction::Next).expect("request");
    let counter = polls.clone();
    let result =
        thread::spawn(move || request.run(|| counter.fetch_add(1, Ordering::Relaxed) == 3))
            .join()
            .expect("worker");
    assert!(matches!(result, Ok(None)));
    assert_eq!(polls.load(Ordering::Relaxed), 4);

    // The released captures leave room for the next one.
    let fresh = reply(&p, &mut find, Direction::Next);
    assert_eq!(fresh.hit(), Some(long.len() - 6..long.len()));
}

// Request races. Next and Previous keep the episode ticket, so each request
// carries its own identity and the source target it started from.

fn request(p: &Presenter, find: &mut Find, direction: Direction) -> FindRequest {
    p.find_request(find, direction).expect("request")
}

/// Select FIRST through a fresh reply so later requests start from a match.
fn at_first(p: &mut Presenter, find: &mut Find) {
    let result = reply(p, find, Direction::Next);
    jump(&result, find, p).expect("first jump");
    assert_eq!(source(p).selected(), FIRST);
}

#[test]
fn out_of_order_replies_apply_only_the_latest_intent() -> Result<(), Rejection> {
    // Next then Previous, with Previous answered first.
    let mut p = note();
    let mut find = Find::open("beta");
    at_first(&mut p, &mut find);
    let ticket = find.ticket;
    let next = request(&p, &mut find, Direction::Next);
    let previous = request(&p, &mut find, Direction::Previous);
    assert_eq!(find.ticket, ticket, "the episode ticket is unchanged");
    let previous = search(previous).expect("complete");
    let next = search(next).expect("complete");
    assert_eq!(next.hit(), Some(SECOND));
    jump(&previous, &find, &mut p)?;
    assert_eq!(source(&p).selected(), LAST);
    // The superseded Next arrives late against an unchanged revision.
    assert_stale(&next, &find, &mut p);
    assert_eq!(source(&p).selected(), LAST);

    // Same requests, delivered in issue order: the older one is refused
    // before the newer one jumps.
    let mut p = note();
    at_first(&mut p, &mut find);
    let next = search(request(&p, &mut find, Direction::Next)).expect("complete");
    let previous = search(request(&p, &mut find, Direction::Previous)).expect("complete");
    assert_stale(&next, &find, &mut p);
    assert_eq!(source(&p).selected(), FIRST);
    jump(&previous, &find, &mut p)?;
    assert_eq!(source(&p).selected(), LAST);
    Ok(())
}

#[test]
fn a_caret_move_while_in_flight_retires_the_request() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    at_first(&mut p, &mut find);
    let before = document(&p);
    let next = request(&p, &mut find, Direction::Next);
    // The person clicks into the last line before the reply arrives. Only
    // the selection changes, not the revision.
    let caret = Anchor {
        byte: LAST.start,
        affinity: Affinity::After,
    };
    p.select_source(&source(&p), Selection::caret(caret))?;
    assert_eq!(document(&p), before);
    let next = search(next).expect("complete");
    assert_eq!(next.hit(), Some(SECOND), "searched from the old selection");
    assert!(next.binding.snapshot() == source(&p).binding().snapshot());
    assert_stale(&next, &find, &mut p);
    assert_eq!(source(&p).selected(), LAST.start..LAST.start);

    // A new request starts at the caret.
    let fresh = reply(&p, &mut find, Direction::Next);
    assert_eq!(fresh.hit(), Some(LAST));
    jump(&fresh, &find, &mut p)?;
    assert_eq!(source(&p).selected(), LAST);
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn moving_away_and_back_before_the_first_jump_retires_the_request() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let origin = source(&p).selection();
    let before = document(&p);
    let next = request(&p, &mut find, Direction::Next);
    let caret = Anchor {
        byte: LAST.start,
        affinity: Affinity::After,
    };
    p.select_source(&source(&p), Selection::caret(caret))?;
    // The late reply loses to the click even once the caret is back.
    p.select_source(&source(&p), origin)?;
    assert_eq!(source(&p).selection(), origin);
    let next = search(next).expect("complete");
    assert_eq!(next.hit(), Some(FIRST));
    assert_stale(&next, &find, &mut p);
    assert_eq!(source(&p).selection(), origin);
    assert_eq!(document(&p), before);

    // A new request from the restored selection may jump.
    let fresh = reply(&p, &mut find, Direction::Next);
    assert_eq!(fresh.hit(), Some(FIRST));
    jump(&fresh, &find, &mut p)?;
    assert_eq!(source(&p).selected(), FIRST);
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn repeat_navigation_needs_a_new_request() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let first = reply(&p, &mut find, Direction::Next);
    jump(&first, &find, &mut p)?;
    assert_eq!(source(&p).selected(), FIRST);
    // Activating the same reply again, even with a fresh capture, is refused.
    assert_stale(&first, &find, &mut p);

    // Each intentional Next issues a new request from the current selection.
    let second = reply(&p, &mut find, Direction::Next);
    jump(&second, &find, &mut p)?;
    assert_eq!(source(&p).selected(), SECOND);
    // A replayed older reply cannot pull the selection back.
    assert_stale(&first, &find, &mut p);
    assert_eq!(source(&p).selected(), SECOND);
    let last = reply(&p, &mut find, Direction::Next);
    jump(&last, &find, &mut p)?;
    assert_eq!(source(&p).selected(), LAST);
    assert_stale(&second, &find, &mut p);
    assert_stale(&last, &find, &mut p);
    assert_eq!(source(&p).selected(), LAST);
    Ok(())
}

#[test]
fn restoring_the_origin_after_a_jump_does_not_revive_the_reply() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta");
    let origin = source(&p).selection();
    let first = reply(&p, &mut find, Direction::Next);
    jump(&first, &find, &mut p)?;
    assert_eq!(source(&p).selected(), FIRST);
    p.select_source(&source(&p), origin)?;
    assert_eq!(source(&p).selection(), origin);
    let before = document(&p);
    assert_stale(&first, &find, &mut p);
    assert_eq!(source(&p).selection(), origin);
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn a_wrapped_jump_to_the_selected_match_retires_the_reply() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), "beta")?;
    let mut find = Find::open("beta");
    let first = reply(&p, &mut find, Direction::Next);
    jump(&first, &find, &mut p)?;
    assert_eq!(source(&p).selected(), 0..4);
    let before = document(&p);

    // The only match is already selected, so Next wraps back to it.
    let again = reply(&p, &mut find, Direction::Next);
    assert_eq!((again.hit(), again.wrapped()), (Some(0..4), true));
    jump(&again, &find, &mut p)?;
    assert_eq!(source(&p).selected(), 0..4);
    assert_eq!(document(&p), before);
    // The selection is unchanged, yet neither reply can jump again.
    assert_stale(&again, &find, &mut p);
    assert_stale(&first, &find, &mut p);
    Ok(())
}
