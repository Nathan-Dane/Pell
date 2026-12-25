//! Keep the process-wide document resources isolated in this binary: retained
//! Find text saturates the real reader slots and a cancelled worker returns one.
use pell_actions::{DocumentResources, Rejection};
use pell_views::presentation::{
    Direction, Presenter, SourceCapture,
    find::{Find, FindReply, FindRequest},
};
use std::{
    ops::Range,
    thread,
    time::{Duration, Instant},
};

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

fn run(request: FindRequest, cancelled: bool) -> Option<FindReply> {
    thread::spawn(move || request.run(|| cancelled))
        .join()
        .expect("worker")
        .expect("in range")
}

/// Release reaches the slot through the disposal thread, so allow it a
/// bounded moment. Every retry is a refused attempt.
fn request_within(p: &Presenter, find: &mut Find, deadline: Duration) -> FindRequest {
    let deadline = Instant::now() + deadline;
    loop {
        match p.find_request(find, Direction::Next, true) {
            Ok(request) => return request,
            Err(Rejection::Busy) => {
                assert!(Instant::now() < deadline, "reader slot was not returned");
                thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("unexpected refusal {error:?}"),
        }
    }
}

#[test]
fn retained_text_saturates_and_cancellation_returns_a_slot() -> std::io::Result<()> {
    let resources = DocumentResources::start()?;
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), BODY).expect("insert");
    let mut find = Find::open("beta");
    let before = state(&p);

    // Each outstanding request retains one revision of the text.
    let mut held = Vec::new();
    loop {
        match p.find_request(&mut find, Direction::Next, true) {
            Ok(request) => held.push(request),
            Err(Rejection::Busy) => break,
            Err(error) => panic!("unexpected refusal {error:?}"),
        }
        assert!(held.len() <= CAPACITY, "reader admission must be bounded");
    }
    assert!(!held.is_empty());
    assert_eq!(state(&p), before, "Busy changes nothing");

    // A cancelled worker publishes nothing and returns exactly one slot.
    let cancelled = held.pop().expect("held request");
    assert!(run(cancelled, true).is_none());
    let fresh = request_within(&p, &mut find, Duration::from_secs(5));
    assert!(matches!(
        p.find_request(&mut find, Direction::Next, true),
        Err(Rejection::Busy)
    ));

    // That refused attempt was a newer intent, so the fresh reply is retired.
    let retired = run(fresh, false).expect("complete");
    assert_eq!(retired.hit(), Some(6..10));
    assert!(!retired.matches(&find, &source(&p)));
    let current = source(&p);
    assert_eq!(retired.jump(&find, &mut p, &current), Err(Rejection::Stale));
    assert_eq!(state(&p), before);

    // With the held captures gone, a new request jumps.
    drop(held);
    let reply =
        run(request_within(&p, &mut find, Duration::from_secs(5)), false).expect("complete");
    let current = source(&p);
    assert!(reply.matches(&find, &current));
    reply.jump(&find, &mut p, &current).expect("jump");
    let (text, _, dirty, undo) = before;
    assert_eq!(state(&p), (text, 6..10, dirty, undo));

    drop((reply, retired, p));
    resources.shutdown()
}
