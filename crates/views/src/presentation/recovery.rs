use super::{Model, Presenter};
use pell_actions::{
    OpenId, Rejection,
    draft::{Keeper, Protection, SecureRequest, Secured, Unprotected},
};

impl Presenter {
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
    ) -> Option<Result<Protection, Unprotected>> {
        if !self.supports_files() {
            return None;
        }
        let Model::Editor(editor) = &mut self.0 else {
            return None;
        };
        if let Some(status) = editor.session.actions.refresh_protection() {
            return Some(Ok(status));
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
