use pell_views::{
    operations::{Continuation, Decision, Transition},
    presentation::{
        CloseAnswer::{Cancel, Discard},
        Presenter, SourceCommand,
        files::{Opened, labels},
    },
};

fn note(text: &str) -> Presenter {
    let mut p = Presenter::untitled();
    p.insert_source(&p.source_input().expect("input"), None, text)
        .expect("type");
    p
}

fn open(p: &mut Presenter) -> Decision {
    let next = Continuation::Open(Opened::Editable(note("replacement")));
    let Transition::Confirm(decision) = Decision::start(p, next) else {
        panic!("dirty document must prompt");
    };
    assert_eq!(decision.warning(), labels::REPLACE);
    decision
}

#[test]
fn canceled_open_cannot_supply_a_later_new_at_the_same_revision() {
    let mut p = note("original");
    let decision = open(&mut p);
    let old = decision.request();
    assert!(matches!(
        decision.answer(&mut p, old, Cancel),
        Transition::Stay
    ));
    assert_eq!(p.source_input().expect("input").text, "original");
    let Transition::Confirm(new) = Decision::start(&mut p, Continuation::New) else {
        panic!("still dirty");
    };
    let request = new.request();
    let Transition::Confirm(new) = new.answer(&mut p, old, Discard) else {
        panic!("late discard must leave New pending");
    };
    assert!(matches!(
        new.answer(&mut p, request, Discard),
        Transition::Proceed(Continuation::New)
    ));
    assert!(!p.answer_new(&request, Discard));
}

#[test]
fn repeated_close_and_foreign_reply_preserve_open_until_save_succeeds() {
    let mut p = note("original");
    let mut other = note("other");
    let replacement = note("replacement");
    let expected = replacement.draft().expect("expected session");
    let other_copy = note("replacement").draft().expect("different session");
    let Transition::Confirm(decision) =
        Decision::start(&mut p, Continuation::Open(Opened::Editable(replacement)))
    else {
        panic!("dirty document must prompt");
    };
    let request = decision.request();
    assert!(matches!(
        Decision::start(&mut p, Continuation::Close),
        Transition::Stay
    ));
    assert!(p.pending_close() == Some(request));
    other.request_new().expect("other decision");
    let Transition::Confirm(decision) = decision.answer(&mut other, request, Discard) else {
        panic!("wrong session");
    };
    let wrong = other.draft().expect("other draft");
    let Transition::Confirm(decision) = decision.saved(&mut p, wrong, "wrong".into()) else {
        panic!("wrong draft");
    };
    assert!(p.destination().is_none());
    let draft = p.draft().expect("retry");
    let Transition::Proceed(Continuation::Open(Opened::Editable(next))) =
        decision.saved(&mut p, draft, "original.txt".into())
    else {
        panic!("save must resume Open");
    };
    assert!(next.accepts_draft(&expected));
    assert!(!next.accepts_draft(&other_copy));
    assert_eq!(next.source_input().expect("input").text, "replacement");
    assert!(p.pending_close().is_none());
}

#[test]
fn changed_source_refuses_discard() {
    let mut p = note("original");
    let decision = open(&mut p);
    let request = decision.request();
    p.source_command(&p.source_input().expect("input"), SourceCommand::Undo)
        .expect("undo");
    assert!(matches!(
        decision.answer(&mut p, request, Discard),
        Transition::Stay
    ));
    assert!(p.pending_close().is_none());
}

#[test]
fn an_open_cannot_be_rebuilt_as_new_or_close() {
    let mut p = note("original");
    let decision = open(&mut p);
    let request = decision.request();
    assert!(!p.answer_new(&request, Discard));
    assert!(!p.answer_close(&request, Discard));
    assert!(Decision::at_launch(&mut p).is_none());
    assert!(p.pending_close().is_none());
    assert_eq!(p.source_input().expect("current").text, "original");
    assert!(matches!(
        decision.answer(&mut p, request, Discard),
        Transition::Confirm(_)
    ));
    assert!(p.request_close().is_some());
}

#[test]
fn launch_preserves_the_presenters_pending_destination() {
    for new in [false, true] {
        let mut p = note("original");
        let request = if new {
            p.request_new()
        } else {
            p.request_close()
        }
        .expect("dirty");
        let decision = Decision::at_launch(&mut p).expect("launch prompt");
        assert!(matches!(
            (new, decision.answer(&mut p, request, Discard)),
            (true, Transition::Proceed(Continuation::New))
                | (false, Transition::Proceed(Continuation::Close))
        ));
    }
}
