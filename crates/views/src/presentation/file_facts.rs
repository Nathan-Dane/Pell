//! Facts for File details. Build them only while the details are open.
//! Reported values come from committed text or the inspected page alone.
use super::{Model, Presenter, en::facts as labels};
use crate::surface::Builtin;
use pell_actions::EDITABLE_LIMIT;

pub(super) fn format(recognized: Option<Builtin>) -> String {
    match recognized {
        Some(entry) => labels::text_format(entry.extension_label()),
        None => labels::UNKNOWN_TYPE.into(),
    }
}

/// One labelled line, in display order.
pub struct FileFact {
    pub id: &'static str,
    pub label: &'static str,
    pub value: String,
}

pub type FileFacts = [FileFact; 5];

pub(super) fn facts(
    format: String,
    encoding: &'static str,
    size: String,
    writing: impl Into<String>,
) -> FileFacts {
    let limit = labels::limit(EDITABLE_LIMIT as u64);
    [
        ("file-format", labels::FORMAT, format),
        ("file-encoding", labels::ENCODING, encoding.into()),
        ("file-size", labels::SIZE, size),
        ("file-limit", labels::LIMIT, limit),
        ("file-writing", labels::WRITING, writing.into()),
    ]
    .map(|(id, label, value)| FileFact { id, label, value })
}

pub(super) fn utf8(bom: bool) -> &'static str {
    if bom { labels::UTF8_BOM } else { labels::UTF8 }
}

impl Presenter {
    /// The size comes from the text tree. At most the first scalar is read.
    pub fn file_facts(&self) -> Option<FileFacts> {
        self.source_facts(true)
    }

    pub(super) fn source_facts(&self, file_details: bool) -> Option<FileFacts> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        if !e.session.source_only() {
            return None;
        }
        let content = e.session.actions.document().content();
        let body = content.len_bytes();
        let prefix = e.session.prefix();
        // Text typed or pasted at the start of a new note can supply the mark.
        let bom = !prefix.is_empty()
            || content
                .chunks(0..body)
                .expect("full document range")
                .find_map(|chunk| chunk.chars().next())
                == Some('\u{feff}');
        let saved = e.session.saved.as_deref();
        Some(facts(
            match saved {
                Some(saved) if file_details => format(saved.recognized),
                _ => labels::text_format(saved.and_then(|s| s.recognized?.extension_label())),
            },
            utf8(bom),
            labels::size((prefix.len() + body) as u64, e.modified()),
            if self.can_save() {
                labels::CHECKED_SAVE
            } else {
                labels::SAVE_AS
            },
        ))
    }
}
