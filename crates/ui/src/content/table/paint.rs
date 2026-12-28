use super::motion::{Drawing, Row};
use super::{Cells, GridState, Layout, Palette, TableError, Viewport};
use gpui::{
    Div, FontWeight, Role, Stateful, div, linear_color_stop, linear_gradient, prelude::*, px, rgb,
};
use pell_views::surface::table::{Cell, CellKind, MAX_CELLS};
use std::ops::Range;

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
struct Selection {
    cell: Option<super::DisplayCell>,
    focused: bool,
    top: f32,
    scale: f32,
    parting: bool,
}

// Only record-backed cells can be selected. A generated heading has no row.
pub(super) fn cell_state(
    cell: Option<super::DisplayCell>,
    row: Option<usize>,
    column: usize,
    focused: bool,
    parting: bool,
) -> (bool, bool) {
    let selected = cell.is_some_and(|cell| Some(cell.row) == row && cell.column == column);
    (selected, selected && focused && !parting)
}

pub(super) fn rows(
    grid: &GridState<'_, impl super::Deref<Target = super::TablePane>>,
    layout: &Layout<'_>,
    view: Viewport,
    focused: bool,
    p: Palette,
    drawing: &Drawing,
    scale: f32,
) -> Result<Div, TableError> {
    let selection = Selection {
        cell: super::selected(grid),
        focused,
        top: layout.heading().start,
        scale,
        parting: drawing.lift.is_some(),
    };
    let mut plane = div().absolute().inset_0();
    let mut body = rect(0.0..view.width, layout.body_top()..view.height).overflow_hidden();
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
    plane = plane.child(row(layout, view, &heading, None, selection, p));
    if view.header {
        let h = layout.heading();
        plane = plane.child(
            rect(layout.gutter().start..edge - 12. * zoom, h.clone())
                .text_right()
                .line_height(px(h.end - h.start - 1.))
                .text_size(px(11. * zoom))
                .text_color(rgb(p.quiet))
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
    if let Some(top) = drawing.slot {
        let y = top - layout.body_top();
        body = body.child(
            rect(heading_start(layout)..end, y..y + height - 1.)
                .rounded(px(8. * zoom))
                .bg(rgb(p.hover)),
        );
    }
    while !visible.is_empty() {
        let start = visible.start;
        visible.start = visible.end.min(start + batch);
        let windows = request(start..visible.start)?;
        for index in start..visible.start {
            let state = &drawing.rows[index - layout.rows().start];
            let y = layout.row(index).expect("visible row").start - layout.body_top();
            let selected = selection.cell.is_some_and(|cell| cell.row == index);
            if !selection.parting && (selected || state.hot) {
                let radius = px(8. * zoom);
                body = body.child(
                    rect(heading_start(layout)..right, y..y + height - 1.)
                        .rounded_tl(radius)
                        .rounded_bl(radius)
                        .when(layout.is_fitted(), |band| band.rounded(radius))
                        .bg(rgb(p.hover)),
                );
            }
            body = body.child(gutter(
                layout,
                index,
                grid.file_record(index).ok_or(TableError::Stale)?,
                state,
                selected && !selection.parting,
                p,
            ));
            if drawing.lift.is_none_or(|(source, _, _)| source != index) {
                let line = Selection {
                    top: y + state.offset,
                    ..selection
                };
                body = body.child(row(layout, view, &windows, Some(index), line, p));
            }
        }
    }
    plane = plane.child(body);
    if !pinned.is_empty() {
        let bottom = if layout.is_fitted() {
            layout
                .rows()
                .last()
                .and_then(|i| layout.row(i))
                .map_or(layout.body_top(), |r| r.end)
        } else {
            view.height
        };
        let edge = layout.boundary();
        plane = plane.child(rect(edge - 1.0..edge, layout.heading().start..bottom).bg(rgb(p.line)));
    }
    if let Some((source, place, top)) = drawing.lift {
        // The source may have scrolled out of the visible window.
        let windows = request(source..source + 1)?;
        let left = (heading_start(layout) - 6. * zoom).max(0.);
        let line = Selection {
            top: 0.,
            ..selection
        };
        let record = grid.file_record(place).ok_or(TableError::Stale)?;
        let mut slab = rect(left..end, top..top + height - 1.)
            .rounded(px(10. * zoom))
            .overflow_hidden()
            .bg(rgb(p.card))
            .shadow_md()
            .child(
                rect(-left..view.width - left, 0.0..height)
                    .child(row(layout, view, &windows, Some(source), line, p))
                    .child(
                        rect(layout.gutter().start..edge - 12. * zoom, 0.0..height)
                            .text_right()
                            .line_height(px(height - 1.))
                            .text_size(px(11. * zoom))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(p.accent))
                            .child(record.to_string()),
                    ),
            );
        if !pinned.is_empty() {
            let x = layout.boundary() - left;
            slab = slab.child(rect(x - 1.0..x, 0.0..height).bg(rgb(p.line)));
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
    selected: bool,
    p: Palette,
) -> Div {
    let zoom = layout.zoom();
    let height = layout.row_height();
    let y = layout.row(index).expect("visible row").start - layout.body_top();
    let span = layout.gutter();
    let width = span.end - span.start;
    let mut strip = rect(span, y..y + height)
        .overflow_hidden()
        .when(state.movable, |el| el.cursor(gpui::CursorStyle::OpenHand))
        .child(
            rect(0.0..width - 12. * zoom, 0.0..height)
                .text_right()
                .line_height(px(height - 1.))
                .text_color(
                    rgb(if selected { p.accent } else { p.quiet }).opacity(state.opacity.number),
                )
                .text_size(px(11. * zoom))
                .font_weight(if selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .child(record.to_string()),
        );
    if state.opacity.grip > 0. {
        for dot in 0..6 {
            let x = width - (19. - (dot % 2) as f32 * 4.) * zoom;
            let y = height / 2. + ((dot / 2) as f32 * 4. - 5.) * zoom;
            strip = strip.child(
                rect(x..x + 2. * zoom, y..y + 2. * zoom)
                    .rounded_full()
                    .bg(rgb(p.quiet).opacity(state.opacity.grip)),
            );
        }
    }
    strip
}

fn row(
    layout: &Layout<'_>,
    view: Viewport,
    windows: &[Cells; 2],
    index: Option<usize>,
    selection: Selection,
    p: Palette,
) -> Stateful<Div> {
    let zoom = layout.zoom();
    let gutter = layout.gutter();
    let height = if index.is_some() {
        layout.row_height()
    } else {
        layout.heading().end - layout.heading().start
    };
    let y = selection.top..selection.top + height;
    let number = index.map_or(0, |i| i + usize::from(!view.header));
    let right = windows
        .iter()
        .rev()
        .find_map(|data| data.columns.clone().last())
        .and_then(|col| layout.column(col))
        .map_or(gutter.end, |span| span.end);
    let record_row = index.or(view.header.then_some(0));
    let mut line = rect(0.0..view.width, y)
        .id(("row", number))
        .role(Role::Row)
        .aria_row_index(number)
        .overflow_hidden()
        .line_height(px(height - 1.));
    for (data, clip) in windows.iter().zip(clips(layout, view.width)) {
        if data.columns.is_empty() {
            continue;
        }
        let mut band = rect(clip.clone(), 0.0..height).overflow_hidden();
        for col in data.columns.clone() {
            let x = layout.column(col).expect("visible column");
            let span = x.start - clip.start..x.end - clip.start;
            let (selected, active) = cell_state(
                selection.cell,
                record_row,
                col,
                selection.focused,
                selection.parting,
            );
            let cell = rect(span, 0.0..height)
                .id(("column", col))
                .aria_column_index(col)
                .role(if index.is_some() {
                    Role::GridCell
                } else {
                    Role::ColumnHeader
                });
            let (mut cell, value) = if index.is_none() && !view.header {
                let label = &data.labels[col - data.columns.start];
                let cell = cell
                    .text_size(px(11. * zoom))
                    .text_color(rgb(p.quiet))
                    .font_weight(FontWeight::MEDIUM)
                    .when(
                        selection.cell.is_some_and(|cell| cell.column == col),
                        |el| el.text_color(rgb(p.accent)).font_weight(FontWeight::BOLD),
                    )
                    .aria_label(label.accessible_name().to_owned());
                (cell, None)
            } else {
                let i = index.unwrap_or(0);
                let value = data.cell(i, col).expect("complete window");
                let name = data.accessible_name(i, col).expect("visible cell");
                let cell = cell
                    .text_size(px(13. * zoom))
                    .when(index.is_none(), |el| el.font_weight(FontWeight::SEMIBOLD))
                    .aria_selected(selected)
                    .when(active, |el| el.aria_active_descendant())
                    .aria_label(name.to_string())
                    .aria_value(value.value.clone());
                (cell, Some(value))
            };
            let width = x.end - x.start;
            let visual = |offset: f32| {
                let span = offset..offset + width;
                let ink = rect(span.clone(), 0.0..height)
                    .px(px(10. * zoom))
                    .truncate();
                let ink = if let Some(value) = value {
                    face(ink, value, p, zoom, height)
                } else {
                    ink.child(data.labels[col - data.columns.start].preview().to_owned())
                };
                if !selected || selection.parting {
                    return ink;
                }
                let (stroke, color) = if selection.focused {
                    (2., p.focus)
                } else {
                    (1., p.line)
                };
                div()
                    .absolute()
                    .inset_0()
                    .child(
                        rect(span, 0.0..height - 1.)
                            .rounded(px(8. * zoom))
                            .bg(rgb(p.selected))
                            .border(px(stroke))
                            .border_color(rgb(color)),
                    )
                    .child(ink)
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
            band = band.child(cell);
        }
        line = line.child(band);
    }
    let left = if index.is_none() {
        heading_start(layout)
    } else {
        gutter.end
    };
    let rule = |span| rect(span, height - 1.0..height);
    let color = rgb(p.line).opacity(if index.is_none() { 1. } else { 0.55 });
    if let Some(fade) = layout.fade() {
        let [fixed, ramp, moving] = rule_spans(left..right, fade, selection.scale);
        line = line.child(rule(fixed).bg(color));
        line = line.child(rule(ramp).bg(linear_gradient(
            90.,
            linear_color_stop(color.opacity(0.), 0.),
            linear_color_stop(color, 1.),
        )));
        line.child(rule(moving).bg(color))
    } else {
        line.child(rule(left..right).bg(color))
    }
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

pub(super) fn heading_start(layout: &Layout<'_>) -> f32 {
    // The outer grip can be clipped in a fitted pane. Anchor to the cells.
    layout.gutter().end - (pell_design::table::GUTTER - 14.) * layout.zoom()
}

fn face(cell: Div, value: &Cell, p: Palette, zoom: f32, height: f32) -> Div {
    if value.kind == CellKind::Missing {
        return cell.children((0..3).map(|i| {
            let x = (10. + i as f32 * 3.5) * zoom;
            rect(x..x + 2. * zoom, height / 2. - zoom..height / 2. + zoom)
                .rounded_full()
                .bg(rgb(p.quiet).opacity(0.7))
        }));
    }
    if value.kind == CellKind::Multiline {
        return cell
            .flex()
            .items_center()
            .gap(px(super::TURN_GAP * zoom))
            .child(div().min_w_0().truncate().child(value.preview().to_owned()))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(p.quiet))
                    .child(super::TURN),
            );
    }
    if value.clipped() {
        cell.child(format!("{}…", value.preview()))
    } else {
        cell.child(value.preview().to_owned())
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
