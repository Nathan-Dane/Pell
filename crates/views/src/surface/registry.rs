use super::{Display, DisplayReason};
use pell_format_core::Format;
use std::path::Path;

pub static PLAIN_TEXT: Format = Format {
    id: "txt",
    extensions: &["txt"],
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Builtin {
    Plain(&'static Format),
    Delimited(&'static pell_format_tabular::Delimited),
    #[cfg(test)]
    Binary(&'static super::tests::TestBinary),
}

impl Builtin {
    pub fn format(self) -> &'static Format {
        match self {
            Self::Plain(format) => format,
            Self::Delimited(defaults) => &defaults.format,
            #[cfg(test)]
            Self::Binary(binary) => &binary.format,
        }
    }

    pub(crate) fn extension_label(self) -> Option<&'static str> {
        (self.format() != &PLAIN_TEXT).then_some(self.format().id)
    }
}

/// Match only a unique final extension, without decoding the filename.
pub fn resolve(path: &Path, formats: &[Builtin]) -> Option<Builtin> {
    let extension = path.extension();
    let mut matches = formats
        .iter()
        .copied()
        .filter(|entry| entry.format().matches(extension));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shown {
    pub display: Display,
    pub recognized: Option<Builtin>,
    pub reason: Option<DisplayReason>,
    pub offered: &'static [Display],
}

impl Shown {
    pub(crate) fn text(recognized: Option<Builtin>) -> Self {
        Self {
            display: Display::Text,
            reason: None,
            recognized,
            offered: &[Display::Text],
        }
    }

    pub(crate) const BYTES: Self = Self {
        display: Display::Bytes,
        reason: Some(DisplayReason::UnsafeBytes),
        recognized: None,
        offered: &[Display::Bytes],
    };
}

#[test]
fn only_a_unique_final_extension_resolves() {
    static OTHER: Format = Format {
        id: "other",
        extensions: &["TXT"],
    };
    let plain = Builtin::Plain(&PLAIN_TEXT);
    assert_eq!(resolve(Path::new("notes.old.TxT"), &[plain]), Some(plain));
    for name in ["notes", ".txt", "notes.", "notes.txt.unknown"] {
        assert_eq!(resolve(Path::new(name), &[plain]), None, "{name}");
    }
    let mut entries = [plain, Builtin::Plain(&OTHER)];
    assert_eq!(resolve(Path::new("notes.txt"), &entries), None);
    entries.reverse();
    assert_eq!(resolve(Path::new("notes.txt"), &entries), None);
}
