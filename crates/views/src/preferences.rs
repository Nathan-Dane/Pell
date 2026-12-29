//! Portable settings content. Keep one current catalog per panel and replace it
//! whenever the settings or capabilities change, even after a change back to
//! the original values. Resolve displayed intents only on that current catalog.
//! The result is a proposal for the checked Actions path, never a write.

use crate::en::preferences as en;
pub use crate::en::preferences as labels;
pub use pell_actions::settings::{
    AccentChoice, ContrastChoice, LineSpacing, Settings, StatusCounts, SystemContrast, ThemeChoice,
    TransparencyChoice,
};
pub mod storage;
pub use storage::ProfileIssue;
#[cfg(any(test, feature = "test-support"))]
pub mod fixture;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PageId(&'static str);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct GroupId(&'static str);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct RowId(&'static str);

/// Stable within a row.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct OptionId(&'static str);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageIcon {
    Appearance,
    Reading,
    Files,
    Settings,
    Changed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviewKind {
    Workspace,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub icon: PageIcon,
    pub preview: Option<PreviewKind>,
    pub id: PageId,
    pub name: &'static str,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub heading: Option<&'static str>,
    pub description: Option<&'static str>,
    pub id: GroupId,
    pub name: &'static str,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub id: RowId,
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub help: Option<&'static str>,
    pub scope: Scope,
    pub unavailable: Option<&'static str>,
    /// An override may still exist when rewriting is unavailable.
    pub changed: bool,
    pub reset: Option<Action>,
    pub preview: Option<Preview>,
    pub control: Control,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Global,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preview {
    Appearance { description: &'static str },
    Reading { description: &'static str },
    Files { description: &'static str },
}

#[derive(Clone, Debug)]
pub enum Control {
    Choice(Vec<Choice>),
    Menu(Vec<Choice>),
    Switch {
        on: bool,
        toggle: Option<Action>,
    },
    Stepper {
        value: i32,
        unit: &'static str,
        decrease: Option<Action>,
        increase: Option<Action>,
    },
    Description {
        text: &'static str,
        action: Option<Action>,
    },
}

#[derive(Clone, Debug)]
pub struct Choice {
    pub unavailable: Option<&'static str>,
    pub id: OptionId,
    pub label: &'static str,
    pub selected: bool,
    pub select: Option<Action>,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub accessible_name: String,
    pub intent: Intent,
}

/// Retain this with the displayed control. Never reconstruct it from a label
/// or position. The allocation identifies one activation in one projection.
#[derive(Clone, Debug)]
pub struct Intent {
    row: RowId,
    token: Arc<()>,
}

impl Intent {
    pub fn row(&self) -> RowId {
        self.row
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    Editable,
    ReadOnly,
    Unsupported,
}

/// Ordered content and the typed outcomes of its enabled actions.
pub struct Catalog<T = Settings> {
    pages: Vec<Page>,
    bindings: Vec<(Intent, T)>,
    reset_all: Option<T>,
    reload: bool,
}

impl<T> Catalog<T> {
    pub fn with_reload(mut self, enabled: bool) -> Self {
        self.reload = enabled;
        self
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// A foreign, stale or unoffered activation has no binding.
    pub fn resolve(&self, intent: &Intent) -> Option<&T> {
        self.bindings.iter().find_map(|(offered, outcome)| {
            (offered.row == intent.row && Arc::ptr_eq(&offered.token, &intent.token))
                .then_some(outcome)
        })
    }

    fn bind(&mut self, row: RowId, accessible_name: String, outcome: T) -> Action {
        let intent = Intent {
            row,
            token: Arc::new(()),
        };
        self.bindings.push((intent.clone(), outcome));
        Action {
            accessible_name,
            intent,
        }
    }
}

mod catalog;

#[cfg(test)]
mod tests;

mod panel;
pub use panel::*;
