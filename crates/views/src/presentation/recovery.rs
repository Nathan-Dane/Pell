use super::{Model, Presenter};
use pell_actions::draft::{Keeper, Protection, Unprotected};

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
}
