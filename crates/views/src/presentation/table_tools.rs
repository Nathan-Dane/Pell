//! Table controls. The grid owns the displayed projection.
//! Keep a draft across popover changes while a replacement is in flight.
use super::{Content, Intent, Presentation};
use crate::{
    en::table_tools as en,
    surface::table::{
        Direction, GridState, IndexKey, Order, OrderWork, Position, TableError, TablePane,
        TableState,
    },
    tool::Tool,
};
use std::ops::{Deref, DerefMut};

pub use en::{
    CLEAR, COLUMNS, CONTAINS, CSV, FILTER, FILTER_BY, GROUP, HINT, NONE, ORDER, ORDERS, PIN, SORT,
    SORT_BY, first, found, pin_note,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableTool {
    Header,
    Pins,
    Compact,
    Sort,
    Filter,
    Undo,
    Redo,
    Save,
    SaveAs,
}

impl TableTool {
    /// Send the displayed intent to Presenter::activate for revalidation.
    pub fn history_intent(self, presentation: &Presentation) -> Option<Intent> {
        let Content::Source { redo, .. } = &presentation.content else {
            return None;
        };
        match self {
            Self::Undo => presentation.undo.activation,
            Self::Redo => redo.activation,
            _ => None,
        }
    }
}

pub struct Button {
    pub tool: TableTool,
    pub name: String,
    pub active: bool,
    pub enabled: bool,
}

impl Button {
    fn new(tool: TableTool, name: impl Into<String>, active: bool, enabled: bool) -> Self {
        Self {
            tool,
            name: name.into(),
            active,
            enabled,
        }
    }
}

/// Pass the layout's effective pin count. Narrowing the viewport must never
/// overwrite the pane's request. Names describe the frame still on screen.
pub fn read_only<S: Deref<Target = TablePane>>(
    grid: &GridState<'_, S>,
    effective_pins: usize,
) -> Result<[Button; 9], TableError> {
    use TableTool::*;
    let sort = grid.order().and_then(|order| order.sort);
    let filter = grid.order().and_then(|order| order.filter.as_ref());
    let sortable = grid.index().state() == TableState::Complete && grid.index().columns() > 0;
    let sort_name = match sort {
        Some((column, direction)) => en::sorted(&column_name(grid, column)?, direction),
        None => en::SORT.into(),
    };
    let filter_name = match filter {
        Some((column, _)) => en::filtered(&column_name(grid, *column)?),
        None => en::FILTER.into(),
    };
    Ok([
        Button::new(
            Header,
            en::HEADER,
            grid.header(),
            grid.index().records() > 0,
        ),
        Button::new(
            Pins,
            en::pins(effective_pins),
            effective_pins > 0,
            grid.index().columns() > 1,
        ),
        Button::new(Compact, en::COMPACT, grid.compact(), true),
        Button::new(Sort, sort_name, sort.is_some(), sortable),
        Button::new(Filter, filter_name, filter.is_some(), sortable),
        Button::new(Undo, Tool::Undo.label(), false, false),
        Button::new(Redo, Tool::Redo.label(), false, false),
        Button::new(Save, Tool::Save.label(), false, false),
        Button::new(SaveAs, Tool::SaveAs.label(), false, false),
    ])
}

/// Use the presentation from the same frame as the grid. File controls stay disabled.
pub fn with_history<S: Deref<Target = TablePane>>(
    grid: &GridState<'_, S>,
    effective_pins: usize,
    presentation: &Presentation,
) -> Result<[Button; 9], TableError> {
    let mut buttons = read_only(grid, effective_pins)?;
    for button in &mut buttons {
        if matches!(button.tool, TableTool::Undo | TableTool::Redo) {
            button.enabled = button.tool.history_intent(presentation).is_some();
        }
    }
    Ok(buttons)
}

pub fn column_name<S: Deref<Target = TablePane>>(
    grid: &GridState<'_, S>,
    column: usize,
) -> Result<String, TableError> {
    if column >= grid.index().columns() {
        return Err(TableError::InvalidColumn);
    }
    if grid.header() {
        let header = grid.visible(grid.surface_key(), 0..1, column..column + 1)?;
        if let Some(cell) = header
            .cells
            .into_iter()
            .next()
            .filter(|cell| !cell.value.is_empty())
        {
            return Ok(cell.value);
        }
    }
    Ok(en::column(column + 1))
}

pub struct Status {
    /// Absent until a cell is selected in a nonempty grid.
    pub location: Option<String>,
    pub size: String,
}

pub fn status<S: Deref<Target = TablePane>>(grid: &GridState<'_, S>) -> Status {
    let rows = grid.display_rows();
    let columns = grid.index().columns();
    let location = if rows == 0 {
        Some(en::NO_ROWS.into())
    } else {
        grid.selected.and_then(|(record, column)| {
            let row = grid.display_row(record)?;
            (column < columns).then(|| en::location(row + 1, column + 1))
        })
    };
    Status {
        location,
        size: en::size(rows, columns),
    }
}

/// Only an explicit pin choice resets horizontal scrolling, including a re-selection.
pub fn pin<S: DerefMut<Target = TablePane>>(grid: &mut GridState<'_, S>, count: usize) {
    grid.set_requested_pins(count.min(grid.index().columns().saturating_sub(1)));
    grid.set_position(Position {
        x: 0.,
        ..grid.position
    });
}

/// Uncommitted popover values for one index. Discard on pane replacement or
/// after accepting the latest reply. An empty filter and None mean file order
/// when both are set, but each retains its own column while editing.
pub struct Choices {
    key: IndexKey,
    pub sort_column: usize,
    pub direction: Option<Direction>,
    pub filter_column: usize,
    pub contains: String,
}

impl Choices {
    pub fn new<S: Deref<Target = TablePane>>(grid: &GridState<'_, S>) -> Self {
        let sort = grid.order().and_then(|order| order.sort);
        let filter = grid.order().and_then(|order| order.filter.as_ref());
        let selected = selected_column(grid);
        Self {
            key: grid.index_key(),
            sort_column: sort.map_or(selected, |(column, _)| column),
            direction: sort.map(|(_, direction)| direction),
            filter_column: filter.map_or(selected, |(column, _)| *column),
            contains: filter.map_or_else(String::new, |(_, text)| text.clone()),
        }
    }

    /// Re-seed only the inactive tool being opened, even during pending work.
    pub fn open<S: Deref<Target = TablePane>>(&mut self, grid: &GridState<'_, S>, tool: TableTool) {
        match tool {
            TableTool::Sort if self.direction.is_none() => self.sort_column = selected_column(grid),
            TableTool::Filter if self.contains.is_empty() => {
                self.filter_column = selected_column(grid)
            }
            _ => {}
        }
    }

    /// Submit both choices together. Repeat after a settings change retires
    /// outstanding work. Run OrderWork::run off thread and deliver the reply
    /// through GridState::accept_order, which rejects superseded requests.
    pub fn submit<S: DerefMut<Target = TablePane>>(
        &self,
        grid: &mut GridState<'_, S>,
    ) -> Result<OrderWork, TableError> {
        if self.key != grid.index_key() {
            return Err(TableError::Stale);
        }
        grid.start_order(Order {
            sort: self
                .direction
                .map(|direction| (self.sort_column, direction)),
            filter: (!self.contains.is_empty())
                .then(|| (self.filter_column, self.contains.clone())),
        })
    }
}

fn selected_column<S: Deref<Target = TablePane>>(grid: &GridState<'_, S>) -> usize {
    grid.selected.map_or(0, |(_, column)| column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::gallery_table::{COMMA, small, synthetic};

    #[test]
    fn read_only_tools_follow_the_pane_and_effective_pins() -> Result<(), TableError> {
        use TableTool::*;
        let mut grid = small();
        grid.set_compact(true);
        grid.set_header(true);
        grid.set_position(Position {
            record: 3,
            offset: 2.,
            x: 90.,
        });
        pin(&mut grid, 2);
        assert_eq!(
            grid.position,
            Position {
                record: 3,
                offset: 2.,
                x: 0.
            }
        );
        let tools = read_only(&grid, 1)?;
        assert_eq!(
            tools.each_ref().map(|b| b.tool),
            [
                Header, Pins, Compact, Sort, Filter, Undo, Redo, Save, SaveAs
            ]
        );
        assert!(tools.iter().all(|b| !b.name.is_empty()));
        assert!(tools[..5].iter().all(|b| b.enabled));
        assert!(tools[..3].iter().all(|b| b.active));
        assert!(tools[5..].iter().all(|b| !b.enabled && !b.active));
        assert_eq!(tools[1].name, "Pinned first column");
        assert!(!read_only(&grid, 0)?[1].active);
        assert_eq!(grid.requested_pins(), 2);
        Ok(())
    }

    #[test]
    fn pending_choices_survive_each_other_and_settings_but_replies_expire() -> Result<(), TableError>
    {
        let mut grid = small();
        grid.set_selected(Some((1, 2)));
        let mut choices = Choices::new(&grid);
        choices.direction = Some(Direction::Ascending);
        let old = choices.submit(&mut grid)?.run(|| false)?;
        grid.set_selected(Some((1, 1)));
        choices.open(&grid, TableTool::Sort);
        choices.open(&grid, TableTool::Filter);
        choices.contains = "Clay".into();
        let combined = choices.submit(&mut grid)?.run(|| false)?;
        assert_eq!(grid.accept_order(old), Err(TableError::Stale));
        assert!(grid.order_pending());
        grid.set_header(true);
        assert!(!grid.order_pending());
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        assert_eq!(grid.accept_order(combined), Err(TableError::Stale));
        grid.accept_order(reply)?;
        let tools = read_only(&grid, 0)?;
        assert_eq!(tools[3].name, "Sorted by Count, ascending");
        assert_eq!(tools[4].name, "Filtered by Pot");
        assert_eq!(status(&grid).location.as_deref(), Some("Row 4 · Col 2"));
        assert_eq!(status(&grid).size, "5 × 3");
        let mut choices = Choices::new(&grid);
        choices.direction = None;
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert_eq!(status(&grid).location.as_deref(), Some("Row 2 · Col 2"));
        assert_eq!(grid.display_rows(), 5);
        assert!(matches!(
            choices.submit(&mut small()),
            Err(TableError::Stale)
        ));
        Ok(())
    }

    #[test]
    fn no_matches_can_be_cleared_even_without_a_selection() -> Result<(), TableError> {
        let mut grid = small();
        grid.set_selected(Some((1, 1)));
        let mut choices = Choices::new(&grid);
        choices.contains = "absent".into();
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert_eq!(grid.selected, None);
        assert_eq!(status(&grid).location.as_deref(), Some("No rows"));
        assert_eq!(status(&grid).size, "0 × 3");
        let filter = &read_only(&grid, 0)?[4];
        assert!(filter.enabled && filter.active);
        assert_eq!(filter.name, "Filtered by Column 2");
        choices.contains.clear();
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert_eq!(grid.selected, Some((0, 1)));
        assert!(!grid.moves_locked());

        let empty = synthetic(b"", COMMA)?;
        let tools = read_only(&empty, 0)?;
        assert!(!tools[0].enabled && !tools[1].enabled && !tools[3].enabled && !tools[4].enabled);
        assert_eq!(status(&empty).size, "0 × 0");
        Ok(())
    }
}
