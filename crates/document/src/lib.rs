//! Source bytes, revisions and shared undo groups.

/// Identity of a snapshot within one document session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Revision(pub u64);
