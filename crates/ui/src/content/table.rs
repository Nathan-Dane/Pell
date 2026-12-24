//! Native measurement and rendering for a retained grid.
mod controls;
pub(crate) use controls::{Rebuild, Scene, grid};
mod motion;
mod paint;
pub(crate) use motion::Motion;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::scrolling_renderer;
pub(crate) mod tools;

use crate::Palette;
use gpui::{Div, Font, FontFeatures, FontWeight, Role, Stateful, Window, div, prelude::*, px};
use pell_design::table::{
    Automatic, Bounds, Cell as DisplayCell, Hit, Layout, Movement, Scroll, Viewport,
};
use pell_views::surface::{
    SurfaceKey,
    table::{
        Cell, CellKind, GridState, IndexKey, Position, TableError, TablePane, TableState,
        Window as Cells,
    },
};
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, LazyLock};

static TABULAR: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

#[derive(Default)]
pub(crate) struct Renderer {
    widths: Option<Widths>,
    frame: Option<PaintedFrame>,
    pins: (usize, usize),
}

struct PaintedFrame {
    displaced: bool,
    key: SurfaceKey,
    geometry: Frame,
    position: Position,
    row_height: f32,
}

struct Widths {
    key: IndexKey,
    font: Font,
    columns: Automatic,
}

pub(crate) struct Area<'a> {
    pub width: f32,
    pub height: f32,
    pub usable: Bounds,
    pub motion: &'a mut Motion,
    pub passive: bool,
    pub movable: bool,
}

struct Frame {
    view: Viewport,
    scale: f32,
    usable: Bounds,
}

impl Frame {
    fn layout<'a>(&self, columns: &'a Automatic, scroll: Scroll) -> Layout<'a> {
        columns.layout(self.view, scroll, self.usable, self.scale)
    }
}

fn complete_records(
    grid: &GridState<'_, impl Deref<Target = TablePane>>,
    sample: &Cells,
) -> Option<usize> {
    let count = grid.index().records();
    (sample.key == grid.surface_key()
        && grid.index().state() == TableState::Complete
        && grid.order().is_none_or(|order| order.filter.is_none())
        && sample.records == (0..count)
        && sample.columns == (0..grid.index().columns())
        && sample.cells.len() == count * sample.columns.len()
        && sample.cells.iter().all(|cell| !cell.clipped()))
    .then_some(count)
}

const TURN: &str = "↵";
const TURN_GAP: f32 = 7.;

fn preview_width(cell: &Cell, measure: impl Fn(&str) -> f32) -> f32 {
    let width = measure(cell.preview());
    if cell.kind == CellKind::Multiline {
        width + TURN_GAP + measure(TURN)
    } else {
        width
    }
}

impl Widths {
    fn matches(&self, grid: &GridState<'_, impl Deref<Target = TablePane>>, font: &Font) -> bool {
        self.key == grid.index_key() && &self.font == font
    }

    fn measure(
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        window: &Window,
        font: Font,
    ) -> Result<Self, TableError> {
        let key = grid.index_key();
        let sample = grid.width_sample(grid.surface_key())?;
        let records = complete_records(grid, &sample);
        let mut widths = vec![48_f32; grid.index().columns()];
        let sizes: &[f32] = if records.is_some_and(|n| n <= 64) {
            &[11.7, 13., 16., 19.5]
        } else {
            &[13.]
        };
        for row in sample.records.clone() {
            for column in sample.columns.clone() {
                let cell = sample.cell(row, column).ok_or(TableError::Incomplete)?;
                if cell.value.is_empty() {
                    continue;
                }
                for &size in sizes {
                    let width = preview_width(cell, |text| {
                        if text.is_empty() {
                            return 0.;
                        }
                        let mut run = window.text_style().to_run(text.len());
                        run.font = font.clone();
                        // Reserve the first record at header weight in either mode.
                        if sample.file_record(row) == Some(0) {
                            run.font.weight = FontWeight::SEMIBOLD;
                        }
                        let line = window.text_system().shape_line(
                            text.to_owned().into(),
                            px(size),
                            &[run],
                            None,
                        );
                        line.width.as_f32() * 13. / size
                    });
                    widths[column] = widths[column].max(width.ceil() + 26.);
                }
            }
        }
        let columns = Automatic::new(&widths, records).ok_or(TableError::Incomplete)?;
        Ok(Self { key, font, columns })
    }
}

pub(crate) fn position(scroll: Scroll) -> Position {
    Position {
        record: scroll.record as u64,
        offset: scroll.offset,
        x: scroll.x,
    }
}

fn current(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Scroll {
    Scroll {
        record: grid.position.record as usize,
        offset: grid.position.offset,
        x: grid.position.x,
    }
}

fn shifted(mut scroll: Scroll, base: usize, row: f32, x: f32, y: f32) -> Scroll {
    scroll.x += x;
    scroll.offset += y;
    // Layout carries positive overflow. Borrow whole rows for upward motion.
    if scroll.offset < 0. {
        let back = ((-scroll.offset / row).ceil() as usize).min(scroll.record.saturating_sub(base));
        scroll.record -= back;
        scroll.offset += back as f32 * row;
    }
    scroll
}

fn selected(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Option<DisplayCell> {
    let (record, column) = grid.selected?;
    Some(DisplayCell {
        row: grid.display_row(record)?,
        column,
    })
}

fn select(
    grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
    cell: DisplayCell,
    scroll: Scroll,
) -> bool {
    let Some(record) = grid.file_record(cell.row) else {
        return false;
    };
    grid.set_selected(Some((record, cell.column)));
    grid.set_position(position(scroll));
    true
}

impl Renderer {
    fn current_frame(
        &self,
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        key: SurfaceKey,
    ) -> Option<(&PaintedFrame, &Automatic)> {
        let frame = self.frame.as_ref()?;
        let widths = self.widths.as_ref()?;
        (frame.key == key && key == grid.surface_key() && widths.key == grid.index_key())
            .then_some((frame, &widths.columns))
    }

    pub(crate) fn painted(&self, key: SurfaceKey) -> bool {
        self.frame.as_ref().is_some_and(|frame| frame.key == key)
    }

    pub(crate) fn painted_layout(
        &self,
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        key: SurfaceKey,
    ) -> Option<Layout<'_>> {
        let (frame, columns) = self.current_frame(grid, key)?;
        // Wheel and keyboard events can move the viewport before GPUI redraws.
        (frame.position == grid.position).then(|| frame.geometry.layout(columns, current(grid)))
    }

    // A held drag tracks layout slots, but new presses must match the
    // displayed records. Wait for the first paint after they settle.
    pub(crate) fn hit_layout(
        &self,
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        key: SurfaceKey,
    ) -> Option<Layout<'_>> {
        if self.frame.as_ref()?.displaced {
            return None;
        }
        self.painted_layout(grid, key)
    }

    pub(crate) fn pick(
        &self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        key: SurfaceKey,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(layout) = self.hit_layout(grid, key) else {
            return false;
        };
        let Some(Hit::Cell { row, column }) = layout.hit(x, y) else {
            return false;
        };
        let cell = DisplayCell { row, column };
        let Some(scroll) = layout.reveal(cell) else {
            return false;
        };
        select(grid, cell, scroll)
    }

    pub(crate) fn navigate(
        &self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        key: SurfaceKey,
        movement: Movement,
    ) -> bool {
        let Some((frame, columns)) = self.current_frame(grid, key) else {
            return false;
        };
        // An inspection or a new file can start without a selection. Only
        // explicit navigation should replace an unmapped Source selection.
        let from = selected(grid).unwrap_or(DisplayCell { row: 0, column: 0 });
        let layout = frame.geometry.layout(columns, current(grid));
        let Some((cell, scroll)) = layout.navigate(from, movement) else {
            return false;
        };
        select(grid, cell, scroll)
    }

    pub(crate) fn row_height(&self) -> f32 {
        self.frame.as_ref().map_or(0., |frame| frame.row_height)
    }

    pub(crate) fn scroll(
        &self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        key: SurfaceKey,
        x: f32,
        y: f32,
    ) -> bool {
        let Some((frame, columns)) = self.current_frame(grid, key) else {
            return false;
        };
        let next = shifted(
            current(grid),
            usize::from(frame.geometry.view.header),
            frame.row_height,
            x,
            y,
        );
        let next = position(frame.geometry.layout(columns, next).scroll());
        if next == grid.position {
            return false;
        }
        grid.set_position(next);
        true
    }

    pub(crate) fn pins(&self) -> (usize, usize) {
        self.pins
    }

    pub(crate) fn render(
        &mut self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        area: Area<'_>,
        reveal: bool,
        focused: bool,
        p: Palette,
        window: &Window,
    ) -> Stateful<Div> {
        let mut font = window.text_style().font();
        font.features = TABULAR.clone();
        let root = div()
            .id("table")
            .role(Role::Grid)
            .aria_label(grid.accessible_name())
            .aria_row_count(grid.display_rows() + usize::from(!grid.header()))
            .aria_column_count(grid.index().columns())
            .relative()
            .overflow_hidden()
            .w(px(area.width))
            .h(px(area.height))
            .font(font.clone());
        if self.widths.as_ref().is_none_or(|w| !w.matches(grid, &font)) {
            self.widths = Widths::measure(grid, window, font).ok();
        }
        let Some((rows, animate)) =
            self.draw(grid, area, reveal, focused, p, window.scale_factor())
        else {
            return root;
        };
        root.child(rows).when(animate, |table| {
            table.child(
                gpui::canvas(
                    |_, _, _| (),
                    |_, (), window, _| window.request_animation_frame(),
                )
                .absolute()
                .size_0(),
            )
        })
    }

    fn draw(
        &mut self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        area: Area<'_>,
        reveal: bool,
        focused: bool,
        p: Palette,
        scale: f32,
    ) -> Option<(Div, bool)> {
        let Area {
            width,
            height,
            usable,
            motion,
            passive,
            movable,
        } = area;
        self.frame = None;
        self.pins = (0, 0);
        let widths = self.widths.as_ref()?;
        let frame = Frame {
            view: Viewport {
                width,
                height,
                records: grid.display_rows(),
                compact: grid.compact(),
                header: grid.header() && grid.display_rows() > 0,
                pins: grid.requested_pins(),
            },
            scale,
            usable,
        };
        let mut layout = frame.layout(&widths.columns, current(grid));
        if reveal && let Some(scroll) = selected(grid).and_then(|cell| layout.reveal(cell)) {
            layout = frame.layout(&widths.columns, scroll);
        }
        let drawing = motion.sample(&layout, frame.view, !movable || grid.moves_locked());
        let rows =
            paint::rows(grid, &layout, frame.view, focused, p, &drawing, frame.scale).ok()?;
        // A covered toolbar reflects the current layout without exposing hit targets.
        self.pins = (layout.columns()[0].end, layout.max_pins());
        if passive {
            return Some((rows, false));
        }
        grid.set_position(position(layout.scroll()));
        self.frame = Some(PaintedFrame {
            displaced: drawing.displaced(),
            key: grid.surface_key(),
            geometry: frame,
            position: grid.position,
            row_height: layout.row_height(),
        });
        Some((rows, drawing.animate || motion.scrolling))
    }
}
