mod style;
use pell_views::table_style as ts;
use style::{Art, Skin};
mod glass;
mod range;
mod sort;
use super::motion::{Drawing, Row};
use super::{Cells, GridState, Hit, Layout, Palette, TableError, Viewport};
use gpui::{
    Div, FontWeight, Role, Stateful, div, linear_color_stop, linear_gradient, prelude::*, px, rgb,
};
use pell_views::surface::table::Direction;
use pell_views::surface::table::Selection as Ranges;
use pell_views::surface::table::{Cell, CellKind, MAX_CELLS};
pub(super) use sort::sort_target;
use std::ops::Range;

pub(super) const SORT_SPACE: f32 = 28.;
fn contrast(p: Palette) -> bool {
    p.theme.borders == pell_design::appearance::BorderPolicy::HighContrast
}

fn rect(x: Range<f32>, y: Range<f32>) -> Div {
    div()
        .absolute()
        .left(px(x.start))
        .top(px(y.start))
        .w(px((x.end - x.start).max(0.)))
        .h(px((y.end - y.start).max(0.)))
}

pub(super) fn clips(layout: &Layout<'_>, width: f32) -> [Range<f32>; 2] {
    let edge = layout.boundary().min(width);
    [layout.gutter().end.min(edge)..edge, edge..width]
}

#[derive(Clone, Copy)]
struct Selection<'a> {
    ranges: &'a Ranges,
    hover: Option<Hit>,
    snug: bool,
    header: bool,
    sort_stale: bool,
    cell: Option<super::DisplayCell>,
    focused: bool,
    top: f32,
    scale: f32,
    parting: bool,
    sortable: bool,
    sort: Option<(usize, Direction)>,
}

impl Selection<'_> {
    fn includes_row(self, row: usize) -> bool {
        !self.parting
            && self
                .ranges
                .rectangles()
                .iter()
                .any(|q| q.rows.contains(&row))
    }

    fn highlighted(self, row: usize) -> bool {
        !self.parting
            && (self.hover.and_then(Hit::row) == Some(row)
                || (!self.many() && self.cell.is_some_and(|cell| cell.row == row)))
    }

    fn many(self) -> bool {
        self.ranges.count() > 1
    }
}

// Only record-backed cells can be selected. A generated heading has no row.
pub(super) fn cell_state(
    ranges: &Ranges,
    cell: Option<super::DisplayCell>,
    row: Option<usize>,
    column: usize,
    focused: bool,
    parting: bool,
) -> (bool, bool) {
    let selected = row.is_some_and(|r| ranges.contains(r, column));
    let anchor = cell.is_some_and(|cell| Some(cell.row) == row && cell.column == column);
    (selected, selected && anchor && focused && !parting)
}

pub(super) fn rows(
    grid: &GridState<'_, impl super::Deref<Target = super::TablePane>>,
    layout: &Layout<'_>,
    frame: &super::Frame,
    focused: bool,
    p: Palette,
    drawing: &Drawing,
    artwork: (&crate::surfaces::Layer, &super::Widths),
) -> Result<Div, TableError> {
    let (layer, widths) = artwork;
    let view = frame.view;
    let scale = frame.scale;
    let skin = Skin::new(
        grid.style(),
        ts::Layout {
            columns: grid.index().columns(),
            rows: view.records - usize::from(view.header),
            header: view.header,
            pins: layout.columns()[0].end,
            total: grid.visible_total(),
        },
        &widths.previews.metrics,
        &widths.font,
        p,
        layout,
        frame,
    );
    let mut art = Art::default();
    let ranges = grid.selection();
    let selection = Selection {
        ranges: &ranges,
        hover: drawing.hover,
        snug: view.compact || layout.row_height() < 28.,
        header: view.header,
        sort_stale: drawing.sort_stale,
        cell: super::selected(grid),
        focused,
        top: layout.heading().start,
        scale,
        parting: drawing.lift.is_some(),
        sortable: grid.index().state() == super::TableState::Complete,
        sort: grid.order().and_then(|o| o.sort),
    };
    let mut plane = div().absolute().inset_0();
    let mut body = div().absolute().inset_0();
    let zoom = layout.zoom();
    let height = layout.row_height();
    let edge = layout.gutter().end;
    let [pinned, moving] = layout.columns();
    // Split very large viewports into complete windows instead of silently
    // accepting a narrowed right edge. Never decode the hidden middle.
    let batch = MAX_CELLS / pinned.len().max(moving.len()).max(1);
    let mut visible = layout.rows();
    let request = |records: Range<usize>| {
        let read = |columns: Range<usize>| {
            let data = grid.visible(grid.surface_key(), records.clone(), columns.clone())?;
            if data.columns != columns || (!columns.is_empty() && data.records != records) {
                return Err(TableError::Incomplete);
            }
            Ok(data)
        };
        Ok::<_, TableError>([read(pinned.clone())?, read(moving.clone())?])
    };
    let heading = request(0..usize::from(view.header))?;
    let title = row(layout, &skin, &heading, None, selection, Some(&mut art), 0.);
    plane = plane.child(art.layer(&skin, layout, view.width));
    let mut art = Art::default();
    if view.header {
        let h = layout.heading();
        plane = plane.child(
            rect(0.0..view.width, h.clone())
                .overflow_hidden()
                .child(range::Background::new(layout, true, selection, p).paint(h.start)),
        );
    }
    plane = plane.child(title);
    if selection.sortable {
        for (data, clip) in heading.iter().zip(clips(layout, view.width)) {
            for (column, label) in data.columns.clone().zip(&data.labels) {
                let Some(span) = layout.column(column) else {
                    continue;
                };
                let start = if view.header {
                    span.end - 26. * zoom
                } else {
                    span.start
                };
                let hit = start.max(clip.start)..(span.end - 6. * zoom).min(clip.end);
                if hit.is_empty() {
                    continue;
                }
                let name = pell_views::presentation::table_tools::structure::sort_hint(
                    label.accessible_name(),
                    grid.next_sort(column),
                );
                plane = plane.child(
                    rect(hit, layout.heading())
                        .id(("sort-hint", column))
                        .cursor_pointer()
                        .tooltip(move |_, cx| {
                            cx.new(|_| crate::icon::Hint(p, name.clone().into())).into()
                        }),
                );
            }
        }
    }
    if view.header && grid.row_numbers() {
        let h = layout.heading();
        plane = plane.child(
            rect(layout.gutter().start..edge - 8. * zoom, h.clone())
                .text_right()
                .line_height(px(h.end - h.start - 1.))
                .text_size(px(11. * zoom))
                .text_color(rgb(if selection.includes_row(0) {
                    p.accent
                } else {
                    p.quiet
                }))
                .when(selection.cell.is_some_and(|c| c.row == 0), |d| {
                    d.font_weight(FontWeight::BOLD)
                })
                .child("0"),
        );
    }
    let right = moving
        .clone()
        .last()
        .or_else(|| pinned.clone().last())
        .and_then(|i| layout.column(i))
        .map_or(edge, |span| span.end);
    let end = if layout.is_fitted() {
        right
    } else {
        view.width - 10.
    };
    if let (Some(top), Some(lift)) = (drawing.slot, drawing.lift) {
        let y = top - layout.body_top();
        body = body.child(
            rect(layout.grip_start()..end, y..y + height - 1.)
                .rounded(px(if selection.snug { 5. } else { 7. }))
                .bg(rgb(p.accent).opacity(lift.level * if contrast(p) { 0.12 } else { 0.035 })),
        );
    }
    let radius = if selection.snug { 6. } else { 10. };
    let mut glass = drawing
        .lift
        .and_then(|lift| glass::Backdrop::new(layer, layout, lift));
    let background = range::Background::new(layout, false, selection, p);
    for (index, state) in visible.clone().zip(&drawing.rows) {
        if selection.highlighted(index)
            && (!selection.many()
                || !matches!(ranges.columns(Some(index)).as_slice(), [span] if *span == (0..grid.index().columns())))
        {
            body = body.child(background.band(
                layout,
                state.highlight_start(layout)..right,
                index,
                selection,
                p,
            ));
        }
    }
    body = body.child(background.paint(layout.body_top()));
    while !visible.is_empty() {
        let start = visible.start;
        visible.start = visible.end.min(start + batch);
        let windows = request(start..visible.start)?;
        for index in start..visible.start {
            let state = &drawing.rows[index - layout.rows().start];
            let y = layout.row(index).expect("visible row").start - layout.body_top();
            // The floating row owns the destination number until it settles.
            if drawing.lift.is_none_or(|lift| lift.destination != index) {
                body = body.child(gutter(
                    layout,
                    index,
                    grid.file_record(index).ok_or(TableError::Stale)?,
                    state,
                    selection,
                    p,
                ));
            }
            if drawing.lift.is_none_or(|lift| lift.source != index) {
                if let Some(glass) = &mut glass {
                    glass.record(
                        layout,
                        view,
                        &windows,
                        index,
                        y + state.offset + layout.body_top(),
                    );
                }
                let line = Selection {
                    top: y + state.offset,
                    ..selection
                };
                body = body.child(row(
                    layout,
                    &skin,
                    &windows,
                    Some(index),
                    line,
                    Some(&mut art),
                    0.,
                ));
            }
        }
    }
    plane = plane.child(
        rect(0.0..view.width, layout.body_top()..view.height)
            .overflow_hidden()
            .child(art.layer(&skin, layout, view.width))
            .child(body),
    );
    if let Some(super::motion::Lift {
        source,
        destination,
        top,
        level,
        lag,
    }) = drawing.lift
    {
        let record = grid.file_record(destination).ok_or(TableError::Stale)?;
        // The source may have scrolled out of the visible window.
        let windows = request(source..source + 1)?;
        let left = layout.grip_start();
        let width = (end - left).max(1.);
        // Keep the pivot at the grip and cap the tilt near two degrees.
        let limit = width * 0.04;
        let drop = lag.clamp(-limit, limit);
        let slope = drop / width;
        let line = Selection {
            top: 0.,
            ..selection
        };
        if let Some(glass) = glass {
            plane = plane.child(glass.finish(p));
        }
        let mut slab = rect(left..end, top..top + height - 1.)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(level)
                    .child(layer.floating(p, radius, drop)),
            )
            .child(
                div().absolute().inset_0().overflow_x_hidden().child(
                    rect(-left..view.width - left, 0.0..height)
                        .when(level < 1., |d| {
                            if let Some(span) = layout.row(source) {
                                let resting = Selection {
                                    parting: false,
                                    hover: None,
                                    ..selection
                                };
                                d.child(
                                    range::Background::new(layout, false, resting, p)
                                        .paint(span.start)
                                        .opacity(1. - level),
                                )
                            } else {
                                d
                            }
                        })
                        .child(row(
                            layout,
                            &skin,
                            &windows,
                            Some(source),
                            line,
                            None,
                            slope,
                        ))
                        .child(
                            rect(layout.gutter(), 0.0..height)
                                .child(grip(layout, record, level, p)),
                        )
                        .child(
                            rect(layout.gutter().start..edge - 8. * zoom, 0.0..height)
                                .text_right()
                                .line_height(px(height - 1.))
                                .text_size(px(11. * zoom))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(p.accent))
                                .when(grid.row_numbers(), |d| d.child(record.to_string())),
                        ),
                ),
            );
        if !pinned.is_empty() {
            let x = layout.boundary() - left;
            let dy = slope * x;
            slab = slab.child(rect(x - 1.0..x, dy..height + dy).bg(rgb(p.line)));
        }
        plane = plane.child(slab).cursor(gpui::CursorStyle::ClosedHand);
    }
    Ok(plane)
}

fn gutter(
    layout: &Layout<'_>,
    index: usize,
    record: usize,
    state: &Row,
    selection: Selection<'_>,
    p: Palette,
) -> Div {
    let zoom = layout.zoom();
    let height = layout.row_height();
    let y = layout.row(index).expect("visible row").start - layout.body_top();
    let span = layout.gutter();
    let width = span.end - span.start;
    let active = !selection.parting && selection.cell.is_some_and(|c| c.row == index);
    let selected = selection.includes_row(index);
    let strip = rect(span, y..y + height)
        .overflow_hidden()
        .when(state.movable, |el| el.cursor(gpui::CursorStyle::OpenHand))
        .child(
            rect(0.0..width - 8. * zoom, 0.0..height)
                .text_right()
                .line_height(px(height - 1.))
                .text_color(rgb(if selected { p.accent } else { p.quiet }))
                .text_size(px(11. * zoom))
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .when(layout.row_numbers(), |d| d.child(record.to_string())),
        );
    strip.when_some(state.grip, |d, opacity| {
        d.child(grip(layout, record, opacity, p))
    })
}

fn grip(layout: &Layout<'_>, record: usize, opacity: f32, p: Palette) -> Div {
    let zoom = layout.zoom();
    let height = layout.row_height();
    let width = layout.gutter().end - layout.gutter().start;
    let digits = record.checked_ilog10().unwrap_or(0) + 1;
    let left = if layout.row_numbers() {
        (24. * zoom)
            .min(width - (16. + 7. * digits as f32) * zoom)
            .max(0.)
    } else {
        width - 11. * zoom
    };
    div().absolute().inset_0().children((0..6).map(|dot| {
        let x = left + (dot % 2) as f32 * 4. * zoom;
        let y = height / 2. + ((dot / 2) as f32 * 4. - 5.) * zoom;
        rect(x..x + 2. * zoom, y..y + 2. * zoom)
            .rounded_full()
            .bg(rgb(p.quiet).opacity(opacity))
    }))
}

fn row(
    layout: &Layout<'_>,
    skin: &Skin<'_>,
    windows: &[Cells; 2],
    index: Option<usize>,
    selection: Selection<'_>,
    mut art: Option<&mut Art>,
    slope: f32,
) -> Stateful<Div> {
    let zoom = layout.zoom();
    let view = skin.view;
    let p = skin.palette;
    let height = if index.is_some() {
        layout.row_height()
    } else {
        layout.heading().end - layout.heading().start
    };
    let y = selection.top..selection.top + height;
    let number = index.map_or(0, |i| i + usize::from(!view.header));
    let record_row = index.or(view.header.then_some(0));
    let mut line = rect(0.0..view.width, y)
        .id(("row", number))
        .role(Role::Row)
        .aria_row_index(number)
        .when(slope == 0., |line| line.overflow_hidden())
        .line_height(px(height - 1.));
    for (data, clip) in windows.iter().zip(clips(layout, view.width)) {
        if data.columns.is_empty() {
            continue;
        }
        let mut band = rect(clip.clone(), 0.0..height).overflow_x_hidden();
        for col in data.columns.clone() {
            let x = layout.column(col).expect("visible column");
            let span = x.start - clip.start..x.end - clip.start;
            let (selected, active) = cell_state(
                selection.ranges,
                selection.cell,
                record_row,
                col,
                selection.focused,
                selection.parting,
            );
            // Place each text run on the tilted baseline without resampling glyphs.
            let center = (x.start.max(clip.start) + x.end.min(clip.end)) * 0.5;
            let dy = slope * (center - layout.grip_start());
            let cell = rect(span, dy..height + dy)
                .id(("column", col))
                .aria_column_index(col)
                .role(if index.is_some() {
                    Role::GridCell
                } else {
                    Role::ColumnHeader
                });
            let mut align = ts::Align::Left;
            let mut ink_color = p.quiet;
            let (mut cell, value) = if index.is_none() && !view.header {
                let label = &data.labels[col - data.columns.start];
                let cell = cell
                    .text_size(px(11. * zoom))
                    .text_color(rgb(p.quiet))
                    .font_weight(FontWeight::MEDIUM)
                    .when(
                        selection.cell.is_some_and(|cell| cell.column == col),
                        |el| el.text_color(rgb(p.accent)),
                    )
                    .aria_label(label.accessible_name().to_owned());
                (cell, None)
            } else {
                let i = index.unwrap_or(0);
                let value = data.cell(i, col).expect("complete window");
                let name = data.accessible_name(i, col).expect("visible cell");
                let mut paint = skin.cell(index, col, &value.value, selection);
                if let Some(art) = art.as_mut() {
                    let top = selection.top;
                    art.add(
                        skin,
                        skin.row(index),
                        col,
                        style::bounds(x.start, top, x.end, top + height),
                        &paint,
                        layout,
                    );
                } else {
                    // A lifted row sits on the floating material, without its fills.
                    paint.ink = paint.ink.readable(p.card);
                }
                align = paint.align;
                ink_color = paint.ink.rgb;
                let scale = index.and_then(|_| skin.metrics.scale(col));
                let shown = super::display(value, paint.text, scale, skin.metrics.places);
                let cell = cell
                    .font(skin.fonts[paint.role as usize].clone())
                    .text_size(px(f32::from(paint.text.size) * zoom))
                    .text_color(style::color(paint.ink))
                    .when(paint.text.underline, |el| el.underline())
                    .aria_selected(selected)
                    .when(active, |el| el.aria_active_descendant())
                    .aria_label(name.to_string())
                    .aria_value(value.value.clone());
                (cell, Some((value, shown, paint.text.tracking_em())))
            };
            let width = x.end - x.start;
            let heading = index.is_none();
            let near = heading && sort::hovered(selection.hover, view.header, col);
            let direction = selection.sort.filter(|(i, _)| *i == col).map(|(_, d)| d);
            let arrow = if heading && selection.sortable {
                sort::Arrow::new(
                    direction,
                    near || selection
                        .cell
                        .is_some_and(|c| view.header && c.row == 0 && c.column == col),
                    selection.sort_stale,
                )
            } else {
                None
            };
            if near && !view.header {
                let gap = if selection.snug { 1. } else { 3. };
                cell = cell.child(
                    rect(
                        (clip.start - x.start).max(0.) + gap..width - gap - 1.,
                        gap..height - gap - 1.,
                    )
                    .rounded(px(if selection.snug { 4. } else { 7. }))
                    .bg(range::hover(p, false, false))
                    .when(contrast(p), |d| d.border_1().border_color(rgb(p.line))),
                );
            }
            let side = if view.compact { 7. } else { 10. };
            let visual = |offset: f32| {
                let span = offset..offset + width;
                let ink = rect(span, 0.0..height)
                    .pl(px(side * zoom))
                    .pr(px(
                        if heading && selection.sortable && width >= 56. * zoom {
                            SORT_SPACE * zoom
                        } else {
                            side * zoom
                        },
                    ))
                    .when(align == ts::Align::Right, |d| d.text_right())
                    .when(align == ts::Align::Center, |d| d.text_center())
                    .truncate();
                if arrow.is_some_and(|a| a.replaces_label(width, zoom)) {
                    return ink;
                }
                if let Some((value, shown, tracking)) = &value {
                    face(ink, value, shown, ink_color, skin, height, *tracking)
                } else {
                    ink.child(data.labels[col - data.columns.start].preview().to_owned())
                }
            };
            if let Some(fade) = layout.fade().filter(|f| x.start < f.end && x.end > f.start) {
                for (part, opacity) in fade_parts(x, fade, selection.scale) {
                    cell = cell.child(
                        rect(part.clone(), 0.0..height)
                            .overflow_hidden()
                            .opacity(opacity)
                            .child(visual(-part.start)),
                    );
                }
            } else {
                cell = cell.child(visual(0.));
            }
            if let Some(arrow) = arrow {
                if let Some(d) = arrow.direction {
                    let label = data.labels[col - data.columns.start].accessible_name();
                    cell = cell
                        .aria_label(pell_views::presentation::table_tools::sorted(label, d))
                        .a11y_synthetic_children(move |tree| {
                            tree.parent_node().set_sort_direction(match d {
                                Direction::Ascending => gpui::accesskit::SortDirection::Ascending,
                                Direction::Descending => gpui::accesskit::SortDirection::Descending,
                            })
                        });
                }
                cell = cell.child(arrow.paint(
                    width,
                    height,
                    zoom,
                    p,
                    view.header.then_some(ink_color),
                ));
            }
            band = band.child(cell);
        }
        line = line.child(band);
    }
    if index.is_some() || view.header {
        return line;
    }
    let last = windows
        .iter()
        .rev()
        .find_map(|data| data.columns.clone().last());
    let span = separator(layout, last, index.is_none());
    let rule = |span| rect(span, height - 1.0..height);
    let color = rgb(p.line).opacity(
        if index.is_none() || p.theme.borders == pell_design::appearance::BorderPolicy::HighContrast
        {
            1.
        } else {
            0.55
        },
    );
    if let Some(fade) = layout.fade() {
        let [fixed, ramp, moving] = rule_spans(span, fade, selection.scale);
        line = line.child(rule(fixed).bg(color));
        line = line.child(rule(ramp).bg(linear_gradient(
            90.,
            linear_color_stop(color.opacity(0.), 0.),
            linear_color_stop(color, 1.),
        )));
        line.child(rule(moving).bg(color))
    } else {
        line.child(rule(span).bg(color))
    }
}

pub(super) fn separator(layout: &Layout<'_>, last: Option<usize>, heading: bool) -> Range<f32> {
    let start = if heading {
        layout.number_start()
    } else {
        layout.gutter().end
    };
    start
        ..last
            .and_then(|col| layout.column(col))
            .map_or(start, |span| span.end)
}

// GPUI rounds positions and widths independently, with half pixels toward zero.
fn snap(x: f32, scale: f32) -> f32 {
    ((x.abs() * scale - 0.5).ceil() / scale).copysign(x)
}

fn rule_spans(rule: Range<f32>, fade: Range<f32>, scale: f32) -> [Range<f32>; 3] {
    let start = snap(fade.start, scale);
    let end = snap(fade.end, scale);
    [
        snap(rule.start, scale)..start,
        start..end,
        end..snap(rule.end, scale),
    ]
}

// Fade only the visible ink, never the window behind it. Keep one accessible
// cell and clip its visual children at device pixels so adjacent masks meet.
fn fade_parts(
    cell: Range<f32>,
    fade: Range<f32>,
    scale: f32,
) -> impl Iterator<Item = (Range<f32>, f32)> {
    let width = fade.end - fade.start;
    const STEPS: usize = 7;
    let edge = move |i: usize| snap(fade.start + width * i as f32 / STEPS as f32, scale);
    // The cell is positioned relative to the moving band.
    let origin = edge(0) + snap(cell.start - fade.start, scale);
    let cell = origin..origin + snap(cell.end - cell.start, scale);
    (0..=STEPS).filter_map(move |i| {
        let start = edge(i).max(cell.start);
        let end = if i == STEPS {
            cell.end
        } else {
            edge(i + 1).min(cell.end)
        };
        let opacity = if i == STEPS {
            1.
        } else {
            ((start + end) / 2. - fade.start) / width
        };
        (end > start).then_some((start - cell.start..end - cell.start, opacity))
    })
}

impl Row {
    pub(super) fn highlight_start(&self, layout: &Layout<'_>) -> f32 {
        if self.grip.is_some() {
            layout.grip_start()
        } else {
            layout.number_start()
        }
    }
}

fn face(
    cell: Div,
    value: &Cell,
    shown: &str,
    ink: u32,
    skin: &Skin<'_>,
    height: f32,
    tracking: f32,
) -> Div {
    let zoom = skin.unit;
    let side = if skin.view.compact { 7. } else { 10. };
    if value.kind == CellKind::Missing {
        return cell.children((0..3).map(|i| {
            let x = (side + i as f32 * 3.5) * zoom;
            rect(x..x + 2. * zoom, height / 2. - zoom..height / 2. + zoom)
                .rounded_full()
                .bg(rgb(ink).opacity(0.7))
        }));
    }
    let text = |cell: Div, shown: String| {
        if tracking > 0. {
            cell.child(super::typography::tracked(shown, tracking))
        } else {
            cell.child(shown)
        }
    };
    if value.kind == CellKind::Multiline {
        return cell
            .flex()
            .items_center()
            .gap(px(super::TURN_GAP * zoom))
            .child(text(
                div()
                    .min_w_0()
                    .truncate()
                    .when(tracking > 0., |d| d.flex_1().h_full()),
                shown.to_owned(),
            ))
            .child(div().flex_none().text_color(rgb(ink)).child(super::TURN));
    }
    if value.clipped() {
        text(cell, format!("{shown}…"))
    } else {
        text(cell, shown.to_owned())
    }
}

#[test]
fn scrolling_ink_fades_from_the_pin_without_overlapping_clips() {
    for (scale, origin_px) in [(1., 129.), (1.25, 161.), (1.5, 194.), (2., 258.)] {
        let parts = fade_parts(129.0..229., 154.0..168., scale).collect::<Vec<_>>();
        let (first, opacity) = &parts[0];
        assert!((first.start - 25.).abs() <= 0.5 / scale);
        assert!((0.0..0.1).contains(opacity));
        for pair in parts.windows(2) {
            assert_eq!(pair[0].0.end, pair[1].0.start);
            assert!(pair[0].1 < pair[1].1);
        }
        let (solid, opacity) = parts.last().expect("visible");
        assert_eq!(origin_px + (solid.start * scale).round(), 168. * scale);
        assert_eq!((solid.end * scale).round(), 100. * scale);
        assert_eq!(*opacity, 1.);

        // A cell boundary inside the fade must not restart the ramp.
        let (part, opacity) = fade_parts(161.0..229., 154.0..168., scale)
            .next()
            .expect("visible");
        assert_eq!(part.start, 0.);
        assert!((0.5..0.6).contains(&opacity));
    }
}

#[test]
fn unpinned_rule_and_ink_meet_at_the_same_device_pixel() {
    let scale = 1.25;
    let fade = 54.0..68.;
    let [fixed, ramp, moving] = rule_spans(54.0..400., fade.clone(), scale);
    assert_eq!(fixed.start, fixed.end);
    assert_eq!(ramp.start * scale, 67.);
    let width = ((ramp.end - ramp.start) * scale).round();
    assert_eq!(width, 18.);
    assert_eq!(ramp.start * scale + width, moving.start * scale);
    assert_eq!(moving.start * scale, 85.);

    // The band starts at pixel 67 and the cell sits 12 pixels to its left.
    let (solid, opacity) = fade_parts(44.0..144., fade, scale).last().expect("visible");
    assert_eq!(opacity, 1.);
    assert_eq!(67. - 12. + solid.start * scale, 85.);
}

pub(super) fn row_tint(p: Palette, selected: bool) -> gpui::Rgba {
    let dark = range::dark(p);
    let alpha = match (contrast(p), selected, dark) {
        (false, true, _) => 0x0b,
        (false, false, _) => 0x07,
        (true, true, false) => 0x1c,
        (true, true, true) => 0x1f,
        (true, false, false) => 0x12,
        (true, false, true) => 0x14,
    };
    gpui::rgba(if dark { 0xd5deed00 } else { 0x35578e00 } | alpha)
}

#[test]
fn resting_hover_is_lighter_than_selection_in_both_schemes() {
    use pell_design::appearance::{BorderPolicy, ColorScheme};
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let mut p = Palette::for_scheme(scheme);
        assert!(row_tint(p, false).a < row_tint(p, true).a);
        let normal = row_tint(p, true).a;
        p.theme.borders = BorderPolicy::HighContrast;
        assert!(row_tint(p, false).a > normal);
        assert!(row_tint(p, false).a < row_tint(p, true).a);
    }
}
