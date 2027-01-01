//! An Open grant covers one visit to a folder, never a document or its text.
use pell_actions::command::{FilesPort, ListedOpen, ListedPage, OpenFailure, OpenRequest};
use pell_contracts::{
    Access, COLLAPSE_ALL, Command, FILES_LIST, OPEN_LISTED, Visit, files::CollapseSummary,
};
use std::sync::Arc;

#[derive(Debug, Eq, PartialEq)]
pub enum Refusal {
    Denied,
    Rejected(OpenFailure),
}

pub struct Grant {
    visit: Option<u32>,
    identity: Arc<()>,
}

impl Grant {
    pub fn new(port: &impl FilesPort) -> Option<Self> {
        Some(Self {
            visit: Some(port.visit()?),
            identity: Arc::new(()),
        })
    }

    pub fn revoke(&mut self) {
        self.visit = None;
    }
}

/// A request can be polled only through the grant that started it.
pub struct Request {
    owner: Arc<()>,
    open: OpenRequest,
}

impl Request {
    pub fn id(&self) -> u64 {
        self.open.id
    }
}

pub type Page<P> = ListedPage<<P as FilesPort>::Target, <P as FilesPort>::FolderState>;

pub struct Client<'a, P> {
    grant: &'a Grant,
    port: P,
}

impl<'a, P: FilesPort> Client<'a, P> {
    pub fn new(grant: &'a Grant, port: P) -> Self {
        Self { grant, port }
    }

    fn authorize(&self, command: Command<Visit>) -> Result<(), Refusal> {
        let visit = self.grant.visit.ok_or(Refusal::Denied)?;
        if command.definition().access != [Access::Open] || self.port.visit() != Some(visit) {
            return Err(Refusal::Denied);
        }
        Ok(())
    }

    /// Scan up to 128 positions. Follow next_offset even if no live rows remain.
    pub fn list(&self, offset: usize) -> Result<Page<P>, Refusal> {
        self.authorize(FILES_LIST)?;
        Ok(self.port.list(offset..offset.saturating_add(128)))
    }

    pub fn open_listed(&mut self, target: P::Target) -> Result<Request, Refusal> {
        self.authorize(OPEN_LISTED)?;
        Ok(Request {
            owner: Arc::clone(&self.grant.identity),
            open: self.port.start(target).map_err(Refusal::Rejected)?,
        })
    }

    /// Discoverable, but an Open grant cannot operate the host's folder view.
    pub fn collapse_all(&self) -> Result<CollapseSummary, Refusal> {
        self.authorize(COLLAPSE_ALL)?;
        // Even a misclassified entry must fail closed. FilesPort has no
        // mounted occurrence and cannot mint or consume the host's lease.
        Err(Refusal::Denied)
    }

    /// None means the worker or an ownership recheck is still pending.
    pub fn outcome(&self, request: &Request) -> Result<Option<ListedOpen>, Refusal> {
        self.authorize(OPEN_LISTED)?;
        if !Arc::ptr_eq(&self.grant.identity, &request.owner) {
            return Err(Refusal::Denied);
        }
        request.open.outcome().map_err(Refusal::Rejected)
    }
}

#[test]
fn collapse_is_denied_before_the_first_target_query() {
    struct Unavailable;
    impl FilesPort for Unavailable {
        type Target = ();
        type FolderState = ();
        fn visit(&self) -> Option<u32> {
            panic!("must not inspect the visit")
        }
        fn list(&self, _: std::ops::Range<usize>) -> ListedPage<(), ()> {
            panic!("must not read the listing")
        }
        fn start(&mut self, _: ()) -> Result<OpenRequest, OpenFailure> {
            panic!("must not open anything")
        }
    }

    let grant = Grant {
        visit: Some(1),
        identity: Arc::new(()),
    };
    assert_eq!(
        Client::new(&grant, Unavailable).collapse_all(),
        Err(Refusal::Denied)
    );
}
