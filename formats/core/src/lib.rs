//! Shared format identity and detection hints.

/// A hint for choosing an interpretation. An extension alone cannot validate content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
}
