//! Portable display identity, independent of input focus and document history.

mod registry;
pub use registry::{Builtin, PLAIN_TEXT, Shown, resolve};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Display {
    Text,
    Table,
    Bytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ViewState {
    pub active: Display,
}

mod open;
pub(crate) use open::first;
pub use open::{ContentReasons, Raw};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayReason {
    UnsafeBytes,
    Ambiguous,
}
