//! Native measurements for the ordered groups supplied by Views.
pub(super) use menu::{Action, COUNT, SORTS};
pub(in super::super) use menu::{Intent, Part, Selection};
use pell_views::presentation::table_tools::menu;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Request {
    Toolbar,
    Keyboard,
    Cell { record: usize, column: usize },
    Row(usize),
    Heading(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line {
    Gap,
    Cells,
    Row,
    Column,
    Table,
    Command(Action),
    Sort,
    Size,
}

impl Line {
    pub(super) fn height(self) -> f32 {
        match self {
            Self::Gap => 10.,
            Self::Command(_) => 28.,
            Self::Sort | Self::Size => 32.,
            _ => 24.,
        }
    }
    pub(super) fn actions(&self, reset: bool) -> &[Action] {
        match self {
            Self::Command(action) => std::slice::from_ref(action),
            Self::Sort => &SORTS,
            Self::Size => menu::width_actions(reset),
            _ => &[],
        }
    }
}

impl From<menu::Line> for Line {
    fn from(line: menu::Line) -> Self {
        match line {
            menu::Line::Gap => Self::Gap,
            menu::Line::Cells => Self::Cells,
            menu::Line::Row => Self::Row,
            menu::Line::Column => Self::Column,
            menu::Line::Table => Self::Table,
            menu::Line::Command(action) => Self::Command(action),
            menu::Line::Sort => Self::Sort,
            menu::Line::Size => Self::Size,
        }
    }
}
