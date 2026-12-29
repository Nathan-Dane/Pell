//! Table controls. The grid owns the displayed projection.
//! Keep a draft across popover changes while a replacement is in flight.
use crate::{
    en::table_tools as en,
    icon::Icon,
    surface::table::{
        Direction, GridState, IndexKey, Order, OrderWork, Position, TableError, TablePane,
        TableState,
    },
    tool::Tool,
};
use std::ops::{Deref, DerefMut};

pub mod menu;
pub use en::structure;
pub use en::{
    ADD_COLUMN, ADD_ROW, CLEAR, COLUMNS, CONTAINS, EDIT_CELL, FILTER, FILTER_BY, GROUP, HINT, NONE,
    ORDER, ORDERS, PIN, SORT, SORT_BY, first, found, pin_note, sorted,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableTool {
    Header,
    Pins,
    Total,
    Compact,
    Sort,
    Filter,
}

impl TableTool {
    pub fn tool(self) -> Tool {
        match self {
            Self::Header => Tool::HeaderRow,
            Self::Pins => Tool::PinColumns,
            Self::Total => Tool::TotalRow,
            Self::Compact => Tool::CompactSpacing,
            Self::Sort => Tool::SortRows,
            Self::Filter => Tool::FilterRows,
        }
    }
}

pub struct Button {
    pub icon: Icon,
    pub tool: TableTool,
    pub name: String,
    pub active: bool,
    pub enabled: bool,
}

impl Button {
    fn new(tool: TableTool, active: bool, enabled: bool) -> Self {
        Self {
            tool,
            name: tool.tool().label().into(),
            icon: tool.tool().icon(),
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
) -> Result<[Button; 6], TableError> {
    use TableTool::*;
    let sort = grid.order().and_then(|order| order.sort);
    let filter = grid.order().and_then(|order| order.filter.as_ref());
    let sortable = grid.index().state() == TableState::Complete && grid.index().columns() > 0;
    let mut pins = Button::new(Pins, effective_pins > 0, grid.index().columns() > 0);
    if pins.active {
        pins.name = en::pins(effective_pins);
    }
    let mut sorting = Button::new(Sort, sort.is_some(), sortable);
    if let Some((column, direction)) = sort {
        sorting.name = en::sorted(&column_name(grid, column)?, direction);
        sorting.icon = match direction {
            Direction::Ascending => Icon::SortAscending,
            Direction::Descending => Icon::SortDescending,
        };
    }
    let mut filtering = Button::new(Filter, filter.is_some(), sortable);
    if let Some((column, _)) = filter {
        filtering.name = en::filtered(&column_name(grid, *column)?);
    }
    Ok([
        Button::new(Header, grid.header(), grid.index().records() > 0),
        pins,
        Button::new(
            Total,
            grid.total(),
            grid.total()
                || (grid.index().state() == TableState::Complete
                    && grid.index().records() > usize::from(grid.header())),
        ),
        Button::new(Compact, grid.compact(), true),
        sorting,
        filtering,
    ])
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
    let location = match grid.selection_count() {
        _ if rows == 0 => Some(en::NO_ROWS.into()),
        0 => None,
        1 => grid.selected.and_then(|(record, column)| {
            (column < columns).then(|| en::location(record, column + 1, grid.header()))
        }),
        count => Some(en::cells(count)),
    };
    Status {
        location,
        size: en::size(rows, columns),
    }
}

/// Only an explicit pin choice resets horizontal scrolling, including a re-selection.
fn pin<S: DerefMut<Target = TablePane>>(grid: &mut GridState<'_, S>, count: usize) {
    grid.set_requested_pins(count.min(grid.index().columns().saturating_sub(1)));
    grid.set_position(Position {
        x: 0.,
        ..grid.position
    });
}

pub enum Change {
    ToggleHeader,
    ToggleTotal,
    ToggleCompact,
    ToggleRowNumbers,
    Pin(usize),
    Sort(Option<Direction>),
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
        let order = grid.pending_order().or_else(|| grid.order());
        let sort = order.and_then(|order| order.sort);
        let filter = order.and_then(|order| order.filter.as_ref());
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

    /// Reapply a stale sort once. Pending requests already represent the next
    /// direction, even while the previous projection is still on screen.
    pub fn cycle_sort<S: DerefMut<Target = TablePane>>(
        &mut self,
        grid: &mut GridState<'_, S>,
        column: usize,
    ) -> Result<OrderWork, TableError> {
        let direction = grid.next_sort(column);
        self.set_sort(grid, column, direction)
    }

    /// Explicit heading/menu choice. Preserve the latest requested filter.
    pub fn set_sort<S: DerefMut<Target = TablePane>>(
        &mut self,
        grid: &mut GridState<'_, S>,
        column: usize,
        direction: Option<Direction>,
    ) -> Result<OrderWork, TableError> {
        if self.key != grid.index_key() {
            return Err(TableError::Stale);
        }
        if column >= grid.index().columns() {
            return Err(TableError::InvalidColumn);
        }
        let mut next = Self::new(grid);
        next.sort_column = column;
        next.direction = direction;
        let work = next.submit(grid)?;
        *self = next;
        Ok(work)
    }

    /// Reissue the combined draft only when a setting retired pending work.
    pub fn apply<S: DerefMut<Target = TablePane>>(
        &mut self,
        grid: &mut GridState<'_, S>,
        change: Change,
    ) -> Result<Option<OrderWork>, TableError> {
        if self.key != grid.index_key() {
            return Err(TableError::Stale);
        }
        let pending = grid.order_pending();
        match change {
            Change::ToggleTotal => grid.set_total(!grid.total()),
            Change::ToggleHeader => grid.set_header(!grid.header()),
            Change::ToggleCompact => grid.set_compact(!grid.compact()),
            Change::ToggleRowNumbers => grid.toggle_row_numbers(),
            Change::Pin(count) => pin(grid, count),
            Change::Sort(direction) => {
                self.direction = direction;
                return self.submit(grid).map(Some);
            }
        }
        if pending && !grid.order_pending() {
            return self.submit(grid).map(Some);
        }
        Ok(None)
    }

    /// Submit both choices together. Run OrderWork::run off thread and deliver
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
    fn header_sort_and_number_visibility_are_view_choices() -> Result<(), TableError> {
        let mut grid = synthetic(b"group,n\na,2\na,1\nb,3", COMMA)?;
        grid.set_selected(Some((0, 0)));
        assert_eq!(status(&grid).location.as_deref(), Some("Row 0 · Col 1"));
        assert!(grid.row_numbers());
        grid.toggle_row_numbers();
        grid.set_header(true);
        grid.set_selected(Some((1, 1)));
        assert_eq!(status(&grid).location.as_deref(), Some("Row 1 · Col 2"));
        let mut choices = Choices::new(&grid);
        choices.contains = "a".into();
        choices.filter_column = 0;
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        for (col, first) in [(1, 2), (1, 1), (1, 1), (0, 1), (1, 2)] {
            let reply = choices.cycle_sort(&mut grid, col)?.run(|| false)?;
            grid.accept_order(reply)?;
            assert_eq!(grid.display_rows(), 3);
            assert_eq!(grid.file_record(1), Some(first));
            assert!(!grid.row_numbers());
        }
        grid.toggle_row_numbers();
        assert!(grid.row_numbers());
        Ok(())
    }

    #[test]
    fn total_is_a_pane_toggle_and_leaves_pending_order_and_cursor_intact() -> Result<(), TableError>
    {
        let mut grid = small();
        let mut choices = Choices::new(&grid);
        choices.direction = Some(Direction::Descending);
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        let before = (grid.surface_key(), grid.position, grid.selected);
        assert!(choices.apply(&mut grid, Change::ToggleTotal)?.is_none());
        assert_eq!((grid.surface_key(), grid.position, grid.selected), before);
        assert!(grid.visible_total());
        grid.accept_order(reply)?;
        assert!(!grid.visible_total());
        let total = &read_only(&grid, 0)?[2];
        assert_eq!(total.name, "Total row");
        assert!(total.active && total.enabled);
        assert!(choices.apply(&mut grid, Change::ToggleTotal)?.is_none());
        assert!(!grid.total());
        let mut only = synthetic(b"heading", COMMA)?;
        only.set_header(true);
        assert!(!read_only(&only, 0)?[2].enabled);
        Ok(())
    }

    #[test]
    fn one_column_still_offers_the_row_number_switch() -> Result<(), TableError> {
        let mut grid = synthetic(b"one\ntwo", COMMA)?;
        assert_eq!(grid.index().columns(), 1);
        assert!(
            read_only(&grid, 0)?
                .iter()
                .any(|button| button.tool == TableTool::Pins && button.enabled)
        );
        let before = (grid.surface_key(), grid.position, grid.selected);
        let mut choices = Choices::new(&grid);
        assert!(
            choices
                .apply(&mut grid, Change::ToggleRowNumbers)?
                .is_none()
        );
        assert!(!grid.row_numbers());
        assert_eq!((grid.surface_key(), grid.position, grid.selected), before);
        Ok(())
    }

    #[test]
    fn read_only_tools_follow_the_pane_and_effective_pins() -> Result<(), TableError> {
        use TableTool::*;
        let mut grid = small();
        let buttons = read_only(&grid, 0)?;
        for (button, tool) in buttons.iter().zip([
            Tool::HeaderRow,
            Tool::PinColumns,
            Tool::TotalRow,
            Tool::CompactSpacing,
            Tool::SortRows,
            Tool::FilterRows,
        ]) {
            assert_eq!(button.tool.tool(), tool);
            assert_eq!(button.name, tool.label());
            assert_eq!(button.icon, tool.icon());
        }
        grid.set_compact(true);
        grid.set_total(true);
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
            [Header, Pins, Total, Compact, Sort, Filter]
        );
        assert!(tools.iter().all(|b| !b.name.is_empty()));
        assert!(tools.iter().all(|b| b.enabled));
        assert!(tools[..4].iter().all(|b| b.active));
        assert!(tools[4..].iter().all(|b| !b.active));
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
        let reply = choices
            .apply(&mut grid, Change::ToggleHeader)?
            .expect("replacement")
            .run(|| false)?;
        assert_eq!(grid.accept_order(combined), Err(TableError::Stale));
        grid.accept_order(reply)?;
        let tools = read_only(&grid, 0)?;
        assert_eq!(tools[4].icon, Icon::SortAscending);
        assert_eq!(tools[4].name, "Sorted by Count, ascending");
        assert_eq!(tools[5].name, "Filtered by Pot");
        assert_eq!(status(&grid).location.as_deref(), Some("Row 1 · Col 2"));
        assert_eq!(status(&grid).size, "5 × 3");
        let mut choices = Choices::new(&grid);
        choices.direction = None;
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert_eq!(status(&grid).location.as_deref(), Some("Row 1 · Col 2"));
        assert_eq!(grid.display_rows(), 5);
        let mut other = small();
        assert!(matches!(
            choices.apply(&mut other, Change::ToggleCompact),
            Err(TableError::Stale)
        ));
        assert!(!other.compact());
        assert!(matches!(
            choices.cycle_sort(&mut other, 0),
            Err(TableError::Stale)
        ));
        assert!(!other.order_pending());
        assert!(matches!(choices.submit(&mut other), Err(TableError::Stale)));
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
        let filter = &read_only(&grid, 0)?[5];
        assert!(filter.enabled && filter.active);
        assert_eq!(filter.name, "Filtered by Column 2");
        choices.contains.clear();
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert_eq!(grid.selected, Some((0, 1)));
        assert!(!grid.moves_locked());

        let empty = synthetic(b"", COMMA)?;
        let tools = read_only(&empty, 0)?;
        assert!(
            !tools[0].enabled
                && !tools[1].enabled
                && !tools[2].enabled
                && !tools[4].enabled
                && !tools[5].enabled
        );
        assert_eq!(status(&empty).size, "0 × 0");
        Ok(())
    }
}
