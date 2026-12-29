//! What a file's name says about its contents. This only chooses an icon. It
//! never decides how a file opens or saves, and nothing here reads the file.
use crate::icon::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileType {
    /// Text, and any name without an extension, such as README or a new note.
    Text,
    Table,
    Data,
    Log,
    Config,
    Code,
    /// An extension Pell does not know.
    Other,
}

impl FileType {
    pub const ALL: [Self; 7] = [
        Self::Text,
        Self::Table,
        Self::Data,
        Self::Log,
        Self::Config,
        Self::Code,
        Self::Other,
    ];

    /// The type a name suggests, by its last extension. A leading dot hides a
    /// file and starts no extension. The name may be in its readable form.
    pub fn of(name: &str) -> Self {
        let extension = match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => extension,
            _ => return Self::Text,
        };
        Self::ALL
            .into_iter()
            .find(|kind| {
                let mut known = kind.extensions().iter();
                known.any(|known| extension.eq_ignore_ascii_case(known))
            })
            .unwrap_or(Self::Other)
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Text => &["md", "markdown", "txt", "text"],
            Self::Table => &["csv", "tsv"],
            Self::Data => &["json"],
            Self::Log => &["log"],
            Self::Config => &["toml"],
            Self::Code => &["js"],
            Self::Other => &[],
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Text => Icon::File,
            Self::Table => Icon::Table,
            Self::Data => Icon::Data,
            Self::Log => Icon::Log,
            Self::Config => Icon::Config,
            Self::Code => Icon::Code,
            Self::Other => Icon::FileOther,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_extension_picks_the_type_in_any_case() {
        for (name, expected) in [
            ("Lake Sils.md", FileType::Text),
            ("Notes.TXT", FileType::Text),
            ("Stops.CSV", FileType::Table),
            ("Stops.tsv", FileType::Table),
            ("Route.json", FileType::Data),
            ("Transit.log", FileType::Log),
            ("Travel.toml", FileType::Config),
            ("Trail.js", FileType::Code),
            ("archive.csv.md", FileType::Text),
            ("notes.json.bak", FileType::Other),
            ("Photo.heic", FileType::Other),
            (".settings.toml", FileType::Config),
        ] {
            assert_eq!(FileType::of(name), expected, "{name}");
        }
    }

    #[test]
    fn a_name_without_an_extension_is_a_plain_file() {
        for name in [
            "README",
            "LICENSE",
            "json",
            "",
            ".gitignore",
            ".csv",
            "end.",
        ] {
            assert_eq!(FileType::of(name).icon(), Icon::File, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_readable_form_of_a_native_name_keeps_its_type() {
        use crate::presentation::CloseRequest;
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let label = |bytes| CloseRequest::native_label(OsStr::from_bytes(bytes));
        assert_eq!(FileType::of(&label(b"stops\xff.csv")), FileType::Table);
        assert_eq!(FileType::of(&label(b"stops.cs\xff")), FileType::Other);
    }

    #[test]
    fn no_extension_belongs_to_two_types_and_each_type_has_its_icon() {
        let mut known = Vec::new();
        let mut icons = Vec::new();
        for kind in FileType::ALL {
            for extension in kind.extensions() {
                assert_eq!(FileType::of(&format!("a.{extension}")), kind);
                assert!(!known.contains(extension), "{extension}");
                known.push(*extension);
            }
            assert!(!icons.contains(&kind.icon()), "{kind:?}");
            icons.push(kind.icon());
        }
    }
}
