//! Stable command identities and the authority a host must check.
use crate::{Edit, EditOutcome, OpenId, Rejection, Snapshot};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    Read,
    View,
    Edit,
    Open,
    Save,
    Drafts,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Definition {
    pub id: &'static str,
    /// All listed permissions are required.
    pub access: &'static [Access],
    pub purpose: &'static str,
}

/// Committed UTF-8 text without the file prefix or any composition.
#[derive(Debug, Eq, PartialEq)]
pub struct DocumentText {
    pub snapshot: Snapshot,
    pub text: String,
}

/// A short-lived binding to one open item. No selection or focus authority.
pub trait DocumentPort {
    fn open(&self) -> OpenId;
    fn snapshot(&self) -> Option<Snapshot>;
    fn read(&self) -> Result<DocumentText, Rejection>;
    fn edit(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection>;
}
