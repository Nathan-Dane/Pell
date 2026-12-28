//! Resolve menu targets against the live pane before capturing a command.
use super::*;
use menu::{Part, Request, Selection};
use pell_views::surface::table::RangeMode;

impl Scene {
    pub(super) fn select_menu_target(
        &mut self,
        g: &mut Grid<'_, '_>,
        request: Request,
    ) -> Option<Selection> {
        let width = g.index().columns();
        if width == 0 {
            return None;
        }
        let mut part = match request {
            Request::Cell { record, column } => {
                if column >= width {
                    return None;
                }
                if !g.selection().contains(g.display_row(record)?, column) {
                    g.set_selected(Some((record, column)));
                }
                Part::Cell
            }
            Request::Row(record) => {
                if !target_row(g, record) {
                    return None;
                }
                Part::Row
            }
            Request::Heading(col) => {
                if col >= width {
                    return None;
                }
                let row = g.header().then_some(0);
                if row.is_some() {
                    g.set_selected(Some((0, col)));
                } else {
                    self.last_cell = g.selected.or(self.last_cell);
                    g.set_selected(None);
                }
                return Some(Selection {
                    part: Part::Heading,
                    row,
                    col,
                    count: usize::from(row.is_some()),
                    filled: false,
                });
            }
            Request::Keyboard => Part::Cell,
            Request::Toolbar => {
                let cell = g
                    .selected
                    .or(self.last_cell)
                    .filter(|&(r, c)| c < width && g.display_row(r).is_some())
                    .or_else(|| g.file_record(0).map(|r| (r, 0)));
                g.set_selected(cell);
                g.reveal_selected();
                Part::Toolbar
            }
        };
        let selected = g.selection();
        let count = selected.count();
        let (row, col) = match g.selected {
            Some((r, c)) if c < width && g.display_row(r).is_some() => (Some(r), c),
            _ if part == Part::Toolbar => (None, 0),
            _ => return None,
        };
        if part == Part::Cell {
            part = if count > 1 {
                if selected
                    .bounds()
                    .is_some_and(|b| b.rows.len() == 1 && count == width)
                {
                    Part::Row
                } else {
                    Part::Many
                }
            } else if g.header() && row == Some(0) {
                Part::Heading
            } else {
                Part::Cell
            };
        }
        // The background impact scan enables destructive clipboard commands.
        Some(Selection {
            part,
            row,
            col,
            count,
            filled: false,
        })
    }
}

// A row command must target the clicked file record, even inside a range.
fn target_row(g: &mut Grid<'_, '_>, record: usize) -> bool {
    g.display_row(record)
        .is_some_and(|row| g.select_row(row, RangeMode::Replace))
}

#[test]
fn row_menu_replaces_an_existing_range_with_the_clicked_record() {
    let mut sessions = crate::gallery::table::sample(Default::default());
    let mut g = grid(&mut sessions).expect("sample");
    g.set_selected(Some((1, 0)));
    g.select_all_data();
    assert!(target_row(&mut g, 3));
    assert_eq!(g.selected, Some((3, 0)));
    assert_eq!(g.selection_count(), g.index().columns());
    assert!(!target_row(&mut g, usize::MAX));
}
