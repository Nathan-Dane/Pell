//! Ordered table commands and their live availability. The host resolves
//! pointer targets and rechecks the current grid before dispatching a command.
use self::Action::*;
use super::{Direction, GridState, Icon, TablePane, TableState, structure as text};
use crate::surface::table::Impact;
use std::ops::Deref;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Toolbar,
    Cell,
    Many,
    Row,
    Heading,
}

pub struct Selection {
    pub part: Part,
    pub row: Option<usize>,
    pub col: usize,
    pub count: usize,
    pub filled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Cut,
    Copy,
    Paste,
    Clear,
    Rename(usize),
    Order(usize, Option<Direction>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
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
pub const SORTS: [Action; 3] = [FileOrder, Ascending, Descending];
pub const COUNT: usize = ResetAll as usize + 1;

impl Action {
    pub fn row(self) -> bool {
        matches!(self, Above | Below | DeleteRow)
    }
    pub fn deletion(self) -> bool {
        matches!(self, DeleteRow | DeleteColumn)
    }
    pub fn clip(self) -> bool {
        matches!(self, Cut | Copy | Paste | Clear)
    }
    pub fn intent(self, col: usize) -> Option<Intent> {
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
    pub fn label(self) -> (&'static str, Icon) {
        use super::{CLEAR, ORDERS};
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
    pub fn shortcut(self) -> &'static str {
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
pub enum Line {
    Gap,
    Cells,
    Row,
    Column,
    Table,
    Command(Action),
    Sort,
    Size,
}

pub fn width_actions(reset: bool) -> &'static [Action] {
    if reset {
        &[Reset, Minus, Width, Plus]
    } else {
        &[Minus, Width, Plus]
    }
}

impl Selection {
    pub fn lines(&self, editable: bool, header: bool, sized: usize) -> Vec<Line> {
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

impl Selection {
    pub fn order(&self, sort: Option<(usize, Direction)>) -> Option<Action> {
        match sort {
            None => Some(FileOrder),
            Some((c, _)) if c != self.col => None,
            Some((_, Direction::Ascending)) => Some(Ascending),
            Some((_, Direction::Descending)) => Some(Descending),
        }
    }
}

/// Width bounds come from the renderer. Editing and sorting authority come
/// from the live pane, independently of whether it is an inspection.
pub struct Availability<'a> {
    pub target: &'a Selection,
    pub editable: bool,
    pub impact: Option<Impact>,
    pub minimum: bool,
    pub maximum: bool,
}

impl Availability<'_> {
    pub fn stops<S: Deref<Target = TablePane>>(
        &self,
        grid: &GridState<'_, S>,
        actions: impl Iterator<Item = Action>,
    ) -> Vec<Action> {
        let radio = self
            .target
            .order(grid.order().and_then(|o| o.sort))
            .unwrap_or(FileOrder);
        actions
            .filter(|&action| {
                (!SORTS.contains(&action) || action == radio) && self.reason(action, grid).is_none()
            })
            .collect()
    }

    pub fn reason<S: Deref<Target = TablePane>>(
        &self,
        a: Action,
        g: &GridState<'_, S>,
    ) -> Option<&'static str> {
        if a == Minus && self.minimum {
            return Some(text::MIN_WIDTH);
        }
        if a == Plus && self.maximum {
            return Some(text::MAX_WIDTH);
        }
        if matches!(a, Copy | Width | Plus | Minus | Reset | Fit | ResetAll) {
            return None;
        }
        if SORTS.contains(&a) {
            return (g.index().state() != TableState::Complete).then_some(text::READ_ONLY);
        }
        if !self.editable || g.edits_locked() {
            return Some(text::READ_ONLY);
        }
        if matches!(a, Cut | Clear) && !self.target.filled {
            return Some(text::EMPTY);
        }
        if matches!(a, Above | DeleteRow) && g.header() && self.target.row == Some(0) {
            return Some(text::HEADER);
        }
        if a == DeleteRow && g.index().records() == 1 {
            return Some(text::ONLY_ROW);
        }
        if a == DeleteColumn && g.index().columns() == 1 {
            return Some(text::ONLY_COLUMN);
        }
        if a.deletion() && self.impact.is_none() {
            return Some(text::CHECKING);
        }
        None
    }
}

impl Action {
    /// A nonzero total requires confirmation. Hidden records count toward
    /// the column total but are also disclosed separately in the prompt.
    pub fn counts(self, impact: Option<Impact>) -> (usize, usize) {
        let n = impact.unwrap_or_default();
        match self {
            DeleteRow => (n.row, 0),
            DeleteColumn => (n.column, n.hidden),
            _ => (0, 0),
        }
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

    use crate::presentation::{
        gallery_table::{COMMA, synthetic},
        table_tools::Choices,
    };
    use crate::surface::table::TableError;

    fn available(target: &Selection) -> Availability<'_> {
        Availability {
            target,
            editable: true,
            impact: None,
            minimum: false,
            maximum: false,
        }
    }

    #[test]
    fn protected_targets_take_precedence_over_pending_impact() -> Result<(), TableError> {
        let mut grid = synthetic(b"only", COMMA)?;
        let mut cell = target(Part::Cell);
        cell.row = Some(0);
        cell.col = 0;
        cell.filled = false;
        let menu = available(&cell);
        assert_eq!(menu.reason(DeleteRow, &grid), Some(text::ONLY_ROW));
        assert_eq!(menu.reason(DeleteColumn, &grid), Some(text::ONLY_COLUMN));
        for action in [Cut, Clear] {
            assert_eq!(menu.reason(action, &grid), Some(text::EMPTY));
        }
        grid.set_header(true);
        assert_eq!(menu.reason(Above, &grid), Some(text::HEADER));
        assert_eq!(menu.reason(DeleteRow, &grid), Some(text::HEADER));
        assert_eq!(menu.reason(Below, &grid), None);
        Ok(())
    }

    #[test]
    fn pending_deletion_and_hidden_values_share_the_confirmation_counts() -> Result<(), TableError>
    {
        let grid = synthetic(b"a,b\nc,d\ne,f\ng,h", COMMA)?;
        let cell = target(Part::Cell);
        let mut menu = available(&cell);
        for action in [DeleteRow, DeleteColumn] {
            assert_eq!(menu.reason(action, &grid), Some(text::CHECKING));
        }
        menu.impact = Some(Impact {
            row: 2,
            column: 4,
            hidden: 3,
            selection_filled: true,
        });
        assert_eq!(DeleteRow.counts(menu.impact), (2, 0));
        assert_eq!(DeleteColumn.counts(menu.impact), (4, 3));
        assert_eq!(DeleteColumn.counts(Some(Impact::default())), (0, 0));
        assert_eq!(menu.reason(DeleteColumn, &grid), None);
        Ok(())
    }

    #[test]
    fn inspection_and_stopped_input_skip_disabled_keyboard_stops() -> Result<(), TableError> {
        let grid = synthetic(b"a,b\nc,d", COMMA)?;
        let stopped = synthetic(b"a,b\n\"unfinished", COMMA)?;
        let bar = target(Part::Toolbar);
        let mut menu = available(&bar);
        menu.editable = false;
        menu.minimum = true;
        let actions = [
            Above,
            Copy,
            DeleteColumn,
            FileOrder,
            Ascending,
            Descending,
            Minus,
            Width,
            Plus,
            Fit,
        ];
        assert_eq!(
            menu.stops(&grid, actions.into_iter()),
            [Copy, FileOrder, Width, Plus, Fit]
        );
        assert_eq!(menu.reason(Above, &grid), Some(text::READ_ONLY));
        assert_eq!(menu.reason(Minus, &grid), Some(text::MIN_WIDTH));
        menu.editable = true;
        menu.minimum = false;
        menu.maximum = true;
        assert_eq!(menu.reason(Plus, &stopped), Some(text::MAX_WIDTH));
        let stops = menu.stops(&stopped, actions.into_iter());
        assert_eq!(stops, [Copy, Minus, Width, Fit]);
        for action in actions {
            assert_eq!(
                stops.contains(&action),
                menu.reason(action, &stopped).is_none()
            );
        }
        Ok(())
    }

    #[test]
    fn pending_sort_locks_edits_and_selected_order_has_one_stop() -> Result<(), TableError> {
        let mut grid = synthetic(b"a,b\nc,d", COMMA)?;
        let heading = target(Part::Heading);
        let menu = available(&heading);
        let mut choices = Choices::new(&grid);
        for (col, direction, stop) in [
            (1, Direction::Descending, Descending),
            (1, Direction::Ascending, Ascending),
            (0, Direction::Ascending, FileOrder),
        ] {
            let job = choices.set_sort(&mut grid, col, Some(direction))?;
            assert_eq!(menu.reason(Rename, &grid), Some(text::READ_ONLY));
            assert_eq!(menu.reason(Ascending, &grid), None);
            grid.accept_order(job.run(|| false)?)?;
            assert_eq!(menu.reason(Rename, &grid), None);
            assert_eq!(menu.stops(&grid, SORTS.into_iter()), [stop]);
        }
        assert_eq!(heading.order(Some((0, Direction::Ascending))), None);
        Ok(())
    }
}
