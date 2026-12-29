//! An Open grant covers one visit to a folder, never a document or its text.
use pell_actions::command::{
    Access, Definition, FILES_LIST, FilesPort, ListedOpen, ListedRow, OPEN_LISTED, OpenFailure,
    OpenRequest,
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

pub type Rows<P> = Vec<ListedRow<<P as FilesPort>::Target, <P as FilesPort>::FolderState>>;

pub struct Client<'a, P> {
    grant: &'a Grant,
    port: P,
}

impl<'a, P: FilesPort> Client<'a, P> {
    pub fn new(grant: &'a Grant, port: P) -> Self {
        Self { grant, port }
    }

    fn authorize(&self, command: Definition) -> Result<(), Refusal> {
        let visit = self.grant.visit.ok_or(Refusal::Denied)?;
        if command.access != [Access::Open] || self.port.visit() != Some(visit) {
            return Err(Refusal::Denied);
        }
        Ok(())
    }

    /// Return at most 128 displayed rows, starting at the given offset.
    pub fn list(&self, offset: usize) -> Result<Rows<P>, Refusal> {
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

    /// None means the worker or an ownership recheck is still pending.
    pub fn outcome(&self, request: &Request) -> Result<Option<ListedOpen>, Refusal> {
        self.authorize(OPEN_LISTED)?;
        if !Arc::ptr_eq(&self.grant.identity, &request.owner) {
            return Err(Refusal::Denied);
        }
        request.open.outcome().map_err(Refusal::Rejected)
    }
}
