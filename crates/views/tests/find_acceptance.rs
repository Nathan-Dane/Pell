//! A host drives current-document Find only through the public Presenter,
//! SourceCapture and Find API. It never sees a Session. Requests run on a real
//! worker thread and replies are accepted or refused against a fresh capture at
//! delivery and at the jump.
use pell_views::presentation::{
    Content, Direction, Presenter, Rejection, SourceCapture, SourceCommand,
    find::{Case, Find, FindReply, FindRequest, Hit, Mode},
};
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

const BODY: &str = "alpha beta\r\nbeta gamma\nbeta";

fn source(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

fn note() -> Presenter {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), BODY).expect("insert");
    p
}

/// Visible text, selection, dirty state and both history directions.
fn state(p: &Presenter) -> (String, Range<usize>, bool, bool, bool) {
    let shown = p.present();
    let Content::Source { redo, .. } = shown.content else {
        panic!("expected source");
    };
    (
        p.source_input().expect("source").text,
        source(p).selected(),
        shown.identity.expect("identity").modified,
        shown.undo.activation.is_some(),
        redo.activation.is_some(),
    )
}

/// The host's worker: a cancel flag and a channel back to the input thread.
fn spawn(request: FindRequest, cancel: Arc<AtomicBool>) -> mpsc::Receiver<Option<FindReply>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let reply = request.run(|| cancel.load(Ordering::Relaxed));
        tx.send(reply.expect("in range")).expect("deliver");
    });
    rx
}

fn search(p: &Presenter, find: &mut Find) -> FindReply {
    let request = p.find_request(find, Mode::Query).expect("request");
    spawn(request, Arc::default())
        .recv()
        .expect("reply")
        .expect("complete")
}

fn jump(reply: &FindReply, find: &mut Find, p: &mut Presenter) -> Result<(), Rejection> {
    let live = source(p).find_capture()?;
    let step = reply
        .manual(find, &live, Direction::Next)?
        .ok_or(Rejection::InvalidRange)?;
    reply.jump_source(find, p, &step.hit)
}

#[test]
fn a_fresh_reply_selects_its_bytes_and_leaves_history_alone() {
    let mut p = note();
    let mut find = Find::open("gamma").expect("query");
    let (text, _, dirty, undo, redo) = state(&p);
    let reply = search(&p, &mut find);
    assert!(reply.matches(&find, &source(&p).find_capture().expect("unmarked")));
    assert_eq!(jump(&reply, &mut find, &mut p), Ok(()));
    assert_eq!(state(&p), (text, 17..22, dirty, undo, redo));
    let input = p.source_input().expect("source");
    assert_eq!(&input.text[input.selected()], "gamma");
}

#[test]
fn an_edit_and_its_undo_retire_a_delivered_reply() {
    let mut p = note();
    let mut find = Find::open("beta").expect("query");
    let reply = search(&p, &mut find);
    p.replace_source(&source(&p), "!").expect("edit");
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(p.source_input().expect("source").text, BODY);
    let before = state(&p);
    assert!(!reply.matches(&find, &source(&p).find_capture().expect("unmarked")));
    assert_eq!(jump(&reply, &mut find, &mut p), Err(Rejection::Stale));
    assert_eq!(state(&p), before);
}

#[test]
fn query_episodes_and_other_documents_retire_a_reply() {
    let mut p = note();
    let mut find = Find::open("beta").expect("query");
    let reply = search(&p, &mut find);
    let mut other = note();
    assert_eq!(jump(&reply, &mut find, &mut other), Err(Rejection::Stale));

    find.set_query("gamma").expect("query");
    find.set_query("beta").expect("query");
    assert_eq!(jump(&reply, &mut find, &mut p), Err(Rejection::Stale));
    let reply = search(&p, &mut find);
    find.dismiss();
    find.reopen();
    let before = state(&p);
    assert_eq!(jump(&reply, &mut find, &mut p), Err(Rejection::Stale));
    assert_eq!(state(&p), before);
}

#[test]
fn composition_holds_back_delivery_and_jump() {
    let mut p = note();
    let mut find = Find::open("beta").expect("query");
    let reply = search(&p, &mut find);
    p.mark_source(&source(&p), None, "be", None).expect("mark");
    let marked = source(&p);
    let text = p.source_input().expect("source").text;
    assert!(marked.find_capture().is_err());
    assert_eq!(
        reply.jump_source(&find, &mut p, &Hit::Text(6..10)),
        Err(Rejection::Stale)
    );
    assert!(p.find_request(&mut find, Mode::Query).is_err());
    assert_eq!(source(&p).marked(), marked.marked());
    assert_eq!(p.source_input().expect("source").text, text);
    p.cancel_source(&marked).expect("cancel mark");
    let live = source(&p).find_capture().expect("unmarked");
    assert_eq!(reply.automatic(&mut find, &live), Ok(None));
}

#[test]
fn a_cancelled_worker_publishes_nothing() {
    let p = note();
    let mut find = Find::open("beta").expect("query");
    let request = p.find_request(&mut find, Mode::Query).expect("request");
    let reply = spawn(request, Arc::new(AtomicBool::new(true)));
    assert!(reply.recv().expect("worker finished").is_none());
    assert!(search(&p, &mut find).matches(&find, &source(&p).find_capture().expect("unmarked")));
}

#[test]
fn case_options_reach_the_worker_and_retire_older_replies() {
    let mut p = note();
    let mut find = Find::open("GAMMA").expect("query");
    let reply = search(&p, &mut find);
    assert_eq!(
        reply
            .step(
                &source(&p).find_capture().expect("live").position,
                Direction::Next,
                true
            )
            .expect("step")
            .expect("match")
            .hit,
        Hit::Text(17..22)
    );
    find.set_case(Case::Exact);
    let before = state(&p);
    assert_eq!(jump(&reply, &mut find, &mut p), Err(Rejection::Stale));
    assert_eq!(state(&p), before);
    assert!(
        search(&p, &mut find)
            .step(
                &source(&p).find_capture().expect("live").position,
                Direction::Next,
                true
            )
            .expect("step")
            .is_none()
    );
    find.set_case(Case::Insensitive);
    let reply = search(&p, &mut find);
    assert_eq!(jump(&reply, &mut find, &mut p), Ok(()));
    assert_eq!(state(&p).1, 17..22);
}
