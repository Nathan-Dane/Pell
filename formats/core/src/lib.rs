//! Shared format identity and detection hints.

use std::ffi::OsStr;

/// A hint for choosing an interpretation. An extension alone cannot validate content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
}

impl Format {
    /// Compare a path's final extension without decoding it. Several formats can match.
    pub fn matches(&self, extension: Option<&OsStr>) -> bool {
        extension.is_some_and(|extension| {
            !extension.is_empty()
                && self
                    .extensions
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
        })
    }
}

#[test]
fn every_alias_matches_in_any_ascii_case() {
    let format = Format {
        id: "sample",
        extensions: &["one", "Two"],
    };
    for (extension, expected) in [
        (Some("ONE"), true),
        (Some("tWo"), true),
        (Some("sample"), false),
        (Some(".one"), false),
        (Some(""), false),
        (None, false),
    ] {
        assert_eq!(format.matches(extension.map(OsStr::new)), expected);
    }
    let blank = Format {
        id: "blank",
        extensions: &[""],
    };
    assert!(!blank.matches(Some(OsStr::new(""))));
}
