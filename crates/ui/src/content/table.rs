//! Native measurement and rendering for a retained grid.
mod controls;
pub(crate) use controls::{Rebuild, Scene, grid};
mod typography;
pub(crate) use typography::resolved_font;

pub(crate) fn secondary_press(event: &gpui::MouseDownEvent) -> bool {
    event.button == gpui::MouseButton::Right
        || (cfg!(target_os = "macos")
            && event.button == gpui::MouseButton::Left
            && event.modifiers.control)
}
use typography::{Metrics, RoleMap, display};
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
use pell_views::presentation::find::{Find, FindReply};
use pell_views::surface::{
    SurfaceKey,
    table::{
        Cell, CellKind, GridState, IndexKey, Position, TableError, TablePane, TableState,
        Window as Cells,
    },
};
use std::collections::HashMap;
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
    fonts: RoleMap<Font>,
    columns: Automatic,
    previews: Previews,
    refined: bool,
    dragging: bool,
}

pub(crate) struct Interaction<'a> {
    pub focused: bool,
    pub exclusion: Option<Bounds>,
    pub find: Option<(&'a Find, &'a FindReply)>,
}

impl From<bool> for Interaction<'_> {
    fn from(focused: bool) -> Self {
        Self {
            focused,
            find: None,
            exclusion: None,
        }
    }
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
    fn new(
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        area: &Area<'_>,
        scale: f32,
    ) -> Self {
        Self {
            view: Viewport {
                width: area.width,
                height: area.height,
                records: grid.display_rows(),
                compact: grid.compact(),
                row_numbers: grid.row_numbers(),
                header: grid.header() && grid.display_rows() > 0,
                pins: grid.layout_pins(),
            },
            scale,
            usable: area.usable,
        }
    }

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
        && sample.records == (0..count)
        && sample.columns == (0..grid.index().columns())
        && sample.cells.len() == count * sample.columns.len()
        && sample.cells.iter().all(|cell| !cell.clipped()))
    .then_some(count)
}

const TURN: &str = "↵";
const TURN_GAP: f32 = 7.;

fn preview_width(cell: &Cell, shown: &str, mut measure: impl FnMut(&str) -> f32) -> f32 {
    let width = measure(shown);
    if cell.kind == CellKind::Multiline {
        width + TURN_GAP + measure(TURN)
    } else {
        width
    }
}

const SIZES: [f32; 4] = [13., 11.7, 16., 19.5];

#[derive(Default)]
struct Measured {
    raw: [Option<f32>; 4],
    used: bool,
}

// Keep only runs used by the bounded source sample.
#[derive(Default)]
struct Previews {
    natural: Vec<f32>,
    metrics: Metrics,
    runs: RoleMap<HashMap<String, Measured>>,
}

impl Previews {
    fn maxima(
        &mut self,
        sample: &Cells,
        refined: bool,
        fonts: &RoleMap<Font>,
        shape: &mut impl FnMut(&Font, &str, &pell_views::table_style::Text, f32) -> f32,
    ) -> Vec<f32> {
        let mut widths = vec![0_f32; sample.columns.len()];
        for (row, cells) in sample.cells.chunks(widths.len().max(1)).enumerate() {
            for (column, (width, cell)) in widths.iter_mut().zip(cells).enumerate() {
                if cell.value.is_empty() {
                    continue;
                }
                let metrics = &self.metrics;
                for role in metrics.roles(row, column) {
                    let text_style = &metrics.text[role];
                    let runs = &mut self.runs[role];
                    let scale = (role != pell_views::table_style::Role::Header)
                        .then(|| metrics.scale(column))
                        .flatten();
                    let shown = display(cell, text_style, scale, metrics.places);
                    let sizes = if refined { SIZES.len() } else { 1 };
                    for (i, &size) in SIZES[..sizes].iter().enumerate() {
                        let measured = preview_width(cell, &shown, |text| {
                            if text.is_empty() {
                                return 0.;
                            }
                            let run = match runs.get_mut(text) {
                                Some(run) => run,
                                None => runs.entry(text.to_owned()).or_default(),
                            };
                            run.used = true;
                            let raw = run.raw[i].get_or_insert_with(|| {
                                shape(
                                    &fonts[role],
                                    text,
                                    text_style,
                                    size * f32::from(text_style.size) / 13.,
                                )
                            });
                            *raw * 13. / size
                        });
                        // Reserve the sort control when the first row becomes a heading.
                        let padding = if role == pell_views::table_style::Role::Header {
                            16. + paint::SORT_SPACE
                        } else {
                            26.
                        };
                        *width = width.max(measured.ceil() + padding);
                    }
                }
            }
        }
        for width in &mut widths {
            if *width == 0. {
                *width = 64.;
            }
        }
        for (_, runs) in self.runs.entries_mut() {
            runs.retain(|_, run| std::mem::take(&mut run.used));
        }
        widths
    }
}

fn same_pane(a: IndexKey, b: IndexKey) -> bool {
    a.open == b.open && a.pane == b.pane && a.dialect == b.dialect
}

impl Widths {
    fn measure(
        previous: Option<Self>,
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        font: &Font,
        frame: &Frame,
        window: &Window,
    ) -> Option<Self> {
        Self::prepare(
            previous,
            grid,
            font,
            frame,
            |base, style| typography::resolved_font(base, style, window),
            |face, text, style, size| {
                let mut run = window.text_style().to_run(text.len());
                run.font = face.clone();
                typography::shape(text, px(size), run, style.tracking_em(), window)
                    .width
                    .as_f32()
            },
        )
        .ok()
    }

    fn matches(&self, grid: &GridState<'_, impl Deref<Target = TablePane>>, font: &Font) -> bool {
        self.key == grid.index_key() && &self.font == font
    }

    fn prepare(
        previous: Option<Self>,
        grid: &GridState<'_, impl Deref<Target = TablePane>>,
        font: &Font,
        frame: &Frame,
        resolve: impl Fn(&Font, &pell_views::table_style::Text) -> Font,
        mut shape: impl FnMut(&Font, &str, &pell_views::table_style::Text, f32) -> f32,
    ) -> Result<Self, TableError> {
        let key = grid.index_key();
        let metrics = Metrics::new(grid);
        let mut sample = None;
        let mut prior = None;
        let mut widths = match previous {
            Some(w) if w.matches(grid, font) && w.previews.metrics.matches(&metrics) => w,
            old => {
                let mut previews = Previews::default();
                let mut cached_fonts = None;
                if let Some(mut old) = old.filter(|w| &w.font == font) {
                    if same_pane(old.key, key) {
                        prior = Some(old.columns);
                    }
                    for (i, runs) in old.previews.runs.entries_mut() {
                        if old.previews.metrics.text[i] == metrics.text[i] {
                            previews.runs[i] = std::mem::take(runs);
                        }
                    }
                    if old.previews.metrics.text == metrics.text {
                        cached_fonts = Some(old.fonts);
                    }
                }
                let fonts =
                    cached_fonts.unwrap_or_else(|| metrics.text.map(|style| resolve(font, style)));
                previews.metrics = metrics;
                let cells = grid.width_sample(grid.surface_key())?;
                let records = complete_records(grid, &cells);
                let regular = previews.maxima(&cells, false, &fonts, &mut shape);
                let columns = Automatic::new(&regular, records).ok_or(TableError::Incomplete)?;
                previews.natural = regular;
                sample = Some(cells);
                Self {
                    key,
                    font: font.clone(),
                    fonts,
                    columns,
                    previews,
                    refined: false,
                    dragging: false,
                }
            }
        };
        if !widths.refined
            && widths
                .columns
                .may_fit(frame.view, frame.usable, frame.scale)
        {
            let cells = match sample {
                Some(cells) => cells,
                None => grid.width_sample(grid.surface_key())?,
            };
            let full = widths
                .previews
                .maxima(&cells, true, &widths.fonts, &mut shape);
            widths
                .columns
                .refine_fit(&full)
                .ok_or(TableError::Incomplete)?;
            widths.previews.natural = full;
            widths.refined = true;
        }
        widths.columns.settle(
            frame.view,
            frame.usable,
            frame.scale,
            grid.column_widths(),
            prior.as_ref(),
            widths.dragging,
        );
        Ok(widths)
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
        (frame.key == key
            && frame.geometry.view.pins == grid.layout_pins()
            && frame.geometry.view.row_numbers == grid.row_numbers()
            && key == grid.surface_key()
            && widths.key == grid.index_key())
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

    pub(crate) fn column_size(&self, column: usize) -> Option<(f32, f32, f32)> {
        let frame = &self.frame.as_ref()?.geometry;
        let columns = &self.widths.as_ref()?.columns;
        columns.column_size(&frame.layout(columns, Scroll::default()), column)
    }

    pub(crate) fn resize(
        &mut self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        column: usize,
        width: Option<f32>,
        dragging: bool,
    ) -> bool {
        let (Some(painted), Some(widths)) = (&self.frame, &mut self.widths) else {
            return false;
        };
        if painted.key != grid.surface_key()
            || widths.key != grid.index_key()
            || column >= grid.index().columns()
            || width.is_some_and(|w| !w.is_finite())
        {
            return false;
        }
        let frame = &painted.geometry;
        let layout = frame.layout(&widths.columns, current(grid));
        let Some((_, _, max)) = widths.columns.column_size(&layout, column) else {
            return false;
        };
        let mut manual = grid.column_widths().to_vec();
        manual.resize(grid.index().columns(), None);
        manual[column] = width.map(|w| w.clamp(40., max));
        grid.set_column_widths(manual);
        widths.dragging = dragging;
        widths.columns.settle(
            frame.view,
            frame.usable,
            frame.scale,
            grid.column_widths(),
            None,
            dragging,
        );
        grid.set_position(position(
            frame.layout(&widths.columns, current(grid)).scroll(),
        ));
        true
    }

    pub(crate) fn pins(&self) -> (usize, usize) {
        self.pins
    }

    pub(crate) fn render<'a>(
        &mut self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        area: Area<'_>,
        interaction: impl Into<Interaction<'a>>,
        p: Palette,
        window: &Window,
        base: &crate::surfaces::Layer,
    ) -> Stateful<Div> {
        let interaction = interaction.into();
        let mut font = window.text_style().font();
        font.features = TABULAR.clone();
        let root = div()
            .id("table")
            .role(Role::Grid)
            .a11y_synthetic_children(|tree| tree.parent_node().set_multiselectable())
            .aria_label(grid.accessible_name())
            .aria_row_count(grid.display_rows() + usize::from(!grid.header()))
            .aria_column_count(grid.index().columns())
            .relative()
            .overflow_hidden()
            .w(px(area.width))
            .h(px(area.height))
            .font(font.clone());
        let frame = Frame::new(grid, &area, window.scale_factor());
        self.widths = Widths::measure(self.widths.take(), grid, &font, &frame, window);
        let Some((rows, animate)) = self.draw_scene(grid, area, interaction, p, frame, base) else {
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

    #[cfg(test)]
    fn draw(
        &mut self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        area: Area<'_>,
        focused: bool,
        p: Palette,
        frame: Frame,
    ) -> Option<(Div, bool)> {
        self.draw_scene(grid, area, focused.into(), p, frame, &Default::default())
    }

    fn draw_scene(
        &mut self,
        grid: &mut GridState<'_, impl DerefMut<Target = TablePane>>,
        area: Area<'_>,
        interaction: Interaction<'_>,
        p: Palette,
        frame: Frame,
        base: &crate::surfaces::Layer,
    ) -> Option<(Div, bool)> {
        let Area {
            motion,
            passive,
            movable,
            ..
        } = area;
        self.frame = None;
        self.pins = (0, 0);
        let widths = self.widths.as_ref()?;
        let mut layout = frame.layout(&widths.columns, current(grid));
        if !passive
            && grid.take_reveal()
            // Keep the drop in view even when a different row was selected.
            && motion.landing.is_none()
            && let Some(scroll) = selected(grid).and_then(|cell| layout.reveal(cell))
        {
            layout = frame.layout(&widths.columns, scroll);
            if let Some(cover) = interaction.exclusion
                && let Some(cell) = selected(grid)
                && !(frame.view.header && cell.row == 0)
                && let Some(x) = layout.column(cell.column)
                && let Some(y) = layout.row(cell.row)
                && x.start < cover.right
                && x.end > cover.left
                && y.start < cover.bottom
                && y.end > cover.top
                && cover.bottom + layout.row_height() <= frame.usable.bottom
            {
                let above = shifted(
                    layout.scroll(),
                    usize::from(frame.view.header),
                    layout.row_height(),
                    0.,
                    y.start - cover.bottom,
                );
                let candidate = frame.layout(&widths.columns, above);
                if candidate
                    .row(cell.row)
                    .is_some_and(|row| row.start >= cover.bottom)
                {
                    layout = candidate;
                }
            }
        }
        let drawing = motion.sample(&layout, frame.view, !movable || grid.moves_locked());
        let rows = paint::rows(
            grid,
            &layout,
            &frame,
            Some(interaction),
            p,
            &drawing,
            paint::Artwork {
                base,
                lift: &motion.glass.layer,
                widths,
                layers: &[],
            },
        )
        .ok()?;
        let rows = motion.glass.finish(rows);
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
