//! A Save As captures one committed revision without granting overwrite rights.
use super::{CloseRequest, Inspection, Model, NoteIdentity, Presenter, Snapshot, en};
pub use crate::en::file as labels;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Files {
    pub inspect: fn(PathBuf) -> Inspection,
    pub save_new: fn(&Path, &str) -> std::io::Result<()>,
}

pub(super) struct Saved {
    pub path: PathBuf,
    pub body: String,
}

pub struct Draft {
    snapshot: Snapshot,
    decision: Option<CloseRequest>,
    bytes: String,
}

impl Draft {
    pub fn text(&self) -> &str {
        &self.bytes
    }
}

impl Presenter {
    pub fn draft(&self) -> Option<Draft> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        if !e.source_only() || e.composition.is_some() {
            return None;
        }
        Some(Draft {
            snapshot: e.session.snapshot(),
            decision: e.close,
            bytes: format!("{}{}", e.prefix(), e.text()),
        })
    }

    /// A delayed write must never clear newer changes or authorize a different close.
    #[must_use]
    pub fn saved(&mut self, draft: Draft, path: PathBuf) -> bool {
        let Model::Editor(e) = &mut self.0 else {
            return false;
        };
        if draft.snapshot != e.session.snapshot()
            || draft.decision != e.close
            || e.composition.is_some()
        {
            return false;
        }
        e.saved = Some(Saved {
            path,
            body: e.text(),
        });
        e.message = None;
        e.close = None;
        true
    }

    pub fn destination(&self) -> Option<&Path> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        e.saved.as_ref().map(|s| s.path.as_path())
    }

    pub fn file_identity(&self) -> Option<NoteIdentity> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        if !e.source_only() {
            return None;
        }
        let modified = e.text() != e.baseline();
        let name = self
            .destination()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                if e.is_untitled() {
                    en::UNTITLED_NAME
                } else {
                    en::COPY_NAME
                }
                .to_owned()
            });
        let title = en::file_title(&name, modified);
        Some(NoteIdentity {
            name,
            title,
            modified,
        })
    }
}
