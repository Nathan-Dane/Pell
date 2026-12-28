use self::Action::*;
use super::{Direction, text};
use crate::icon::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Request {
    Toolbar,
    Keyboard,
    Cell { record: usize, column: usize },
    Row(usize),
    Heading(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Part {
    Toolbar,
    Cell,
    Many,
    Row,
    Heading,
}

pub(in super::super) struct Selection {
    pub part: Part,
    pub row: Option<usize>,
    pub col: usize,
    pub count: usize,
    pub filled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Intent {
    Cut,
    Copy,
    Paste,
    Clear,
    Rename(usize),
    Order(usize, Option<Direction>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Cut,
    Copy,
    Paste,
    Clear,
    Above,
    Below,
    DeleteRow,
    Rename,
    FileOrder,
    Ascending,
    Descending,
    Reset,
    Minus,
    Width,
    Plus,
    Fit,
    Left,
    Right,
    DeleteColumn,
    ResetAll,
}
pub(super) const SORTS: [Action; 3] = [FileOrder, Ascending, Descending];
pub(super) const COUNT: usize = ResetAll as usize + 1;

impl Action {
    pub(super) fn row(self) -> bool {
        matches!(self, Above | Below | DeleteRow)
    }
    pub(super) fn deletion(self) -> bool {
        matches!(self, DeleteRow | DeleteColumn)
    }
    pub(super) fn clip(self) -> bool {
        matches!(self, Cut | Copy | Paste | Clear)
    }
    pub(super) fn intent(self, col: usize) -> Option<Intent> {
        Some(match self {
            Cut => Intent::Cut,
            Copy => Intent::Copy,
            Paste => Intent::Paste,
            Clear => Intent::Clear,
            Rename => Intent::Rename(col),
            FileOrder => Intent::Order(col, None),
            Ascending => Intent::Order(col, Some(Direction::Ascending)),
            Descending => Intent::Order(col, Some(Direction::Descending)),
            _ => return None,
        })
    }
    pub(super) fn label(self) -> (&'static str, Icon) {
        use pell_views::presentation::table_tools::{CLEAR, ORDERS};
        match self {
            Cut => (text::CUT, Icon::CellCut),
            Copy => (text::COPY, Icon::CellCopy),
            Paste => (text::PASTE, Icon::CellPaste),
            Clear => (CLEAR, Icon::CellClear),
            Above => (text::ABOVE, Icon::AddAbove),
            Below => (text::BELOW, Icon::AddBelow),
            Left => (text::LEFT, Icon::AddLeft),
            Right => (text::RIGHT, Icon::AddRight),
            DeleteRow => (text::REMOVE_ROW, Icon::TableDelete),
            DeleteColumn => (text::REMOVE_COLUMN, Icon::TableDelete),
            Rename => (text::RENAME, Icon::RenameColumn),
            FileOrder => (ORDERS[0], Icon::FileOrder),
            Ascending => (ORDERS[1], Icon::OrderUp),
            Descending => (ORDERS[2], Icon::OrderDown),
            Minus => (text::DECREASE, Icon::Narrower),
            Plus => (text::INCREASE, Icon::Wider),
            Reset => (text::RESET, Icon::ResetWidth),
            Width => (text::WIDTH, Icon::ColumnWidth),
            Fit => (text::FIT, Icon::FitColumn),
            ResetAll => (text::RESET_ALL, Icon::ResetWidth),
        }
    }
    pub(super) fn shortcut(self) -> &'static str {
        match self {
            Cut => text::CUT_KEY,
            Copy => text::COPY_KEY,
            Paste => text::PASTE_KEY,
            Clear => text::CLEAR_KEY,
            _ => "",
        }
    }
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
    pub(super) fn actions(self, reset: bool) -> &'static [Action] {
        match self {
            Self::Sort => &SORTS,
            Self::Size if reset => &[Reset, Minus, Width, Plus],
            Self::Size => &[Minus, Width, Plus],
            _ => &[],
        }
    }
}

impl Selection {
    pub(super) fn lines(&self, editable: bool, header: bool, sized: usize) -> Vec<Line> {
        use Line::{Cells, Column, Command, Gap, Row, Size, Table};
        use Part::{Cell, Heading, Many, Toolbar};
        let mut lines = Vec::new();
        let edit = editable || self.part == Toolbar;
        if matches!(self.part, Cell | Many | Part::Row) {
            if self.part == Many {
                lines.push(Cells);
            }
            if edit {
                lines.extend([Cut, Copy, Paste, Clear].map(Command));
            } else {
                lines.push(Command(Copy));
            }
        }
        if self.row.is_some() && edit && matches!(self.part, Cell | Part::Row | Toolbar) {
            lines.extend([Row, Command(Above), Command(Below), Command(DeleteRow)]);
        }
        if matches!(self.part, Heading | Toolbar) || self.part == Cell && edit {
            lines.push(Column);
            if self.part == Heading && header && edit {
                lines.extend([Command(Rename), Gap]);
            }
            if self.part != Cell {
                lines.extend([Line::Sort, Size, Command(Fit)]);
            }
            if edit {
                if self.part == Heading {
                    lines.push(Gap);
                }
                lines.extend([Command(Left), Command(Right)]);
                if self.part == Heading {
                    lines.push(Gap);
                }
                lines.push(Command(DeleteColumn));
            }
        }
        if self.part == Toolbar && sized > 0 || self.part == Heading && sized > 1 {
            lines.extend([Table, Command(ResetAll)]);
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Line::{Command as Cmd, Size, Sort as Order};

    fn target(part: Part) -> Selection {
        Selection {
            part,
            row: Some(3),
            col: 1,
            count: 4,
            filled: true,
        }
    }

    #[test]
    fn selection_and_row_have_distinct_scopes() {
        let mut clips = vec![Cmd(Cut), Cmd(Copy), Cmd(Paste), Cmd(Clear)];
        let mut many = vec![Line::Cells];
        many.extend(clips.iter().copied());
        assert_eq!(target(Part::Many).lines(true, true, 2), many);
        clips.extend([Line::Row, Cmd(Above), Cmd(Below), Cmd(DeleteRow)]);
        assert_eq!(target(Part::Row).lines(true, true, 2), clips);
        clips.extend([Line::Column, Cmd(Left), Cmd(Right), Cmd(DeleteColumn)]);
        assert_eq!(target(Part::Cell).lines(true, true, 2), clips);
    }
    #[test]
    fn inspection_only_exposes_applicable_context_commands() {
        for part in [Part::Cell, Part::Row] {
            assert_eq!(target(part).lines(false, true, 1), [Cmd(Copy)]);
        }
        assert_eq!(
            target(Part::Many).lines(false, true, 1),
            [Line::Cells, Cmd(Copy)]
        );
        assert_eq!(
            target(Part::Heading).lines(false, true, 1),
            [Line::Column, Order, Size, Cmd(Fit)]
        );
    }
    #[test]
    fn only_a_real_heading_can_be_renamed_and_reset_depends_on_scope() {
        let heading = target(Part::Heading);
        assert!(!heading.lines(true, false, 2).contains(&Cmd(Rename)));
        assert!(heading.lines(true, true, 0).contains(&Cmd(Rename)));
        assert!(!heading.lines(true, true, 1).contains(&Cmd(ResetAll)));
        assert!(heading.lines(false, true, 2).contains(&Cmd(ResetAll)));
        let bar = target(Part::Toolbar).lines(true, true, 1);
        assert!(bar.contains(&Cmd(ResetAll)));
        assert!(bar.contains(&Cmd(DeleteRow)) && bar.contains(&Cmd(DeleteColumn)));
        assert!(!bar.contains(&Cmd(Copy)) && !bar.contains(&Cmd(Rename)));
    }
    #[test]
    fn orders_use_the_clicked_column_and_file_order_is_explicit() {
        assert_eq!(FileOrder.intent(7), Some(Intent::Order(7, None)));
        assert_eq!(
            Descending.intent(7),
            Some(Intent::Order(7, Some(Direction::Descending)))
        );
        assert_eq!(Rename.intent(7), Some(Intent::Rename(7)));
    }
}
