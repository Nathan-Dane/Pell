//! Isolate process-wide reader saturation in this test binary.
use pell_actions::{DocumentResources, Rejection, Session};
use pell_views::presentation::{
    Presenter, SourceCapture,
    find::{Find, Hit, Mode},
};
use std::{ops::Range, thread};

const BODY: &str = "alpha beta\nbeta";
// Each slot covers one live, queued or retiring owner across all windows.
const CAPACITY: usize = 256;

fn source(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

/// Visible text, selection, dirty state and undo.
fn state(p: &Presenter) -> (String, Range<usize>, bool, bool) {
    let shown = p.present();
    (
        p.source_input().expect("source").text,
        source(p).selected(),
        shown.identity.expect("identity").modified,
        shown.undo.activation.is_some(),
    )
}

#[test]
fn find_needs_no_reader_reservation() -> std::io::Result<()> {
    let resources = DocumentResources::start()?;
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), BODY).expect("insert");
    let mut find = Find::open("beta").expect("query");
    let before = state(&p);
    let other = Session::new("other".into());
    let mut held = Vec::new();
    loop {
        match other.capture() {
            Ok(reader) => held.push(reader),
            Err(Rejection::Busy) => break,
            Err(error) => panic!("unexpected refusal {error:?}"),
        }
        assert!(held.len() <= CAPACITY);
    }
    assert!(!held.is_empty());
    let request = p
        .find_request(&mut find, Mode::Query)
        .expect("bounded copy");
    let reply = thread::spawn(move || request.run(|| false))
        .join()
        .expect("worker")
        .expect("valid")
        .expect("complete");
    assert_eq!(state(&p), before);
    let live = source(&p).find_capture().expect("unmarked");
    let step = reply
        .automatic(&mut find, &live)
        .expect("fresh")
        .expect("match");
    assert_eq!(step.hit, Hit::Text(6..10));
    reply.jump_source(&find, &mut p, &step.hit).expect("jump");
    let (text, _, dirty, undo) = before;
    assert_eq!(state(&p), (text, 6..10, dirty, undo));
    assert!(matches!(other.capture(), Err(Rejection::Busy)));
    drop((held, other, p));
    resources.shutdown()
}
