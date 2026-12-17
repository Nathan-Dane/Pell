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
        if !e.session.source_only()
            || e.pane.composition.is_some()
            || e.close
                .is_some_and(|request| request.snapshot != e.session.actions.snapshot())
        {
            return None;
        }
        Some(Draft {
            snapshot: e.session.actions.snapshot(),
            decision: e.close,
            bytes: format!("{}{}", e.session.prefix(), e.session.text()),
        })
    }

    /// Recheck both before starting I/O and before acknowledging a write.
    pub fn accepts_draft(&self, draft: &Draft) -> bool {
        let Model::Editor(e) = &self.0 else {
            return false;
        };
        draft.snapshot == e.session.actions.snapshot()
            && draft.decision == e.close
            && draft
                .decision
                .is_none_or(|request| request.snapshot == draft.snapshot)
            && e.pane.composition.is_none()
    }

    /// A delayed write must never clear newer changes or authorize a different close.
    #[must_use]
    pub fn saved(&mut self, draft: Draft, path: PathBuf) -> bool {
        if !self.accepts_draft(&draft) {
            return false;
        }
        let Model::Editor(e) = &mut self.0 else {
            return false;
        };
        e.session.saved = Some(Saved {
            path,
            body: e.session.text(),
        });
        e.pane.message = None;
        e.close = None;
        true
    }

    pub fn destination(&self) -> Option<&Path> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        e.session.saved.as_ref().map(|s| s.path.as_path())
    }

    pub fn file_identity(&self) -> Option<NoteIdentity> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        if !e.session.source_only() {
            return None;
        }
        let modified = e.session.modified();
        let name = self
            .destination()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                if e.session.is_untitled() {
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

/// Stage a replacement completely before requesting permission to leave the
/// current document. Large or undecodable input stays in read-only inspection.
pub enum Opened {
    Editable(Presenter),
    ReadOnly(Inspection),
}

impl Files {
    /// Run off the input thread. A failed read has no replacement to offer.
    pub fn open(self, path: PathBuf) -> Option<Opened> {
        let mut i = (self.inspect)(path.clone());
        let read = i.take_read()?;
        if !i.deliver(read.execute()) || !i.loaded() {
            return None;
        }
        let Some((control, _)) = i.present().edit_copy else {
            return Some(Opened::ReadOnly(i));
        };
        let mut p = i.promote(control.activation?)?;
        let draft = p.draft()?;
        p.saved(draft, path).then_some(Opened::Editable(p))
    }
}
