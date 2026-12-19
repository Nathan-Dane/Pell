//! A Save As captures one committed revision without granting overwrite rights.
use super::{CloseRequest, Inspection, Model, NoteIdentity, Presenter, Snapshot, en};
pub use crate::en::file as labels;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy)]
pub struct Files {
    pub inspect: fn(PathBuf) -> Inspection,
    pub save_new: fn(&Path, &str) -> std::io::Result<()>,
}

pub struct FileDetails<'a> {
    pub identity: NoteIdentity,
    destination: Option<&'a Path>,
    read_only: bool,
}

impl FileDetails<'_> {
    /// The containing directory's final component for compact file identity.
    pub fn origin(&self) -> Option<String> {
        let directory = self.destination?.parent()?.file_name()?;
        Some(CloseRequest::native_label(directory))
    }

    pub fn state(&self) -> &'static str {
        if self.read_only {
            en::READ_ONLY
        } else if self.identity.modified {
            labels::UNSAVED_EDITS
        } else if self.destination.is_none() {
            labels::DRAFT
        } else {
            labels::CLEAN
        }
    }

    pub fn destination_label(&self) -> String {
        self.destination.map_or_else(
            || labels::NO_DESTINATION.into(),
            |path| CloseRequest::native_label(path.as_os_str()),
        )
    }

    pub fn location_label(&self) -> &'static str {
        if self.read_only {
            labels::SOURCE_PATH
        } else {
            labels::DESTINATION
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub(super) fn inspection(path: &'_ Path) -> FileDetails<'_> {
        let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
        FileDetails {
            identity: NoteIdentity {
                title: en::inspection_title(&name),
                name,
                modified: false,
            },
            destination: Some(path),
            read_only: true,
        }
    }
}

pub(super) struct Saved {
    pub path: PathBuf,
    pub body: String,
    sequence: Option<CreateSequence>,
}

/// Window-local picker IDs restart when a presenter moves to a new host.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CreateSequence(u64);

impl CreateSequence {
    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(
            NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("create sequence exhausted"),
        )
    }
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
    pub(crate) fn new_intent(&self) -> Option<super::Intent> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        Some(super::Intent(super::Action::New(e.view_target())))
    }

    pub(crate) fn supports_files(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.session.source_only())
    }

    pub(crate) fn can_capture_draft(&self) -> bool {
        matches!(&self.0, Model::Editor(e) if e.session.source_only()
            && e.pane.composition.is_none()
            && e.close.is_none_or(|request| request.snapshot == e.session.actions.snapshot()))
    }

    pub fn draft(&self) -> Option<Draft> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        if !self.can_capture_draft() {
            return None;
        }
        Some(Draft {
            snapshot: e.session.actions.snapshot(),
            decision: e.close,
            bytes: format!("{}{}", e.session.prefix(), e.session.text()),
        })
    }

    pub(crate) fn owns_draft(&self, draft: &Draft) -> bool {
        matches!(&self.0, Model::Editor(e)
            if draft.snapshot.same_session(e.session.actions.snapshot()))
    }

    /// Recheck before starting I/O and before resuming a continuation.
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

    fn initialize_opened_baseline(&mut self, path: PathBuf) {
        let Model::Editor(e) = &mut self.0 else {
            unreachable!("inspection promotion creates an editor");
        };
        e.session.saved = Some(Saved {
            path,
            body: e.session.text(),
            sequence: None,
        });
    }

    pub(crate) fn record_create(
        &mut self,
        draft: Draft,
        path: PathBuf,
        sequence: CreateSequence,
        complete_decision: bool,
    ) -> bool {
        if !self.owns_draft(&draft) {
            return false;
        }
        let exact = self.accepts_draft(&draft);
        let Model::Editor(e) = &mut self.0 else {
            return false;
        };
        if e.session
            .saved
            .as_ref()
            .and_then(|s| s.sequence)
            .is_some_and(|recorded| recorded >= sequence)
        {
            return false;
        }
        let mut body = draft.bytes;
        body.drain(..e.session.prefix().len());
        e.session.saved = Some(Saved {
            path,
            body,
            sequence: Some(sequence),
        });
        if exact {
            e.pane.message = None;
            if complete_decision {
                e.close = None;
            }
        }
        true
    }

    pub fn destination(&self) -> Option<&Path> {
        let Model::Editor(e) = &self.0 else {
            return None;
        };
        e.session.saved.as_ref().map(|s| s.path.as_path())
    }

    pub fn file_details(&self) -> Option<FileDetails<'_>> {
        Some(FileDetails {
            identity: self.file_identity()?,
            destination: self.destination(),
            read_only: false,
        })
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
            .map(CloseRequest::native_label)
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
            return Some(Opened::ReadOnly(i.with_path(path)));
        };
        let mut p = i.promote(control.activation?)?;
        p.initialize_opened_baseline(path);
        Some(Opened::Editable(p))
    }
}
