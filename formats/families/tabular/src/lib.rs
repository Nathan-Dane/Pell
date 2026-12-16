//! Shared delimited table semantics.

/// Initial interpretation before inspecting the file or applying preferences.
pub struct Delimited {
    pub format: pell_format_core::Format,
    pub delimiter: u8,
}
