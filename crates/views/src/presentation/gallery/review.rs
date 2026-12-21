//! Portable review of synthetic edits. The only effect is on private sample sessions.

use pell_actions::{Edit, Rejection, Session, Snapshot};
use std::sync::Arc;

pub use copy::{ACTIVE_GRANTS, AFTER, BEFORE, DISK_ACCESS, TITLE};

const PREVIEW_LIMIT: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    HarborNotes,
    TideLog,
}

impl Target {
    pub const ALL: [Self; 2] = [Self::HarborNotes, Self::TideLog];

    pub fn label(self) -> &'static str {
        copy::target(self)
    }

    pub fn request_label(self) -> &'static str {
        copy::request_name(self)
    }

    fn index(self) -> usize {
        match self {
            Self::HarborNotes => 0,
            Self::TideLog => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    ReplaceText,
    DiskAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub target: Target,
    pub operation: Operation,
}

impl Scope {
    fn edit(target: Target) -> Self {
        Self {
            target,
            operation: Operation::ReplaceText,
        }
    }

    pub fn requester(self) -> &'static str {
        copy::REQUESTER
    }

    pub fn operation_label(self) -> &'static str {
        match self.operation {
            Operation::ReplaceText => copy::REPLACE_TEXT,
            Operation::DiskAccess => copy::DISK_OPERATION,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Deny,
    Approve,
    Revoke,
    Undo,
}

#[derive(Clone, Debug)]
pub struct Decision {
    generation: Arc<()>,
    scope: Scope,
    action: Action,
}

impl Decision {
    pub fn action(&self) -> Action {
        self.action
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn label(&self) -> &'static str {
        copy::action(self.action)
    }

    pub fn accessible_name(&self) -> String {
        copy::action_name(self)
    }
}

#[derive(Clone, Debug)]
pub struct EditTarget {
    generation: Arc<()>,
    scope: Scope,
}

pub struct Preview<'a> {
    pub scope: Scope,
    pub before: &'a str,
    pub after: &'a str,
    pub edit_target: EditTarget,
    /// Render in this order for keyboard traversal as well as visually.
    pub choices: [Decision; 2],
}

pub struct DocumentView {
    pub target: Target,
    pub text: String,
    pub revoke: Option<Decision>,
    pub undo: Option<Decision>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Applied,
    NoChange,
    Denied,
    Revoked,
    Undone,
    Stale,
    WrongTarget,
    InvalidPreview,
    Busy,
    Unavailable,
    DiskRefused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub scope: Scope,
    pub kind: ResultKind,
    recipient: Target,
}

impl Report {
    pub fn message(self) -> String {
        copy::report(self)
    }
}

struct Document {
    session: Session,
    granted: bool,
}

impl Document {
    fn text(&self) -> String {
        let content = self.session.document().content();
        content
            .chunks(0..content.len_bytes())
            .expect("full synthetic document range is valid")
            .collect()
    }
}

struct Request {
    scope: Scope,
    snapshot: Snapshot,
    before: String,
    after: String,
}

/// Keep one instance for the scene. Bind the latest projection and capture its
/// opaque handles in callbacks. Pass the current recipient to each callback,
/// including keyboard and accessibility actions, then project the model again.
/// A grant row or Undo routes to its own displayed document, without switching panes.
pub struct Example {
    documents: [Document; 2],
    pending: Option<Request>,
    generation: Arc<()>,
    result: Option<Report>,
}

impl Default for Example {
    fn default() -> Self {
        Self {
            documents: Target::ALL.map(|target| Document {
                session: Session::new(copy::initial_text(target).into())
                    .try_bound_fresh(PREVIEW_LIMIT)
                    .expect("synthetic review fixture fits the preview limit"),
                granted: false,
            }),
            pending: None,
            generation: Arc::new(()),
            result: None,
        }
    }
}

impl Example {
    /// Logical grapheme ends for the bounded synthetic review text.
    pub fn grapheme_ends(text: &str) -> Vec<usize> {
        assert!(text.len() <= Self::PREVIEW_LIMIT);
        let session = Session::new(text.into());
        let content = session.document().content();
        let mut ends = Vec::new();
        let mut start = 0;
        while let Some(end) = pell_navigation::grapheme::next(content, start, text.len())
            .expect("bounded review text supplies the complete grapheme context")
        {
            ends.push(end);
            start = end;
        }
        ends
    }

    pub const PREVIEW_LIMIT: usize = PREVIEW_LIMIT;
    pub const SAMPLE_ONLY: &'static str = copy::SAMPLE_ONLY;
    pub const SAMPLE_CONTROLS: &'static str = "Sample controls";
    pub const BACK: &'static str = "Back";
    pub const NO_DISK: &'static str = "No disk access";
    pub const NO_REQUEST: &'static str = copy::NO_REQUEST;
    pub const SETUP: &'static str = copy::SETUP;
    pub const DOCUMENTS: &'static str = copy::DOCUMENTS;
    pub const EMPTY_GRANTS: &'static str = copy::EMPTY_GRANTS;
    pub const WRONG_RECIPIENT: &'static str = copy::WRONG_RECIPIENT;
    pub const REPLAY: &'static str = copy::REPLAY;
    pub const TRY_DISK: &'static str = copy::TRY_DISK;
    pub const REFRESH: &'static str = "Refresh preview";
    pub const REFRESH_REQUIRED: &'static str =
        "The document changed. Refresh the preview to review the edit again.";
    pub const EXPIRED_APPROVAL: &'static str =
        "Earlier approval expired. Nothing changed. Review the current edit.";

    pub fn reading_position(first: usize, last: usize, total: usize) -> String {
        format!("{first}–{last} of {total} · PgUp/PgDn")
    }

    pub fn outcome_message(&self, report: Report) -> String {
        if report.kind == ResultKind::Stale && self.preview().is_some() {
            Self::EXPIRED_APPROVAL.into()
        } else {
            report.message()
        }
    }

    /// Start or refresh a synthetic request. A refresh always needs a new decision.
    pub fn request(&mut self, target: Target) {
        let document = &self.documents[target.index()];
        self.pending = Some(Request {
            scope: Scope::edit(target),
            snapshot: document.session.snapshot(),
            before: document.text(),
            after: copy::proposed_text(target).into(),
        });
        self.generation = Arc::new(());
        self.result = None;
    }

    pub fn preview(&self) -> Option<Preview<'_>> {
        let request = self.pending.as_ref()?;
        if self.refresh_target().is_some() {
            return None;
        }
        Some(Preview {
            scope: request.scope,
            before: &request.before,
            after: &request.after,
            edit_target: EditTarget {
                generation: Arc::clone(&self.generation),
                scope: request.scope,
            },
            choices: [Action::Deny, Action::Approve]
                .map(|action| self.decision(request.scope, action)),
        })
    }

    /// A changed document requires a new request before it can expose consent.
    pub fn refresh_target(&self) -> Option<Target> {
        let request = self.pending.as_ref()?;
        let target = request.scope.target;
        (request.snapshot != self.documents[target.index()].session.snapshot()).then_some(target)
    }

    pub fn document(&self, target: Target) -> DocumentView {
        let scope = Scope::edit(target);
        let document = &self.documents[target.index()];
        DocumentView {
            target,
            text: document.text(),
            revoke: document
                .granted
                .then(|| self.decision(scope, Action::Revoke)),
            undo: document
                .session
                .document()
                .can_undo()
                .then(|| self.decision(scope, Action::Undo)),
        }
    }

    pub fn result(&self) -> Option<Report> {
        self.result
    }

    /// Check whether an action still belongs to the displayed projection.
    /// Activation also validates the recipient and the underlying snapshot.
    pub fn is_current(&self, decision: &Decision) -> bool {
        Arc::ptr_eq(&self.generation, &decision.generation)
    }

    /// Simulate a disk request even when this document has an active edit grant.
    pub fn request_disk(&mut self, target: Target) -> Report {
        let report = Report {
            scope: Scope {
                target,
                operation: Operation::DiskAccess,
            },
            kind: ResultKind::DiskRefused,
            recipient: target,
        };
        self.result = Some(report);
        report
    }

    /// Submit committed field text. Reproject after success to capture fresh choices.
    pub fn edit_preview(
        &mut self,
        recipient: Target,
        edit: &EditTarget,
        after: &str,
    ) -> Result<(), Report> {
        let scope = edit.scope;
        let validate = || {
            self.check_target(recipient, scope, &edit.generation)?;
            let request = self.pending.as_ref().ok_or(ResultKind::Stale)?;
            self.documents[scope.target.index()]
                .session
                .check_replace(request.snapshot, 0..request.before.len(), after)
                .map_err(edit_rejection)
        };
        if let Err(kind) = validate() {
            let report = Report {
                scope,
                kind,
                recipient,
            };
            self.result = Some(report);
            return Err(report);
        }
        self.pending
            .as_mut()
            .expect("validated preview has a pending request")
            .after = after.into();
        self.generation = Arc::new(());
        self.result = None;
        Ok(())
    }

    pub fn activate(&mut self, recipient: Target, decision: &Decision) -> Report {
        let scope = decision.scope;
        let kind = match self.check_target(recipient, scope, &decision.generation) {
            Ok(()) => {
                self.generation = Arc::new(());
                self.apply(decision)
            }
            Err(kind) => kind,
        };
        let report = Report {
            scope,
            kind,
            recipient,
        };
        self.result = Some(report);
        report
    }

    fn decision(&self, scope: Scope, action: Action) -> Decision {
        Decision {
            generation: Arc::clone(&self.generation),
            scope,
            action,
        }
    }

    fn check_target(
        &self,
        recipient: Target,
        scope: Scope,
        generation: &Arc<()>,
    ) -> Result<(), ResultKind> {
        if recipient != scope.target {
            return Err(ResultKind::WrongTarget);
        }
        if !Arc::ptr_eq(&self.generation, generation) {
            return Err(ResultKind::Stale);
        }
        Ok(())
    }

    fn apply(&mut self, decision: &Decision) -> ResultKind {
        let document = &mut self.documents[decision.scope.target.index()];
        match decision.action {
            Action::Deny => {
                let request = self
                    .pending
                    .take()
                    .expect("current denial has a pending request");
                if request.snapshot == document.session.snapshot() {
                    ResultKind::Denied
                } else {
                    ResultKind::Stale
                }
            }
            Action::Approve => {
                let request = self
                    .pending
                    .take()
                    .expect("current approval has a pending request");
                let edit = Edit::Replace {
                    range: 0..request.before.len(),
                    value: &request.after,
                };
                match document.session.apply(request.snapshot, edit) {
                    Ok(outcome) => {
                        document.granted = true;
                        if outcome.delta().is_some() {
                            ResultKind::Applied
                        } else {
                            ResultKind::NoChange
                        }
                    }
                    Err(rejection) => edit_rejection(rejection),
                }
            }
            Action::Revoke => {
                document.granted = false;
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|request| request.scope == decision.scope)
                {
                    self.pending = None;
                }
                ResultKind::Revoked
            }
            Action::Undo => {
                let session = &mut document.session;
                session
                    .apply(session.snapshot(), Edit::Undo)
                    .map_or_else(edit_rejection, |_| ResultKind::Undone)
            }
        }
    }
}

fn edit_rejection(rejection: Rejection) -> ResultKind {
    match rejection {
        Rejection::Stale => ResultKind::Stale,
        Rejection::Busy => ResultKind::Busy,
        Rejection::Unavailable => ResultKind::Unavailable,
        _ => ResultKind::InvalidPreview,
    }
}

mod copy {
    use super::{Action, Decision, Report, ResultKind, Target};

    pub const TITLE: &str = "Review edit request";
    pub const BEFORE: &str = "Before";
    pub const AFTER: &str = "After (editable)";
    pub const ACTIVE_GRANTS: &str = "Active edit grants";
    pub const DISK_ACCESS: &str = "Disk access is unavailable in this example.";
    pub const SAMPLE_ONLY: &str = "Sample documents and permissions";
    pub const NO_REQUEST: &str = "Choose a sample document to review an edit.";
    pub const SETUP: &str = "Sample setup";
    pub const DOCUMENTS: &str = "Sample documents";
    pub const EMPTY_GRANTS: &str = "No active grants";
    pub const WRONG_RECIPIENT: &str = "Try another recipient";
    pub const REPLAY: &str = "Replay retired decision";
    pub const TRY_DISK: &str = "Try disk access for Harbor notes";
    pub const DISK_OPERATION: &str = "Access disk";
    pub const REQUESTER: &str = "Sample assistant";
    pub const REPLACE_TEXT: &str = "Replace document text";

    pub fn target(target: Target) -> &'static str {
        match target {
            Target::HarborNotes => "Harbor notes",
            Target::TideLog => "Tide log",
        }
    }

    pub fn request_name(target: Target) -> &'static str {
        match target {
            Target::HarborNotes => "Request edit to Harbor notes",
            Target::TideLog => "Request edit to Tide log",
        }
    }

    pub fn initial_text(target: Target) -> &'static str {
        match target {
            Target::HarborNotes => "Meet at the harbor at nine.\n",
            Target::TideLog => "High tide is at noon.\n",
        }
    }

    pub fn proposed_text(target: Target) -> &'static str {
        match target {
            Target::HarborNotes => "Meet at the harbor at ten.\n",
            Target::TideLog => "High tide is at one.\n",
        }
    }

    pub fn action(action: Action) -> &'static str {
        match action {
            Action::Deny => "Deny",
            Action::Approve => "Allow this edit",
            Action::Revoke => "Revoke",
            Action::Undo => "Undo",
        }
    }

    pub fn action_name(decision: &Decision) -> String {
        format!("{} · {}", decision.label(), decision.scope().target.label())
    }

    pub fn report(report: Report) -> String {
        let target = report.scope.target.label();
        match report.kind {
            ResultKind::Applied => format!("Edit applied to {target}."),
            ResultKind::NoChange => format!("No text changed in {target}."),
            ResultKind::Denied => format!("Edit denied for {target}."),
            ResultKind::Revoked => format!("Edit access revoked for {target}."),
            ResultKind::Undone => format!("Edit undone in {target}."),
            ResultKind::Stale => format!("The review for {target} is out of date."),
            ResultKind::WrongTarget => format!(
                "Tried {}. This decision applies to {target}. Nothing changed.",
                report.recipient.label(),
            ),
            ResultKind::Busy => crate::en::EDIT_BUSY.into(),
            ResultKind::Unavailable => crate::en::EDIT_UNAVAILABLE.into(),
            ResultKind::InvalidPreview => format!("The edited preview for {target} is invalid."),
            ResultKind::DiskRefused => format!("Disk access refused for {target}."),
        }
    }
}
