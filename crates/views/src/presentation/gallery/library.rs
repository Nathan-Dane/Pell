//! Opening files, and what a menu can do with one, for the gallery's synthetic
//! documents. The [`super::tree`] decides which rows Files shows.

use super::documents::{Collection, Decision, DocumentId, Row, Sample, View};
use crate::tool::Tool;
use std::collections::HashMap;
use std::sync::Arc;

pub mod en;
pub use super::{git, tree};

pub struct Library {
    catalog: Vec<Row>,
    generation: Arc<()>,
    loads: HashMap<DocumentId, Load>,
    activation: Option<Arc<()>>,
}

enum Load {
    Pending(OpenRequest),
    Failed,
}

#[derive(Clone, Debug)]
pub struct OpenRequest {
    row: Row,
    token: Arc<()>,
}

impl OpenRequest {
    pub fn id(&self) -> DocumentId {
        self.row.id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenResult {
    Ready,
    Failed,
}

#[derive(Debug)]
pub enum Effect {
    Load(OpenRequest),
    /// Insert the clean sample in Collection, applying activation only if requested.
    Open {
        row: Row,
        activate: bool,
    },
    /// A current tab is already active when the decision is absent.
    Activate {
        id: DocumentId,
        decision: Option<Decision>,
    },
    FileOptions {
        id: DocumentId,
    },
    Close(Decision),
    /// The collection owns pins, which stay across its spaces.
    Pin(Decision),
}

#[derive(Clone, Debug)]
pub struct Target {
    generation: Arc<()>,
    row: Row,
    open: bool,
}

impl Target {
    pub fn id(&self) -> DocumentId {
        self.row.id
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Command {
    Open,
    TogglePin,
    FileOptions,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Action {
        label: &'static str,
        tool: Tool,
        command: Command,
    },
    Rule,
}

pub struct Menu {
    pub filename: String,
    pub accessible_name: String,
    pub target: Target,
    pub items: Vec<MenuItem>,
}

pub struct File {
    pub row: Row,
    pub active: bool,
    pub open: bool,
    pub pinned: bool,
    /// Pin, or Unpin for a pinned file.
    pub pin: Tool,
    pub status: Option<FileStatus>,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Loading(&'static str),
    Failed {
        message: &'static str,
        retry_label: &'static str,
    },
}

impl Default for Library {
    fn default() -> Self {
        let many = Collection::new(Sample::Many);
        Self {
            catalog: many
                .view()
                .rows()
                .iter()
                .map(|row| Row {
                    modified: false,
                    ..*row
                })
                .collect(),
            generation: Arc::new(()),
            loads: HashMap::new(),
            activation: None,
        }
    }
}

impl Library {
    /// Retire displayed callbacks while preserving outstanding requests.
    pub fn retarget(&mut self) {
        self.generation = Arc::new(());
    }

    pub fn current_row(&self, documents: &View<'_>, target: &Target) -> Option<Row> {
        if !Arc::ptr_eq(&self.generation, &target.generation)
            || documents.close_confirmation().is_some()
        {
            return None;
        }
        let (row, open) = self.resolve(documents, target.row.id)?;
        (open == target.open && row.title == target.row.title && row.parent == target.row.parent)
            .then_some(row)
    }

    /// Call after Collection changes, including when it is replaced.
    /// Unrelated synthetic opens keep their request tokens.
    pub fn invalidate_targets(&mut self, documents: &View<'_>) {
        self.retarget();
        self.loads
            .retain(|id, _| !documents.rows().iter().any(|row| row.id == *id));
    }

    /// Forget what this space was opening. A late result then has nowhere to go.
    pub fn change_space(&mut self) {
        self.loads.clear();
        self.retain_focus();
        self.retarget();
    }

    /// Call when navigation outside Files supersedes a pending open's focus intent.
    pub fn retain_focus(&mut self) {
        self.activation = None;
    }

    /// One file as Files shows it, whether or not it is open.
    pub fn file(&self, documents: &View<'_>, id: DocumentId) -> Option<File> {
        let (row, open) = self.resolve(documents, id)?;
        let pinned = documents.pinned(id);
        let status = match self.loads.get(&id) {
            _ if open => None,
            Some(Load::Pending(_)) => Some(FileStatus::Loading(en::LOADING)),
            Some(Load::Failed) => Some(FileStatus::Failed {
                message: en::FAILED,
                retry_label: en::RETRY,
            }),
            None => None,
        };
        Some(File {
            row,
            active: documents.active() == Some(id),
            open,
            pinned,
            pin: pin_tool(pinned),
            status,
            target: self.capture(row, open),
        })
    }

    /// Every file as [`Library::file`] finds it, for a caller that needs many.
    pub fn rows(&self, documents: &View<'_>) -> HashMap<DocumentId, Row> {
        let open = documents.rows().iter().copied();
        let rows = open
            .chain(documents.parked_rows())
            .chain(self.catalog.iter().copied());
        let mut found = HashMap::new();
        for row in rows {
            found.entry(row.id).or_insert(row);
        }
        found
    }

    /// Every file a reference or Open can point to.
    pub fn catalog(&self) -> &[Row] {
        &self.catalog
    }

    pub fn has_duplicate(&self, documents: &View<'_>, row: Row) -> bool {
        documents
            .rows()
            .iter()
            .any(|other| other.id != row.id && other.same_name(row))
            || self.catalog.iter().any(|other| {
                other.id != row.id
                    && other.same_name(row)
                    && !documents.rows().iter().any(|open| open.id == other.id)
            })
    }

    /// Open a context menu for a Files label or tab without activating the row.
    pub fn menu(&self, documents: &View<'_>, id: DocumentId) -> Option<Menu> {
        let (row, open) = self.resolve(documents, id)?;
        let pin = pin_tool(documents.pinned(id));
        let mut items = vec![
            MenuItem::Action {
                label: if open { en::SWITCH } else { en::OPEN },
                tool: Tool::OpenDocument,
                command: Command::Open,
            },
            MenuItem::Action {
                label: en::FILE_OPTIONS,
                tool: Tool::FileOptions,
                command: Command::FileOptions,
            },
        ];
        if open {
            // Only an open tab can be pinned.
            items.insert(
                1,
                MenuItem::Action {
                    label: pin.label(),
                    tool: pin,
                    command: Command::TogglePin,
                },
            );
            items.extend([
                MenuItem::Rule,
                MenuItem::Action {
                    label: en::CLOSE,
                    tool: Tool::CloseTab,
                    command: Command::Close,
                },
            ]);
        }
        Some(Menu {
            filename: row.name(),
            accessible_name: row.accessible_name(),
            target: self.capture(row, open),
            items,
        })
    }

    /// Apply a row, menu or Retry action.
    pub fn apply(
        &mut self,
        documents: &View<'_>,
        target: &Target,
        command: Command,
    ) -> Option<Effect> {
        let row = self.current_row(documents, target)?;
        let id = row.id;
        let open = target.open;

        match command {
            Command::Open if open => {
                self.retain_focus();
                Some(Effect::Activate {
                    id,
                    decision: documents.switch(id),
                })
            }
            Command::Open => {
                let request = match self.loads.get(&id) {
                    Some(Load::Pending(request)) => {
                        self.activation = Some(request.token.clone());
                        return None;
                    }
                    _ => OpenRequest {
                        row,
                        token: Arc::new(()),
                    },
                };
                self.activation = Some(request.token.clone());
                self.loads.insert(id, Load::Pending(request.clone()));
                self.retarget();
                Some(Effect::Load(request))
            }
            Command::TogglePin => documents.toggle_pin(id).map(Effect::Pin),
            Command::FileOptions => {
                self.retain_focus();
                Some(Effect::FileOptions { id })
            }
            Command::Close if open => {
                let decision = documents.close(id)?;
                self.retain_focus();
                Some(Effect::Close(decision))
            }
            Command::Close => None,
        }
    }

    pub fn complete_open(
        &mut self,
        documents: &View<'_>,
        request: &OpenRequest,
        result: OpenResult,
    ) -> Option<Effect> {
        let id = request.id();
        let Some(Load::Pending(current)) = self.loads.get(&id) else {
            return None;
        };
        if !Arc::ptr_eq(&current.token, &request.token) {
            return None;
        }
        self.loads.remove(&id);
        self.retarget();
        let activate = self
            .activation
            .as_ref()
            .is_some_and(|token| Arc::ptr_eq(token, &request.token));
        if activate {
            self.retain_focus();
        }
        if self.resolve(documents, id) != Some((request.row, false)) {
            return None;
        }
        match result {
            OpenResult::Ready => Some(Effect::Open {
                row: request.row,
                activate: activate && documents.close_confirmation().is_none(),
            }),
            OpenResult::Failed => {
                self.loads.insert(id, Load::Failed);
                None
            }
        }
    }

    fn capture(&self, row: Row, open: bool) -> Target {
        Target {
            generation: self.generation.clone(),
            row,
            open,
        }
    }

    fn resolve(&self, documents: &View<'_>, id: DocumentId) -> Option<(Row, bool)> {
        documents
            .rows()
            .iter()
            .find(|row| row.id == id)
            .map(|&row| (row, true))
            // Edits made in another space show here too.
            .or_else(|| documents.parked(id).map(|row| (row, false)))
            .or_else(|| {
                self.catalog
                    .iter()
                    .find(|row| row.id == id)
                    .map(|&row| (row, false))
            })
    }
}

fn pin_tool(pinned: bool) -> Tool {
    if pinned { Tool::Unpin } else { Tool::Pin }
}

#[cfg(test)]
mod tests {
    use super::super::documents::Space;
    use super::*;

    #[test]
    fn many_files_resolve_as_one_does() {
        let mut collection = Collection::new(Sample::Many);
        collection.new_note().expect("a note without a file");
        let library = Library::default();
        for space in Space::ALL {
            if let Some(switch) = collection.view().switch_space(space) {
                assert!(collection.activate(switch));
            }
            let view = collection.view();
            let rows = library.rows(&view);
            for (id, row) in &rows {
                assert_eq!(library.file(&view, *id).map(|file| file.row), Some(*row));
            }
            for row in view.rows().iter().chain(library.catalog()) {
                assert!(rows.contains_key(&row.id));
            }
        }
    }

    #[test]
    fn renamed_target_refuses_captured_action() {
        let collection = Collection::new(Sample::Single);
        let view = collection.view();
        let mut library = Library::default();
        let id = DocumentId::IslandNotes;
        let menu = library.menu(&view, id).expect("available sample");
        library
            .catalog
            .iter_mut()
            .find(|row| row.id == id)
            .expect("Island Notes in the available sample catalog")
            .title = "Renamed.md";

        assert!(library.apply(&view, &menu.target, Command::Open).is_none());
        let file = library.file(&view, id).expect("renamed sample");
        assert_eq!((file.row.title, file.status), ("Renamed.md", None));
    }
}
