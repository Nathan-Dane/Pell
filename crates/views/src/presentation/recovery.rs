use super::{Model, Presenter};
use pell_actions::{
    OpenId, Rejection,
    draft::{Keeper, Protection, SecureRequest, Secured, Unprotected},
};

pub(crate) type Removal = std::sync::mpsc::Receiver<std::io::Result<()>>;

fn has_copy(status: Protection) -> bool {
    status.draft.is_some() || status.pending || status.owed
}

impl Presenter {
    fn at_rest(&self) -> bool {
        !self.needs_confirmation() && !self.original_conflict()
    }

    pub(crate) fn retire_closed(
        &mut self,
        snapshot: pell_actions::Snapshot,
        discard: bool,
    ) -> Option<Result<Removal, Rejection>> {
        if !discard && !self.at_rest() {
            return None;
        }
        let session = self.draft_session()?;
        has_copy(session.refresh_protection()?).then(|| session.retire_draft(snapshot))
    }

    pub(crate) fn attach_draft(
        &mut self,
        keeper: &Keeper,
        label: Option<&str>,
    ) -> Result<(), Unprotected> {
        let Some(identity) = self.file_identity() else {
            return Ok(());
        };
        let Model::Editor(editor) = &mut self.0 else {
            return Ok(());
        };
        let prefix = editor.session.prefix();
        keeper.protect(
            &mut editor.session.actions,
            prefix,
            label.unwrap_or(&identity.name),
            identity.modified,
        )
    }

    pub(crate) fn refresh_draft(
        &mut self,
        keeper: &Keeper,
        label: Option<&str>,
        may_retire: bool,
        renamed: bool,
    ) -> Option<Result<Protection, Unprotected>> {
        if !self.supports_files() {
            return None;
        }
        if let Some(status) = self.draft_session()?.refresh_protection() {
            if has_copy(status) {
                if !may_retire || !self.at_rest() {
                    return Some(Ok(status));
                }
                let session = self.draft_session()?;
                if session.retire_draft(session.snapshot()).is_err() {
                    return Some(Ok(status));
                }
            } else if renamed {
                self.draft_session()?.keep_draft();
            } else {
                return Some(Ok(status));
            }
        }
        // Admission can race a full keeper mailbox. Re-evaluate the current
        // text on attachment, including edits made while waiting for space.
        if let Err(reason) = self.attach_draft(keeper, label) {
            return Some(Err(reason));
        }
        let Model::Editor(editor) = &mut self.0 else {
            return None;
        };
        editor.session.actions.refresh_protection().map(Ok)
    }

    // Unlike refresh_draft, this cannot attach a missing capture.
    #[cfg(feature = "test-support")]
    pub(crate) fn has_draft_capture(&mut self) -> bool {
        self.draft_session()
            .and_then(pell_actions::Session::refresh_protection)
            .is_some()
    }

    fn draft_session(&mut self) -> Option<&mut pell_actions::Session> {
        let Model::Editor(e) = &mut self.0 else {
            return None;
        };
        Some(&mut e.session.actions)
    }

    pub(crate) fn secure_copy(
        &mut self,
        attempt: u64,
        id: OpenId,
    ) -> Result<SecureRequest, Rejection> {
        let session = self.draft_session().ok_or(Rejection::Stale)?;
        session.secure(attempt, id, session.snapshot())
    }

    pub(crate) fn secured_copy(
        &mut self,
        request: SecureRequest,
    ) -> Result<Option<Secured>, Rejection> {
        self.draft_session()
            .ok_or(Rejection::Stale)?
            .secured(request)
    }

    pub(crate) fn cancel_copy(&mut self, request: SecureRequest) {
        if let Some(session) = self.draft_session() {
            session.cancel_secure(request)
        }
    }

    pub(crate) fn still_secured(&mut self, attempt: u64, id: OpenId, copy: Secured) -> bool {
        self.draft_session()
            .is_some_and(|s| s.still_secured(attempt, id, copy))
    }

    pub(crate) fn original_conflict(&self) -> bool {
        self.original_unavailable()
            || matches!(&self.0, Model::Editor(e)
            if e.session.disk_notice.is_some() || e.session.disk_conflict.is_some())
    }

    /// An ordinary comparison can change this without invalidating Discard.
    pub(crate) fn recovery_candidate(&self) -> bool {
        matches!(&self.0, Model::Editor(e)
            if e.pane.composition.is_none()
            && !self.close_copy_only()
            && e.session.save_refusal.as_ref().is_some_and(|s| !s.entries.is_empty()))
            && !self.original_conflict()
    }
}
