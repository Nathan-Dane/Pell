//! Shared format identity and detection hints.

use std::ffi::OsStr;

/// A hint for choosing an interpretation. An extension alone cannot validate content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
}

/// Only a unique candidate can suggest a format. Never decode the path.
pub fn extension_hint(extension: Option<&OsStr>, candidates: &[Format]) -> Option<Format> {
    let extension = extension.filter(|ext| !ext.is_empty())?;
    let mut matches = candidates.iter().filter(|format| {
        format
            .extensions
            .iter()
            .any(|ext| extension.eq_ignore_ascii_case(OsStr::new(ext)))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(*first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_a_unique_final_extension_is_a_hint() {
        let a = Format {
            id: "a",
            extensions: &["csv", "other"],
        };
        let b = Format {
            id: "b",
            extensions: &["CSV"],
        };
        let ext = Path::new("table.backup.CsV").extension();
        assert_eq!(extension_hint(ext, &[a]), Some(a));
        assert_eq!(extension_hint(ext, &[a, b]), None);
        assert_eq!(extension_hint(ext, &[b, a]), None);
        for name in ["table", ".csv", "table.", "table.csv.unknown"] {
            assert_eq!(extension_hint(Path::new(name).extension(), &[a]), None);
        }
    }
}
