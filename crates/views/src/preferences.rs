//! Portable settings content. Keep one current catalog per panel and replace it
//! whenever the settings or capabilities change, even after a change back to
//! the original values. Resolve displayed intents only on that current catalog.
//! The result is a proposal for the checked Actions path, never a write.

use crate::en::preferences as en;
use pell_actions::settings::{ContrastChoice, Settings};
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

#[derive(Clone, Debug)]
pub struct Page {
    pub id: PageId,
    pub name: &'static str,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug)]
pub struct Group {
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
}

impl<T> Catalog<T> {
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

impl Catalog {
    /// Project the stored choice independently of any system accessibility
    /// override. A protected or unreadable profile requires read-only access.
    pub fn new(settings: Settings, access: Access) -> Self {
        let mut catalog = Self {
            pages: Vec::new(),
            bindings: Vec::new(),
        };
        let contrast = catalog.contrast(settings, access);
        catalog.pages.push(Page {
            id: PageId("appearance"),
            name: en::APPEARANCE,
            groups: vec![Group {
                id: GroupId("accessibility"),
                name: en::ACCESSIBILITY,
                rows: vec![contrast],
            }],
        });
        catalog
    }

    fn contrast(&mut self, settings: Settings, access: Access) -> Row {
        const ID: RowId = RowId("contrast");
        let unavailable = match access {
            Access::Editable => None,
            Access::ReadOnly => Some(en::READ_ONLY),
            Access::Unsupported => Some(en::UNSUPPORTED),
        };
        let current = settings.contrast;
        let default = Settings::default().contrast;
        let changed = current != default;
        // Individual resets use the same field update as a choice. The
        // whole-profile reset in Actions would clear sibling preferences.
        let proposal = |contrast| {
            let mut next = settings;
            next.contrast = contrast;
            next
        };
        let choices = [ContrastChoice::FollowSystem, ContrastChoice::AlwaysOn]
            .into_iter()
            .map(|value| {
                let (id, label) = contrast_option(value);
                let selected = value == current;
                let select = (!selected && unavailable.is_none())
                    .then(|| self.bind(ID, en::select(en::CONTRAST, label), proposal(value)));
                Choice {
                    id,
                    label,
                    selected,
                    select,
                }
            })
            .collect();
        let reset = (changed && unavailable.is_none()).then(|| {
            self.bind(
                ID,
                en::reset(en::CONTRAST, contrast_option(default).1),
                proposal(default),
            )
        });
        Row {
            id: ID,
            name: en::CONTRAST,
            aliases: en::ALIASES,
            help: Some(en::HELP),
            scope: Scope::Global,
            unavailable,
            changed,
            reset,
            preview: Some(Preview::Appearance {
                description: contrast_option(current).1,
            }),
            control: Control::Choice(choices),
        }
    }
}

fn contrast_option(value: ContrastChoice) -> (OptionId, &'static str) {
    match value {
        ContrastChoice::FollowSystem => (OptionId("follow-system"), en::FOLLOW),
        ContrastChoice::AlwaysOn => (OptionId("always-on"), en::ALWAYS),
    }
}

#[cfg(test)]
mod tests;

mod panel;
pub use panel::*;
