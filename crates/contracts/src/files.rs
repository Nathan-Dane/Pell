//! Results of a checked folder view operation. No document or path authority.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CollapseSummary {
    /// False still means the command ran and retired outstanding walks.
    pub changed: bool,
    /// Stable row key after applying the displayed filter, never a row index.
    pub focused: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Denied,
    Stale,
    Busy,
}
