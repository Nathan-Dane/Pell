//! A host drives current-document Find only through the public Presenter,
//! SourceCapture and Find API. It never sees a Session. Requests run on a real
//! worker thread and replies are accepted or refused against a fresh capture at
//! delivery and at the jump.
use pell_views::presentation::{
    Content, Direction, Presenter, Rejection, SourceCapture, SourceCommand,
    find::{Case, Find, FindReply, FindRequest},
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

fn search(p: &Presenter, find: &mut Find, direction: Direction) -> FindReply {
    let request = p.find_request(find, direction).expect("request");
    spawn(request, Arc::default())
        .recv()
        .expect("reply")
        .expect("complete")
}

fn jump(reply: &FindReply, find: &Find, p: &mut Presenter) -> Result<(), Rejection> {
    let current = source(p);
    reply.jump(find, p, &current)
}

#[test]
fn a_fresh_reply_selects_its_bytes_and_leaves_history_alone() {
    let mut p = note();
    let mut find = Find::open("gamma");
    let (text, _, dirty, undo, redo) = state(&p);
    let reply = search(&p, &mut find, Direction::Next);
    assert!(reply.matches(&find, &source(&p)));
    assert_eq!(jump(&reply, &find, &mut p), Ok(()));
    assert_eq!(state(&p), (text, 17..22, dirty, undo, redo));
    let input = p.source_input().expect("source");
    assert_eq!(&input.text[input.selected()], "gamma");
}

#[test]
fn an_edit_and_its_undo_retire_a_delivered_reply() {
    let mut p = note();
    let mut find = Find::open("beta");
    let reply = search(&p, &mut find, Direction::Next);
    p.replace_source(&source(&p), "!").expect("edit");
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(p.source_input().expect("source").text, BODY);
    let before = state(&p);
    assert!(!reply.matches(&find, &source(&p)));
    assert_eq!(jump(&reply, &find, &mut p), Err(Rejection::Stale));
    assert_eq!(state(&p), before);
}

#[test]
fn query_episodes_and_other_documents_retire_a_reply() {
    let mut p = note();
    let mut find = Find::open("beta");
    let reply = search(&p, &mut find, Direction::Next);
    let mut other = note();
    assert_eq!(jump(&reply, &find, &mut other), Err(Rejection::Stale));

    find.set_query("gamma");
    find.set_query("beta");
    assert_eq!(jump(&reply, &find, &mut p), Err(Rejection::Stale));
    let reply = search(&p, &mut find, Direction::Next);
    find.dismiss();
    find.reopen();
    let before = state(&p);
    assert_eq!(jump(&reply, &find, &mut p), Err(Rejection::Stale));
    assert_eq!(state(&p), before);
}

#[test]
fn composition_holds_back_delivery_and_jump() {
    let mut p = note();
    let mut find = Find::open("beta");
    let reply = search(&p, &mut find, Direction::Next);
    p.mark_source(&source(&p), None, "be", None).expect("mark");
    let marked = source(&p);
    let text = p.source_input().expect("source").text;
    assert!(!reply.matches(&find, &marked));
    assert_eq!(reply.jump(&find, &mut p, &marked), Err(Rejection::Stale));
    assert!(p.find_request(&mut find, Direction::Next).is_err());
    assert_eq!(source(&p).marked(), marked.marked());
    assert_eq!(p.source_input().expect("source").text, text);
}

#[test]
fn a_cancelled_worker_publishes_nothing() {
    let p = note();
    let mut find = Find::open("beta");
    let request = p.find_request(&mut find, Direction::Next).expect("request");
    let reply = spawn(request, Arc::new(AtomicBool::new(true)));
    assert!(reply.recv().expect("worker finished").is_none());
    assert!(search(&p, &mut find, Direction::Next).matches(&find, &source(&p)));
}

#[test]
fn case_options_reach_the_worker_and_retire_older_replies() {
    let mut p = note();
    let mut find = Find::open("GAMMA");
    let reply = search(&p, &mut find, Direction::Next);
    assert_eq!(reply.hit(), Some(17..22));
    find.set_case(Case::Exact);
    let before = state(&p);
    assert_eq!(jump(&reply, &find, &mut p), Err(Rejection::Stale));
    assert_eq!(state(&p), before);
    assert_eq!(search(&p, &mut find, Direction::Next).hit(), None);
    find.set_case(Case::Insensitive);
    let reply = search(&p, &mut find, Direction::Next);
    assert_eq!(jump(&reply, &find, &mut p), Ok(()));
    assert_eq!(state(&p).1, 17..22);
}
