//! Portable Files state for the gallery's synthetic documents.

use super::documents::{Collection, Decision, DocumentId, Row, Sample, View};
use crate::tool::Tool;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub mod en;

pub struct Library {
    catalog: Vec<Row>,
    pinned: HashSet<DocumentId>,
    filter: String,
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
    PinChanged {
        id: DocumentId,
        pinned: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Target {
    generation: Arc<()>,
    row: Row,
    open: bool,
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
    pub filename: &'static str,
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

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Section {
    OpenTabs,
    Pinned,
    Available,
}

pub struct Listing {
    pub label: &'static str,
    pub files: Vec<File>,
    pub empty: Option<&'static str>,
}

impl Section {
    pub const ALL: [Self; 3] = [Self::OpenTabs, Self::Pinned, Self::Available];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenTabs => en::OPEN_TABS,
            Self::Pinned => en::PINNED,
            Self::Available => en::AVAILABLE,
        }
    }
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
            pinned: HashSet::new(),
            filter: String::new(),
            generation: Arc::new(()),
            loads: HashMap::new(),
            activation: None,
        }
    }
}

impl Library {
    pub fn pinned(&self, id: DocumentId) -> bool {
        self.pinned.contains(&id)
    }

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

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, value: &str) {
        if self.filter != value {
            self.filter = value.to_owned();
            self.retarget();
        }
    }

    /// Call after Collection changes, including when it is replaced.
    /// Unrelated synthetic opens keep their request tokens.
    pub fn invalidate_targets(&mut self, documents: &View<'_>) {
        self.retarget();
        self.pinned.retain(|id| {
            !matches!(id, DocumentId::Recovered(_))
                || documents.rows().iter().any(|row| row.id == *id)
        });
        self.loads
            .retain(|id, _| !documents.rows().iter().any(|row| row.id == *id));
    }

    /// Call when navigation outside Files supersedes a pending open's focus intent.
    pub fn retain_focus(&mut self) {
        self.activation = None;
    }

    pub fn listing(&self, documents: &View<'_>, section: Section) -> Listing {
        let empty = match section {
            Section::OpenTabs => en::NO_OPEN_TABS,
            Section::Pinned => en::NO_PINNED,
            Section::Available => en::NO_AVAILABLE,
        };
        let query = self.filter.to_lowercase();
        let mut has_rows = false;
        let files: Vec<_> = documents
            .rows()
            .iter()
            .map(|&row| (row, true))
            .chain(
                self.catalog
                    .iter()
                    .copied()
                    .filter(|row| !documents.rows().iter().any(|open| open.id == row.id))
                    .map(|row| (row, false)),
            )
            .filter(|(row, open)| match section {
                Section::OpenTabs => *open,
                Section::Pinned => self.pinned.contains(&row.id),
                Section::Available => true,
            })
            .filter(|(row, _)| {
                has_rows = true;
                row.title.to_lowercase().contains(&query)
                    || row.parent.to_lowercase().contains(&query)
                    || row
                        .recovery()
                        .is_some_and(|_| row.details().to_lowercase().contains(&query))
            })
            .map(|(row, open)| {
                let pinned = self.pinned.contains(&row.id);
                let status = if open {
                    None
                } else {
                    match self.loads.get(&row.id) {
                        Some(Load::Pending(_)) => Some(FileStatus::Loading(en::LOADING)),
                        Some(Load::Failed) => Some(FileStatus::Failed {
                            message: en::FAILED,
                            retry_label: en::RETRY,
                        }),
                        None => None,
                    }
                };
                File {
                    row,
                    active: documents.active() == Some(row.id),
                    open,
                    pinned,
                    pin: pin_tool(pinned),
                    status,
                    target: self.capture(row, open),
                }
            })
            .collect();
        Listing {
            label: section.label(),
            empty: files
                .is_empty()
                .then_some(if !has_rows { empty } else { en::NO_MATCHES }),
            files,
        }
    }

    pub fn has_duplicate(&self, documents: &View<'_>, row: Row) -> bool {
        documents
            .rows()
            .iter()
            .any(|other| other.id != row.id && other.title == row.title)
            || self.catalog.iter().any(|other| {
                other.id != row.id
                    && other.title == row.title
                    && !documents.rows().iter().any(|open| open.id == other.id)
            })
    }

    /// Open a context menu for a Files label or tab without activating the row.
    pub fn menu(&self, documents: &View<'_>, id: DocumentId) -> Option<Menu> {
        let (row, open) = self.resolve(documents, id)?;
        let pin = pin_tool(self.pinned.contains(&id));
        let mut items = vec![
            MenuItem::Action {
                label: if open { en::SWITCH } else { en::OPEN },
                tool: Tool::OpenDocument,
                command: Command::Open,
            },
            MenuItem::Action {
                label: pin.label(),
                tool: pin,
                command: Command::TogglePin,
            },
            MenuItem::Action {
                label: en::FILE_OPTIONS,
                tool: Tool::FileOptions,
                command: Command::FileOptions,
            },
        ];
        if open {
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
            filename: row.title,
            accessible_name: row.accessible_name(),
            target: self.capture(row, open),
            items,
        })
    }

    /// Apply a label, ribbon, menu or Retry action. Pin membership changes here.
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
            Command::TogglePin => {
                let pinned = !self.pinned.remove(&id);
                if pinned {
                    self.pinned.insert(id);
                }
                self.retarget();
                Some(Effect::PinChanged { id, pinned })
            }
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
    use super::*;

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

        assert!(
            library
                .apply(&view, &menu.target, Command::TogglePin)
                .is_none()
        );
        assert!(library.listing(&view, Section::Pinned).files.is_empty());
    }
}
