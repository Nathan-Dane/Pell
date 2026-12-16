//! The shared mutation path. Callers must authorize access before dispatch.
pub use pell_document::{Document, Rejection, Revision};
use std::ops::Range;

#[derive(Debug)]
pub enum Edit<'a> {
    Replace { range: Range<usize>, value: &'a str },
    Undo,
    Redo,
}

pub fn apply(
    document: &mut Document,
    expected: Revision,
    edit: Edit<'_>,
) -> Result<Revision, Rejection> {
    match edit {
        Edit::Replace { range, value } => document.replace(expected, range, value),
        Edit::Undo => document.undo(expected),
        Edit::Redo => document.redo(expected),
    }
}
