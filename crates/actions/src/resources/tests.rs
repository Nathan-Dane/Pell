use super::*;
use crate::{Edit, Session};

fn insert(value: &str) -> Edit<'_> {
    Edit::Replace { range: 0..0, value }
}

// Keep the process registration in a single test. Other cases inject a lane.
#[test]
fn admission_retries_and_late_readers_outlive_shutdown() -> io::Result<()> {
    let app = DocumentResources::start()?;
    assert!(matches!(
        DocumentResources::start(),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists
    ));
    let mut held: Vec<_> = (0..CAPACITY)
        .map(|_| app.registration.lane.try_reserve().expect("slot"))
        .collect();
    assert_eq!(
        Session::bounded(String::new(), 1).err(),
        Some(Rejection::Busy)
    );
    let mut session = Session::new(String::new());
    let before = session.snapshot();
    assert_eq!(session.apply(before, insert("a")), Err(Rejection::Busy));
    assert_eq!(session.snapshot(), before);
    held.truncate(CAPACITY - TRANSIENT_SLOTS - 1);
    session.apply(before, insert("a")).expect("retry");
    assert_eq!(
        Session::bounded(String::new(), 1).err(),
        Some(Rejection::Busy)
    );
    // At the document limit both capture and an effective fork still work.
    let reader = session.capture().expect("reader");
    let last = reader.clone();
    drop(reader);
    held.extend((1..TRANSIENT_SLOTS).map(|_| app.registration.lane.try_reserve().expect("slot")));
    assert!(matches!(session.capture(), Err(Rejection::Busy)));
    drop(held.pop());
    session.apply(session.snapshot(), Edit::Undo).expect("undo");
    session
        .apply(session.snapshot(), insert("c"))
        .expect("fork");
    session
        .apply(session.snapshot(), insert("b"))
        .expect("reuse session ticket");
    drop(session);
    drop(held);
    app.shutdown()?;
    assert!(active_lane().is_none());
    assert!(last.content().chunks(0..1).expect("old text").eq(["a"]));
    drop(last);
    DocumentResources::start()?.shutdown()
}

#[test]
fn only_effective_fork_needs_an_extra_slot() -> io::Result<()> {
    let (supervisor, lane) = Supervisor::new(2)?;
    let document = OwnedDocument {
        document: Some(Document::new("x")),
        ticket: Some(lane.try_reserve().expect("document")),
        lane: Some(Arc::new(lane.clone())),
    };
    let mut session = Session::with_document(document, None);
    let held = lane.try_reserve().expect("remaining slot");
    session
        .apply(session.snapshot(), insert("a"))
        .expect("append history");
    session.apply(session.snapshot(), Edit::Undo).expect("undo");
    let before = session.snapshot();
    let same = session
        .apply(
            before,
            Edit::Replace {
                range: 0..1,
                value: "x",
            },
        )
        .expect("identical");
    assert!(same.delta().is_none());
    assert_eq!(session.apply(before, insert("b")), Err(Rejection::Busy));
    assert_eq!(session.snapshot(), before);
    assert!(session.document().can_redo());
    drop(held);
    session.apply(before, insert("b")).expect("fork");
    assert!(!session.document().can_redo());
    drop((session, lane));
    supervisor.join()
}
