//! Portable display identity, independent of input focus and document history.

mod registry;
pub mod table;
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
pub use open::{ContentReasons, Raw};
pub(crate) use open::{first, settle};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayReason {
    UnsafeBytes,
    Ambiguous,
    Weak(pell_format_tabular::Weakness),
}

mod bytes;
pub(crate) use bytes::rows;
pub use bytes::{ByteRow, ByteRun};

use pell_actions::{OpenId, Snapshot, files::FileGeneration};

/// Stable across page turns. A custom reader has no held file, so its
/// initial inspection ticket identifies the stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentKey {
    Session(Snapshot),
    File(FileGeneration),
    Custom(u64),
}

/// Compare the entire key against the live pane before using a frame or hit.
/// A match confers no authority to edit or save.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceKey {
    pub open: OpenId,
    pub content: ContentKey,
    pub display: Display,
    pub(crate) settings: u64,
    // Existing editor binding or inspection page ticket, even on a return.
    pub(crate) generation: u64,
}
