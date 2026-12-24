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
