use super::*;
use crate::{EDITABLE_LIMIT, Edit};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default, Clone)]
struct Host(Rc<RefCell<Vec<RestoredSession>>>);

impl Host {
    fn issue(&self, rows: &[(u64, &str)], read: bool, open: bool) -> History {
        let archive = archive::Archive::fixture(rows).expect("private archive");
        self.grant(Arc::new(archive), read, open)
    }

    fn grant(&self, archive: Arc<archive::Archive>, read: bool, open: bool) -> History {
        let copies = self.0.clone();
        History {
            grant: Arc::new(Grant {
                archive,
                revoked: AtomicBool::new(false),
                read,
                open,
            }),
            install: Box::new(move |session| {
                copies.borrow_mut().push(session);
                Ok(OpenId::new())
            }),
        }
    }
}

fn invoke(history: &mut History, request: Request) -> Result<Outcome, HistoryFailure> {
    let delivery = history.start(request)?.run();
    history.finish(delivery)
}

fn list(history: &mut History) -> Vec<Row> {
    let Outcome::Listed(rows) = invoke(history, Request::List).expect("list") else {
        panic!("expected metadata")
    };
    rows
}

#[test]
fn metadata_is_chronological_and_preview_stops_before_a_split_scalar() {
    let prefix = "a".repeat(PREVIEW_BYTES - 1);
    let text = format!("{prefix}🦀");
    let mut history = Host::default().issue(&[(9, &text), (8, "é")], true, false);
    let rows = list(&mut history);
    assert_eq!((rows[0].saved_seconds, rows[0].bytes), (9, text.len()));
    assert_eq!((rows[1].saved_seconds, rows[1].bytes), (8, 2));
    assert_eq!(
        invoke(&mut history, Request::Preview(rows[0].id)),
        Ok(Outcome::Preview {
            text: prefix,
            truncated: true
        })
    );
    assert_eq!(
        invoke(&mut history, Request::Preview(rows[1].id)),
        Ok(Outcome::Preview {
            text: "é".to_owned(),
            truncated: false
        })
    );
    assert_eq!(
        invoke(&mut history, Request::Restore(rows[0].id)),
        Err(HistoryFailure::Denied)
    );
}

#[test]
fn only_the_host_receives_fresh_copies_with_exact_prefix_and_body() {
    let host = Host::default();
    let text = "\u{feff}é\r\nα\nβ\r";
    let mut history = host.issue(&[(1, text), (2, "")], false, true);
    let rows = list(&mut history);
    assert_eq!(
        invoke(&mut history, Request::Preview(rows[0].id)),
        Err(HistoryFailure::Denied)
    );
    let mut ids = Vec::new();
    for index in [0, 0, 1] {
        let Outcome::Restored(id) =
            invoke(&mut history, Request::Restore(rows[index].id)).expect("restore")
        else {
            panic!("expected open identity")
        };
        assert!(!ids.contains(&id));
        ids.push(id);
    }
    assert_eq!(host.0.borrow().len(), 3);
    let mut previous = None;
    for (restored, expected) in host.0.borrow_mut().drain(..).zip([text, text, ""]) {
        let (mut session, prefix) = restored.into_parts();
        assert_eq!(prefix, if expected.is_empty() { "" } else { "\u{feff}" });
        let content = session.document().content();
        let body: String = content
            .chunks(0..content.len_bytes())
            .expect("whole body")
            .collect();
        assert_eq!(format!("{prefix}{body}"), expected);
        assert_eq!(session.byte_limit(), Some(EDITABLE_LIMIT - prefix.len()));
        assert!(!session.document().can_undo());
        assert!(!session.document().can_redo());
        if let Some(old) = previous {
            assert_eq!(session.apply(old, Edit::Undo).err(), Some(Rejection::Stale));
        }
        previous = Some(session.snapshot());
    }
    assert_eq!(list(&mut history), rows);
}

#[test]
fn stale_versions_are_scoped_and_denial_precedes_lookup() {
    let host = Host::default();
    let rows = [(1, "same")];
    let id = list(&mut host.issue(&rows, true, true))[0].id;
    let mut other = host.issue(&rows, true, true);
    let mut restricted = host.issue(&rows, false, false);
    for request in [Request::Preview(id), Request::Restore(id)] {
        assert_eq!(invoke(&mut other, request), Err(HistoryFailure::Stale));
        assert_eq!(
            invoke(&mut restricted, request),
            Err(HistoryFailure::Denied)
        );
    }
    assert!(host.0.borrow().is_empty());
}

#[test]
fn revoke_and_reissue_hide_pending_successes_and_errors_without_installing() {
    let host = Host::default();
    let rows = [(1, "private")];
    let mut history = host.issue(&rows, true, true);
    let id = list(&mut history)[0].id;
    let other = list(&mut host.issue(&rows, true, true))[0].id;
    let start = |request| history.start(request).expect("initially authorized");
    let queued = start(Request::List);
    let pending = [
        start(Request::List).run(),
        start(Request::Preview(id)).run(),
        start(Request::Restore(id)).run(),
        start(Request::Restore(other)).run(),
    ];
    let wrong_grant = start(Request::Restore(id)).run();
    history.revoke();
    let mut fresh = host.grant(Arc::clone(&history.grant.archive), true, true);
    assert_eq!(list(&mut fresh)[0].id, id);
    assert!(matches!(queued.run().result, Err(HistoryFailure::Denied)));
    for delivery in pending {
        assert_eq!(history.finish(delivery), Err(HistoryFailure::Denied));
    }
    assert_eq!(fresh.finish(wrong_grant), Err(HistoryFailure::Denied));
    assert_eq!(
        invoke(&mut history, Request::List),
        Err(HistoryFailure::Denied)
    );
    assert!(host.0.borrow().is_empty());
}

#[test]
fn revocation_also_hides_a_storage_error() {
    let mut history = Host::default().issue(&[(1, "test")], true, true);
    std::fs::write(history.grant.archive.fixture_path(), b"broken").expect("damage fixture");
    let result = history.start(Request::List).expect("access").run();
    assert!(matches!(
        result.result,
        Err(HistoryFailure::Storage(ErrorKind::InvalidData))
    ));
    history.revoke();
    assert_eq!(history.finish(result), Err(HistoryFailure::Denied));
}
