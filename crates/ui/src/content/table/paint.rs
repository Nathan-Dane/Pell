mod style;
mod transition;
use pell_views::table_style as ts;
use style::{Art, Skin};
pub(super) use transition::Transition;
mod glass;
use super::typography::label;
use crate::surfaces::Layer;
pub(super) use glass::{missing, rounded_fill};
mod range;
mod sort;
use super::motion::{Drawing, Row};
use super::{Cells, GridState, Hit, Layout, Palette, TableError, Viewport};
use gpui::{Div, FontWeight, Role, Stateful, div, prelude::*, px, rgb};
use pell_views::presentation::find::{FindReply, Position};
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

pub(super) fn style_layout(
    grid: &GridState<'_, impl super::Deref<Target = super::TablePane>>,
    view: Viewport,
    layout: &Layout<'_>,
) -> ts::Layout {
    ts::Layout {
        columns: grid.index().columns(),
        rows: view.records - usize::from(view.header),
        header: view.header,
        pins: layout.columns()[0].end,
        total: grid.visible_total(),
    }
}

pub(super) struct Artwork<'a> {
    pub base: &'a Layer,
    pub lift: &'a Layer,
    pub widths: &'a super::Widths,
    pub layers: &'a [(ts::Style, f32)],
}

pub(super) fn rows(
    grid: &GridState<'_, impl super::Deref<Target = super::TablePane>>,
    layout: &Layout<'_>,
    frame: &super::Frame,
    interaction: Option<super::Interaction<'_>>,
    p: Palette,
    drawing: &Drawing,
    artwork: Artwork<'_>,
) -> Result<Div, TableError> {
    let Artwork {
        base,
        lift: layer,
        widths,
        layers,
    } = artwork;
    let view = frame.view;
    let scale = frame.scale;
    let mut skin = Skin::new(
        grid,
        &widths.previews.metrics,
        &widths.fonts,
        p,
        layout,
        frame,
    );
    skin.base = base.clone();
    skin.transition(layers);
    let mut art = Art::default();
    // The style stage borrows the live records, never the active selection.
    let focused = interaction.as_ref().map(|input| input.focused);
    let find = interaction.and_then(|input| {
        let (find, reply) = input.find?;
        reply.matches(find, &grid.find_capture()).then_some(reply)
    });
    let interactive = focused.is_some();
    let ranges = if interactive {
        grid.selection()
    } else {
        Ranges::default()
    };
    let selection = Selection {
        ranges: &ranges,
        hover: drawing.hover,
        snug: view.compact || layout.row_height() < 28.,
        header: view.header,
        sort_stale: drawing.sort_stale,
        cell: focused.and_then(|_| super::selected(grid)),
        focused: focused.unwrap_or(false),
        top: layout.heading().start,
        scale,
        parting: drawing.lift.is_some(),
        sortable: interactive && grid.index().state() == super::TableState::Complete,
        sort: grid.order().and_then(|o| o.sort),
    };
    let mut plane = div()
        .absolute()
        .inset_0()
        .when(base.enabled(), |d| d.child(base.begin_base()));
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
    let title = row(
        layout,
        &skin,
        &heading,
        None,
        (selection, find),
        Some(&mut art),
        0.,
    );
    plane = plane.child(art.layer(&skin, layout, view.width));
    let mut art = Art::default();
    if view.header {
        let h = layout.heading();
        plane = plane.child(
            rect(0.0..view.width, h.clone())
                .overflow_hidden()
                .child(range::Background::new(layout, true, selection, p).paint(h.start, base)),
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
                .map(|d| label(d, "0".into(), base, 1.)),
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
        let opacity = lift.level * if contrast(p) { 0.12 } else { 0.035 };
        let radius = if selection.snug { 5. } else { 7. };
        body = body.child(
            rect(layout.grip_start()..end, y..y + height - 1.)
                .rounded(px(radius))
                .bg(rgb(p.accent).opacity(opacity))
                .when(base.enabled(), |d| {
                    d.child(rounded_fill(base, p.accent, opacity, radius))
                }),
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
                base,
            ));
        }
    }
    body = body.child(background.paint(layout.body_top(), base));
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
                    base,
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
                    (line, find),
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
        // The lift painter excludes the slab from the document source.
        skin.base = Layer::default();
        let mut slab = rect(left..end, top..top + height - 1.)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(level)
                    .child(layer.floating(p, radius, drop, base)),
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
                                        .paint(span.start, &Layer::default())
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
                            (line, find),
                            None,
                            slope,
                        ))
                        .child(rect(layout.gutter(), 0.0..height).child(grip(
                            layout,
                            record,
                            level,
                            p,
                            &Layer::default(),
                        )))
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
    base: &Layer,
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
                .when(layout.row_numbers(), |d| {
                    label(d, record.to_string(), base, 1.)
                }),
        );
    strip.when_some(state.grip, |d, opacity| {
        d.child(grip(layout, record, opacity, p, base))
    })
}

fn grip(layout: &Layout<'_>, record: usize, opacity: f32, p: Palette, base: &Layer) -> Div {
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
            .when(base.enabled(), |d| {
                d.child(rounded_fill(base, p.quiet, opacity, zoom))
            })
    }))
}

// The reply indexes display rows. Generated headings have no record, and
// clipped or formatted previews never participate in matching.
fn matched(reply: &FindReply, row: Option<usize>, column: usize) -> bool {
    row.is_some_and(|row| {
        matches!(
            reply.current(&Position::Cell(Some((row, column)))),
            Ok(Some(_))
        )
    })
}

fn find_wash(
    paint: &mut ts::CellPaint<'_>,
    selection: Selection<'_>,
    row: usize,
    col: usize,
    p: Palette,
    lifted: bool,
) -> ts::Paint {
    let warm = p
        .theme
        .highlight(pell_design::appearance::HighlightTone::Warm);
    let wash = ts::Paint {
        rgb: warm.background.rgb,
        alpha: if contrast(p) { 0.65 } else { 0.45 },
    };
    if lifted {
        paint.ink = paint.ink.readable(wash.over(p.card));
        return wash;
    }
    let base = [paint.face, paint.band, paint.accent]
        .into_iter()
        .flatten()
        .fold(p.paper, |bg, layer| layer.over(bg));
    let (layers, count) = range::overlays(selection, p, row, col);
    let mut overlays = [wash; 4];
    overlays[..count].copy_from_slice(&layers[..count]);
    let overlays = &overlays[..=count];
    paint.ink = match &mut paint.decoration {
        Some(ts::Decoration::Bar { paint: bar, .. }) => paint.ink.readable_bar(base, bar, overlays),
        other => {
            let base = match other {
                Some(ts::Decoration::Heat(heat)) => heat.over(base),
                _ => base,
            };
            paint
                .ink
                .readable(overlays.iter().fold(base, |bg, layer| layer.over(bg)))
        }
    };
    wash
}

fn row(
    layout: &Layout<'_>,
    skin: &Skin<'_>,
    windows: &[Cells; 2],
    index: Option<usize>,
    (selection, find): (Selection<'_>, Option<&FindReply>),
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
            let mut arrow_ink = None;
            let mut highlight = None;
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
                if find.is_some_and(|reply| matched(reply, record_row, col)) {
                    let current = selection
                        .cell
                        .is_some_and(|c| (c.row, c.column) == (i, col));
                    let wash = find_wash(&mut paint, selection, i, col, p, art.is_none());
                    highlight = Some((wash, current));
                }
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
                } else if highlight.is_none() {
                    // A lifted row sits on the floating material, without its fills.
                    paint.ink = paint.ink.readable(p.card);
                }
                if index.is_none() {
                    arrow_ink = Some(if highlight.is_some() {
                        paint.ink.rgb
                    } else {
                        skin.arrow_ink(&paint, col, selection)
                    });
                }
                align = paint.align;
                ink_color = paint.ink.rgb;
                let scale = index.and_then(|_| skin.metrics.scale(col));
                let shown = super::display(value, paint.text, scale, skin.metrics.places);
                let cell = cell
                    .font(skin.fonts[paint.role].clone())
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
            if let Some((wash, current)) = highlight {
                // Inset the wash to leave the selection outline and grid rules intact.
                let inset = if selected { 2. } else { 1. };
                let extent = inset..width - inset;
                let bottom = height - inset;
                let fill = |x, y, color: ts::Paint| {
                    rect(x, y)
                        .bg(style::color(color))
                        .when(skin.base.enabled(), |d| {
                            d.child(rounded_fill(&skin.base, color.rgb, color.alpha, 0.))
                        })
                };
                cell = cell.child(fill(extent.clone(), inset..bottom, wash));
                if current {
                    let ink = ts::Paint {
                        rgb: ink_color,
                        alpha: 1.,
                    };
                    cell = cell.child(fill(extent, bottom - 2. * zoom..bottom, ink));
                }
            }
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
                let radius = if selection.snug { 4. } else { 7. };
                let hover = range::hover(p, false, false);
                cell = cell.child(
                    rect(
                        (clip.start - x.start).max(0.) + gap..width - gap - 1.,
                        gap..height - gap - 1.,
                    )
                    .rounded(px(radius))
                    .bg(hover)
                    .when(skin.base.enabled(), |d| {
                        if contrast(p) {
                            d.child(missing(&skin.base))
                        } else {
                            d.child(rounded_fill(
                                &skin.base,
                                glass::ink(hover).rgb,
                                hover.a,
                                radius,
                            ))
                        }
                    })
                    .when(contrast(p), |d| d.border_1().border_color(rgb(p.line))),
                );
            }
            let side = if view.compact { 7. } else { 10. };
            let visual = |offset: f32, opacity: f32| {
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
                    face(
                        ink,
                        value,
                        shown,
                        ink_color,
                        skin,
                        height,
                        (*tracking, opacity),
                    )
                } else {
                    label(
                        ink,
                        data.labels[col - data.columns.start].preview().to_owned(),
                        &skin.base,
                        opacity,
                    )
                }
            };
            if let Some(fade) = layout.fade().filter(|f| x.start < f.end && x.end > f.start) {
                for (part, opacity) in fade_parts(x, fade, selection.scale) {
                    cell = cell.child(
                        rect(part.clone(), 0.0..height)
                            .overflow_hidden()
                            .opacity(opacity)
                            .child(visual(-part.start, opacity)),
                    );
                }
            } else {
                cell = cell.child(visual(0., 1.));
            }
            if let Some(arrow) = arrow {
                if let Some(d) = arrow.direction {
                    let label = data.labels[col - data.columns.start].accessible_name();
                    cell = cell.aria_label(arrow.label(label, d));
                    if !arrow.stale {
                        cell = cell.a11y_synthetic_children(move |tree| {
                            tree.parent_node().set_sort_direction(match d {
                                Direction::Ascending => gpui::accesskit::SortDirection::Ascending,
                                Direction::Descending => gpui::accesskit::SortDirection::Descending,
                            })
                        });
                    }
                }
                cell = cell.child(
                    arrow
                        .paint(width, height, zoom, p, arrow_ink)
                        .when(skin.base.enabled(), |d| d.child(missing(&skin.base))),
                );
            }
            band = band.child(cell);
        }
        line = line.child(band);
    }
    // A generated number strip has no style rule. The grid owns its top edge.
    line
}

// GPUI rounds positions and widths independently, with half pixels toward zero.
fn snap(x: f32, scale: f32) -> f32 {
    ((x.abs() * scale - 0.5).ceil() / scale).copysign(x)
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
    (tracking, opacity): (f32, f32),
) -> Div {
    let zoom = skin.unit;
    let side = if skin.view.compact { 7. } else { 10. };
    if value.kind == CellKind::Missing {
        return cell.children((0..3).map(|i| {
            let x = (side + i as f32 * 3.5) * zoom;
            rect(x..x + 2. * zoom, height / 2. - zoom..height / 2. + zoom)
                .rounded_full()
                .bg(rgb(ink).opacity(0.7))
                .when(skin.base.enabled(), |d| {
                    d.child(rounded_fill(&skin.base, ink, 0.7 * opacity, zoom))
                })
        }));
    }
    let multiline = value.kind == CellKind::Multiline;
    let shown = if !multiline && value.clipped() {
        format!("{shown}…")
    } else {
        shown.to_owned()
    };
    if multiline || tracking > 0. {
        cell.child(super::typography::preview(
            shown,
            tracking,
            multiline.then_some(super::TURN_GAP * zoom),
            skin.base.clone(),
            opacity,
        ))
    } else {
        label(cell, shown, &skin.base, opacity)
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
fn unpinned_ink_starts_at_the_snapped_band_edge() {
    let scale = 1.25;
    let fade = 54.0..68.;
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
    let ink = if selected { p.accent } else { p.ink };
    gpui::rgba((ink << 8) | alpha)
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

#[test]
fn find_uses_the_retained_header_and_sorted_filtered_display_rows() {
    use pell_views::presentation::{
        find::{Find, Mode},
        gallery_table::{COMMA, synthetic},
    };
    use pell_views::surface::table::Order;
    let data = format!("x,group\n{}x,keep\nCx,omit\nA,keep", "B".repeat(512));
    let mut grid = synthetic(data.as_bytes(), COMMA).expect("table");
    grid.set_header(true);
    let mut find = Find::open("x").expect("query");
    let before = grid
        .find_request(&mut find, Mode::Query)
        .expect("request")
        .run(|| false)
        .expect("scan")
        .expect("reply");
    let preview = grid
        .visible(grid.surface_key(), 1..2, 0..1)
        .expect("preview");
    let cell = preview.cell(1, 0).expect("cell");
    assert!(cell.clipped() && !cell.preview().contains('x'));
    assert!(!matched(&before, None, 0));
    assert!(matched(&before, Some(0), 0));
    assert!(matched(&before, Some(1), 0));
    let sorted = grid
        .start_order(Order {
            sort: Some((0, Direction::Ascending)),
            filter: Some((1, "keep".into())),
        })
        .expect("order")
        .run(|| false)
        .expect("sorted");
    grid.accept_order(sorted).expect("accept");
    assert!(!before.matches(&find, &grid.find_capture()));
    let after = grid
        .find_request(&mut find, Mode::Passive)
        .expect("refresh")
        .run(|| false)
        .expect("scan")
        .expect("reply");
    assert!(matched(&after, Some(0), 0));
    assert!(!matched(&after, Some(1), 0));
    assert!(matched(&after, Some(2), 0));
    assert!(!matched(&after, Some(2), 1));
    assert!(!matched(&after, Some(3), 0));
}
