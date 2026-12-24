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
    lifted: bool,
    hot: bool,
    parting: bool,
}

pub(super) fn rows(
    grid: &GridState<'_, impl super::Deref<Target = super::TablePane>>,
    layout: &Layout<'_>,
    view: Viewport,
    focused: bool,
    p: Palette,
    drawing: &Drawing,
) -> Result<Div, TableError> {
    let selection = Selection {
        cell: super::selected(grid),
        focused,
        top: layout.heading().start,
        lifted: false,
        hot: false,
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
                state,
                selected && !selection.parting,
                p,
            ));
            if drawing.lift.is_none_or(|(source, _, _)| source != index) {
                let line = Selection {
                    top: y + state.offset,
                    hot: state.hot,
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
            lifted: true,
            ..selection
        };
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
                            .child((place + 1).to_string()),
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

fn gutter(layout: &Layout<'_>, index: usize, state: &Row, selected: bool, p: Palette) -> Div {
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
                .child((index + 1).to_string()),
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
    let active = selection.cell.filter(|cell| Some(cell.row) == record_row);
    let highlighted = index.is_some() && !selection.parting && (active.is_some() || selection.hot);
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
            let selected = active.is_some_and(|cell| cell.column == col);
            if selected && !selection.parting {
                let (stroke, color) = if selection.focused {
                    (2., p.focus)
                } else {
                    (1., p.line)
                };
                band = band.child(
                    rect(span.clone(), 0.0..height - 1.)
                        .rounded(px(8. * zoom))
                        .bg(rgb(p.selected))
                        .border(px(stroke))
                        .border_color(rgb(color)),
                );
            }
            let cell = rect(span, 0.0..height)
                .id(("column", col))
                .aria_column_index(col)
                .role(if index.is_some() {
                    Role::Cell
                } else {
                    Role::ColumnHeader
                })
                .px(px(10. * zoom))
                .truncate();
            let cell = if index.is_none() && !view.header {
                let label = &data.labels[col - data.columns.start];
                cell.text_size(px(11. * zoom))
                    .text_color(rgb(p.quiet))
                    .font_weight(FontWeight::MEDIUM)
                    .when(
                        selection.cell.is_some_and(|cell| cell.column == col),
                        |el| el.text_color(rgb(p.accent)).font_weight(FontWeight::BOLD),
                    )
                    .aria_label(label.accessible_name().to_owned())
                    .child(label.preview().to_owned())
            } else {
                let i = index.unwrap_or(0);
                let value = data.cell(i, col).expect("complete window");
                let name = data.accessible_name(i, col).expect("visible cell");
                let cell = cell
                    .text_size(px(13. * zoom))
                    .when(index.is_none(), |el| el.font_weight(FontWeight::SEMIBOLD))
                    .aria_selected(selected)
                    .aria_label(name.to_string())
                    .aria_value(value.value.clone());
                face(cell, value, p, zoom, height)
            };
            band = band.child(cell);
        }
        line = line.child(band);
    }
    let left = if index.is_none() {
        heading_start(layout)
    } else {
        gutter.end
    };
    line = line.child(
        rect(left..right, height - 1.0..height).bg(rgb(p.line).opacity(if index.is_none() {
            1.
        } else {
            0.55
        })),
    );
    // The moving rule fades with the text. The fixed band ends at the fade origin.
    if let Some(fade) = layout.fade() {
        let paper = rgb(if selection.lifted {
            p.card
        } else if highlighted {
            p.hover
        } else {
            p.paper
        });
        line = line.child(rect(fade, 0.0..height).bg(linear_gradient(
            90.,
            linear_color_stop(paper, 0.),
            linear_color_stop(paper.opacity(0.), 1.),
        )));
    }
    line
}

pub(super) fn heading_start(layout: &Layout<'_>) -> f32 {
    // The outer grip can be clipped in a fitted pane. Anchor to the cells.
    layout.gutter().end - (pell_design::table::GUTTER - 14.) * layout.zoom()
}

fn face(cell: Stateful<Div>, value: &Cell, p: Palette, zoom: f32, height: f32) -> Stateful<Div> {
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
