//! In-process document and Files commands. No listener or external access is enabled.
pub mod files;
pub mod find;

use std::sync::Arc;

use pell_actions::{
    Edit, EditOutcome, OpenId, Rejection, Snapshot,
    command::{DocumentPort, DocumentText},
};
use pell_contracts::{Access, Command, DOCUMENT_READ, Definition, Document};

pub fn commands() -> &'static [Definition] {
    pell_contracts::COMMANDS
}

#[derive(Debug, Eq, PartialEq)]
pub enum Refusal {
    Denied,
    Rejected(Rejection),
}

/// The host retains this grant across requests. Editing includes reading.
pub struct Grant {
    open: OpenId,
    session: Snapshot,
    access: Option<Access>,
    identity: Arc<()>,
}

impl Grant {
    pub fn new(port: &dyn DocumentPort, access: Access) -> Option<Self> {
        if !matches!(access, Access::Read | Access::Edit) {
            return None;
        }
        Some(Self {
            open: port.open(),
            session: port.snapshot()?,
            access: Some(access),
            identity: Arc::new(()),
        })
    }

    pub fn revoke(&mut self) {
        self.access = None;
    }
}

/// Bind a fresh host port for the duration of a request.
pub struct Client<'a, P: DocumentPort + ?Sized = dyn DocumentPort + 'a> {
    grant: &'a Grant,
    port: &'a mut P,
}

impl<'a, P: DocumentPort + ?Sized> Client<'a, P> {
    pub fn new(grant: &'a Grant, port: &'a mut P) -> Self {
        Self { grant, port }
    }

    fn authorize(&self, command: Command<Document>) -> Result<(), Refusal> {
        let access = self.grant.access.ok_or(Refusal::Denied)?;
        if self.grant.open != self.port.open()
            || !command.definition().access.iter().all(|&required| {
                required == access || (access == Access::Edit && required == Access::Read)
            })
        {
            return Err(Refusal::Denied);
        }
        let current = self
            .port
            .snapshot()
            .ok_or(Refusal::Rejected(Rejection::Stale))?;
        if !self.grant.session.same_session(current) {
            return Err(Refusal::Denied);
        }
        Ok(())
    }

    pub fn read(&self) -> Result<DocumentText, Refusal> {
        self.authorize(DOCUMENT_READ)?;
        self.port.read().map_err(Refusal::Rejected)
    }

    pub fn invoke(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Refusal> {
        self.authorize(edit.command())?;
        self.port.edit(expected, edit).map_err(Refusal::Rejected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_actions::Session;

    struct Port {
        open: OpenId,
        session: Session,
        closed: bool,
    }

    impl Port {
        fn new(session: Session) -> Self {
            Self {
                open: OpenId::new(),
                session,
                closed: false,
            }
        }
    }

    impl DocumentPort for Port {
        fn open(&self) -> OpenId {
            self.open
        }
        fn snapshot(&self) -> Option<Snapshot> {
            (!self.closed).then(|| self.session.snapshot())
        }
        fn read(&self) -> Result<DocumentText, Rejection> {
            let snapshot = self.snapshot().expect("authorized read");
            let text = self.session.document().content();
            Ok(DocumentText {
                snapshot,
                text: text.chunks(0..text.len_bytes())?.collect(),
            })
        }
        fn edit(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection> {
            assert!(!self.closed);
            self.session.apply(expected, edit)
        }
    }

    fn assert_text(session: &Session, expected: &str) {
        let text = session.document().content();
        assert_eq!(text.len_bytes(), expected.len());
        assert!(
            text.chunks(0..expected.len())
                .expect("valid range")
                .flat_map(str::bytes)
                .eq(expected.bytes())
        );
    }

    #[test]
    fn cross_surface_undo_and_stale_refusal() {
        use pell_actions::Delta;

        let mut port = Port::new(Session::new("- [ ] Orø".into()));
        let grant = Grant::new(&port, Access::Edit).expect("granted");
        let original = port.session.snapshot();
        let edit = Edit::Replace {
            range: 3..4,
            value: "🌱",
        };
        let written = Client::new(&grant, &mut port)
            .invoke(original, edit)
            .expect("granted edit");
        assert_eq!(written.before(), original);
        assert_eq!(written.snapshot(), port.session.snapshot());
        assert_eq!(
            written.delta(),
            Some(&Delta {
                old: 3..4,
                new: 3..7
            })
        );
        assert_text(&port.session, "- [🌱] Orø");
        let restored = port
            .session
            .apply(written.snapshot(), Edit::Undo)
            .expect("local undo");
        assert_eq!(
            restored.delta(),
            Some(&Delta {
                old: 3..7,
                new: 3..4
            })
        );
        assert_text(&port.session, "- [ ] Orø");
        assert_eq!(
            port.session.apply(written.snapshot(), Edit::Undo),
            Err(Rejection::Stale)
        );
        let mut client = Client::new(&grant, &mut port);
        assert_eq!(
            client.invoke(original, Edit::Redo),
            Err(Refusal::Rejected(Rejection::Stale))
        );
        let replacement = || Edit::Replace {
            range: 3..4,
            value: " ",
        };
        assert_eq!(
            client.invoke(written.snapshot(), replacement()),
            Err(Refusal::Rejected(Rejection::Stale))
        );
        let unchanged = client
            .invoke(restored.snapshot(), replacement())
            .expect("identical");
        assert_eq!(unchanged.snapshot(), restored.snapshot());
        assert_eq!(unchanged.delta(), None);
        let redone = client
            .invoke(unchanged.snapshot(), Edit::Redo)
            .expect("redo");
        assert_eq!(redone.delta(), written.delta());
        let undone = client
            .invoke(redone.snapshot(), Edit::Undo)
            .expect("granted undo");
        assert_eq!(undone.delta(), restored.delta());
        let local = port
            .session
            .apply(undone.snapshot(), Edit::Redo)
            .expect("local redo");
        assert_eq!(local.delta(), written.delta());
        assert_text(&port.session, "- [🌱] Orø");
    }

    #[test]
    fn equal_revisions_do_not_redirect_input() {
        let a = Session::new("A".into());
        let mut port = Port::new(Session::new("B".into()));
        let grant = Grant::new(&port, Access::Edit).expect("granted");
        let target = a.snapshot();
        let original = port.session.snapshot();
        let replace = || Edit::Replace {
            range: 0..1,
            value: "x",
        };
        assert_eq!(port.session.apply(target, replace()), Err(Rejection::Stale));
        let mut client = Client::new(&grant, &mut port);
        for edit in [replace(), Edit::Undo, Edit::Redo] {
            assert_eq!(
                client.invoke(target, edit),
                Err(Refusal::Rejected(Rejection::Stale))
            );
        }
        assert_eq!(port.session.snapshot(), original);
        assert_text(&port.session, "B");
        assert!(!port.session.document().can_undo());
    }

    #[test]
    fn grant_refusals_preserve_text_and_history_with_and_without_a_limit() {
        let original = "ø";
        let replacement = "🌱\t\r\n";
        let bounded = Session::bounded(original.into(), replacement.len()).expect("bounded");
        for (session, over_limit_control) in [
            (Session::new(original.into()), Rejection::RawControl),
            (bounded, Rejection::TooLarge),
        ] {
            let mut port = Port::new(session);
            let grant = Grant::new(&port, Access::Edit).expect("granted");
            let initial = port.session.snapshot();
            let written = Client::new(&grant, &mut port)
                .invoke(
                    initial,
                    Edit::Replace {
                        range: 0..original.len(),
                        value: replacement,
                    },
                )
                .expect("allowed Unicode and whitespace");
            assert_text(&port.session, replacement);
            let undone = Client::new(&grant, &mut port)
                .invoke(written.snapshot(), Edit::Undo)
                .expect("undo granted edit");
            let target = undone.snapshot();
            for (snapshot, range, value, rejection) in [
                (initial, 1..2, "\0", Rejection::Stale),
                (target, 1..2, "\0", Rejection::InvalidRange),
                (target, 0..3, "\0", Rejection::InvalidRange),
                (target, 0..2, "\0", Rejection::RawControl),
                (target, 0..2, "a\u{85}b", Rejection::RawControl),
                (target, 0..2, "1234567\0", over_limit_control),
            ] {
                assert_eq!(
                    Client::new(&grant, &mut port).invoke(snapshot, Edit::Replace { range, value }),
                    Err(Refusal::Rejected(rejection))
                );
                assert_eq!(port.session.snapshot(), target);
                assert_text(&port.session, original);
                assert!(!port.session.document().can_undo());
                assert!(port.session.document().can_redo());
            }
            Client::new(&grant, &mut port)
                .invoke(target, Edit::Redo)
                .expect("redo after refusals");
            assert_text(&port.session, replacement);
            let current = port.session.snapshot();
            let result = Client::new(&grant, &mut port).invoke(
                current,
                Edit::Replace {
                    range: 0..replacement.len(),
                    value: "12345678",
                },
            );
            if port.session.byte_limit().is_some() {
                assert_eq!(result, Err(Refusal::Rejected(Rejection::TooLarge)));
                assert_eq!(port.session.snapshot(), current);
                assert_text(&port.session, replacement);
            } else {
                result.expect("valid text without a size budget");
                assert_text(&port.session, "12345678");
            }
        }
    }

    #[test]
    fn denial_precedes_staleness_and_never_redirects_a_grant() {
        let mut a = Port::new(Session::new("A".into()));
        let mut b = Port::new(Session::new("B".into()));
        let edit = || Edit::Replace {
            range: 0..1,
            value: "x",
        };
        for port in [&mut a, &mut b] {
            let session = &mut port.session;
            let written = session
                .apply(session.snapshot(), edit())
                .expect("seed edit");
            session
                .apply(written.snapshot(), Edit::Undo)
                .expect("seed redo");
            assert!(session.document().can_redo());
        }
        let original = a.session.snapshot();
        let other = b.session.snapshot();
        let mut grant = Grant::new(&a, Access::Edit).expect("granted");
        let read = Grant::new(&a, Access::Read).expect("granted");
        let mut reader = Client::new(&read, &mut a);
        assert_eq!(reader.read().expect("granted").text, "A");
        for snapshot in [other, original] {
            for request in [edit(), Edit::Undo, Edit::Redo] {
                assert_eq!(reader.invoke(snapshot, request), Err(Refusal::Denied));
            }
        }
        assert_eq!(a.session.snapshot(), original);
        assert!(a.session.document().can_redo());
        let open = a.open;
        a.open = OpenId::new();
        let mut client = Client::new(&grant, &mut a);
        assert_eq!(client.read(), Err(Refusal::Denied));
        assert_eq!(client.invoke(original, edit()), Err(Refusal::Denied));
        a.open = open;
        for id in [b.open, a.open] {
            b.open = id;
            let mut client = Client::new(&grant, &mut b);
            assert_eq!(client.read(), Err(Refusal::Denied));
            assert_eq!(client.invoke(other, edit()), Err(Refusal::Denied));
            assert_eq!(b.session.snapshot(), other);
            assert_text(&b.session, "B");
        }
        a.closed = true;
        assert!(Grant::new(&a, Access::Read).is_none());
        let mut client = Client::new(&grant, &mut a);
        assert_eq!(client.read(), Err(Refusal::Rejected(Rejection::Stale)));
        assert_eq!(
            client.invoke(original, edit()),
            Err(Refusal::Rejected(Rejection::Stale))
        );
        grant.revoke();
        for closed in [true, false] {
            a.closed = closed;
            let mut client = Client::new(&grant, &mut a);
            assert_eq!(client.read(), Err(Refusal::Denied));
            assert_eq!(client.invoke(other, edit()), Err(Refusal::Denied));
            assert_eq!(client.invoke(original, edit()), Err(Refusal::Denied));
        }
        assert_eq!(a.session.snapshot(), original);
        assert_text(&a.session, "A");
        assert!(!a.session.document().can_undo());
        assert!(a.session.document().can_redo());
        assert!(!b.session.document().can_undo());
        assert!(b.session.document().can_redo());
    }

    #[test]
    fn every_document_command_runs_and_discovery_ids_are_unique() {
        let mut port = Port::new(Session::new("a".into()));
        let grant = Grant::new(&port, Access::Edit).expect("granted");
        let mut client = Client::new(&grant, &mut port);
        let mut snapshot = client.read().expect("granted").snapshot;
        let mut ran = vec![pell_actions::DOCUMENT_READ];
        for (edit, expected) in [
            (
                Edit::Replace {
                    range: 0..1,
                    value: "b",
                },
                "b",
            ),
            (Edit::Undo, "a"),
            (Edit::Redo, "b"),
        ] {
            ran.push(edit.definition());
            snapshot = client.invoke(snapshot, edit).expect("granted").snapshot();
            assert_eq!(client.read().expect("granted").text, expected);
        }
        assert_eq!(&commands()[..ran.len()], ran);
        let ids: std::collections::HashSet<_> = commands().iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), commands().len());
    }

    #[test]
    fn discovery_preserves_order_rights_and_purposes() {
        let expected: &[(&str, &[Access], &str)] = &[
            (
                "document.read",
                &[Access::Read],
                "Read committed text and its snapshot.",
            ),
            (
                "document.replace",
                &[Access::Edit],
                "Replace a UTF-8 byte range in the document.",
            ),
            (
                "document.undo",
                &[Access::Edit],
                "Undo the last document edit.",
            ),
            (
                "document.redo",
                &[Access::Edit],
                "Redo the last undone document edit.",
            ),
            (
                "find.search",
                &[Access::Read],
                "Find literal text in Source or the displayed table cells.",
            ),
            (
                "find.step",
                &[Access::Read],
                "Return the next or previous match without changing the selection.",
            ),
            (
                "files.list",
                &[Access::Open],
                "List displayed rows at the granted folder location.",
            ),
            (
                "files.open_listed",
                &[Access::Open],
                "Open a displayed file or return its existing tab.",
            ),
            (
                "files.collapse_all",
                &[Access::View],
                "Collapse all expanded folders in the current visit.",
            ),
            (
                "files.refresh",
                &[Access::Open, Access::View],
                "Refresh the folder listings in the current visit.",
            ),
            (
                "files.full",
                &[Access::View],
                "Expand the Files sidebar across the window.",
            ),
            (
                "files.restore",
                &[Access::View],
                "Restore the Files sidebar to the dock or sheet that fits the window.",
            ),
        ];
        assert_eq!(commands().len(), expected.len());
        for (command, &(id, access, purpose)) in commands().iter().zip(expected) {
            assert_eq!(command.id, id);
            assert_eq!(command.access, access, "{id}");
            assert_eq!(command.purpose, purpose, "{id}");
        }
    }
}
