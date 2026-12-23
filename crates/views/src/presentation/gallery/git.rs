//! A simulated Git repository for the gallery. It runs nothing and reads no
//! disk. Its changes are saved files, so unsaved edits never appear here.

use super::documents::DocumentId;
use std::sync::Arc;

pub mod en;

pub const MESSAGE_BYTES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub id: DocumentId,
    pub staged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Toggle(DocumentId),
    StageAll,
    UnstageAll,
    Commit,
}

/// A command from the repository as it was drawn.
#[derive(Clone, Debug)]
pub struct Intent {
    generation: Arc<()>,
    action: Action,
}

pub struct Repository {
    changes: Vec<Change>,
    incoming: usize,
    outgoing: usize,
    message: String,
    committed: Option<usize>,
    generation: Arc<()>,
}

impl Default for Repository {
    fn default() -> Self {
        let change = |id, staged| Change { id, staged };
        Self {
            changes: vec![
                change(DocumentId::HarborNotes, false),
                change(DocumentId::TideLog, true),
                change(DocumentId::Survey, false),
            ],
            incoming: 2,
            outgoing: 1,
            message: String::new(),
            committed: None,
            generation: Arc::new(()),
        }
    }
}

impl Repository {
    pub fn branch(&self) -> &'static str {
        en::BRANCH
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn incoming(&self) -> usize {
        self.incoming
    }

    pub fn outgoing(&self) -> usize {
        self.outgoing
    }

    pub fn staged(&self) -> usize {
        self.changes.iter().filter(|change| change.staged).count()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// Editing the message retires a Commit drawn for the previous one. A
    /// message over [`MESSAGE_BYTES`] changes nothing.
    pub fn set_message(&mut self, message: &str) {
        if self.message != message && message.len() <= MESSAGE_BYTES {
            message.clone_into(&mut self.message);
            self.committed = None;
            self.generation = Arc::new(());
        }
    }

    /// The branch and every count in words, for the collapsed row.
    pub fn summary(&self) -> String {
        en::summary(self)
    }

    /// The result of the last commit, until something else changes.
    pub fn notice(&self) -> Option<String> {
        self.committed.map(en::committed)
    }

    /// A command that can run now. Commit needs a message and a staged file.
    pub fn intent(&self, action: Action) -> Option<Intent> {
        let ready = match action {
            Action::Toggle(id) => self.changes.iter().any(|change| change.id == id),
            Action::StageAll => self.staged() < self.changes.len(),
            Action::UnstageAll => self.staged() > 0,
            Action::Commit => self.staged() > 0 && !self.message.trim().is_empty(),
        };
        ready.then(|| Intent {
            generation: self.generation.clone(),
            action,
        })
    }

    pub fn activate(&mut self, intent: &Intent) -> bool {
        if !Arc::ptr_eq(&self.generation, &intent.generation) {
            return false;
        }
        self.committed = None;
        match intent.action {
            Action::Toggle(id) => {
                for change in self.changes.iter_mut().filter(|change| change.id == id) {
                    change.staged = !change.staged;
                }
            }
            Action::StageAll => self.stage_all(true),
            Action::UnstageAll => self.stage_all(false),
            Action::Commit => {
                self.committed = Some(self.staged());
                self.changes.retain(|change| !change.staged);
                self.outgoing += 1;
                self.message.clear();
            }
        }
        self.generation = Arc::new(());
        true
    }

    fn stage_all(&mut self, staged: bool) {
        for change in &mut self.changes {
            change.staged = staged;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(repository: &mut Repository, action: Action) {
        let intent = repository.intent(action).expect("available command");
        assert!(repository.activate(&intent));
        assert!(!repository.activate(&intent));
    }

    #[test]
    fn a_commit_needs_a_message_and_a_staged_file() {
        let mut repository = Repository::default();
        assert_eq!(
            repository.summary(),
            "main, 3 changed files, 2 incoming, 1 outgoing"
        );
        assert!(repository.intent(Action::Commit).is_none());
        repository.set_message("  ");
        assert!(repository.intent(Action::Commit).is_none());
        repository.set_message("Record the tide");
        let earlier = repository.intent(Action::Commit).expect("ready");
        repository.set_message("Record the evening tide");
        repository.set_message(&"é".repeat(MESSAGE_BYTES / 2 + 1));
        assert_eq!(repository.message(), "Record the evening tide");
        assert!(!repository.activate(&earlier));

        run(&mut repository, Action::UnstageAll);
        assert!(repository.intent(Action::UnstageAll).is_none());
        assert!(repository.intent(Action::Commit).is_none());
        run(&mut repository, Action::Toggle(DocumentId::Survey));
        run(&mut repository, Action::Commit);
        assert_eq!(repository.notice().as_deref(), Some("Committed 1 file"));
        assert_eq!((repository.outgoing(), repository.message()), (2, ""));
        assert_eq!(repository.changes().len(), 2);

        run(&mut repository, Action::StageAll);
        assert_eq!(repository.notice(), None);
        assert!(repository.intent(Action::StageAll).is_none());
        repository.set_message("Everything else");
        run(&mut repository, Action::Commit);
        assert_eq!(
            repository.summary(),
            "main, no changes, 2 incoming, 3 outgoing"
        );
        assert!(
            repository
                .intent(Action::Toggle(DocumentId::Survey))
                .is_none()
        );
    }
}
