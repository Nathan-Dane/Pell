//! The style panel borrows the live table but owns a separate viewport.
//! Dropping this state leaves the document renderer and pane cursor untouched.
use super::super::{
    Area, Bounds, Frame, GridState, Hit, Layout, Metrics, Motion, Renderer, Scroll, SurfaceKey,
    TABULAR, TablePane, Widths, current, paint, shifted,
};
use super::{Host, Palette, grid, scan_numbers};
use gpui::{
    ClickEvent, Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    ScrollEvent, Window, div, point, prelude::*, px,
};
use pell_design::table::{Columns, PREVIEW_CLEARANCE, Viewport};
use pell_views::table_style::{Role, Style};
use std::{cell::Cell, rc::Rc};

type Live<'a, 'b> = GridState<'a, &'b mut TablePane>;

pub(super) struct Stage {
    // Capture once, so stepping through styles never compounds a previous fit.
    zoom: f32,
    first: Option<f32>,
    opening: Option<Vec<f32>>,
    drag: Option<f32>,
    mouse: Option<Target>,
    touch: Option<Target>,
    touch_in_grid: Rc<Cell<bool>>,
    sizes: Vec<f32>,
    widths: Option<Widths>,
    scroll: Scroll,
    painted: Option<Rc<Painted>>,
    transition: paint::Transition,
}

struct Painted {
    key: SurfaceKey,
    style: Style,
    manual: Vec<Option<f32>>,
    origin: Point<Pixels>,
    frame: Frame,
    columns: Option<Columns>,
    scroll: Scroll,
    vertical: bool,
    bar: Option<Scrollbar>,
}

impl Stage {
    fn new(renderer: &Renderer, live: &Live<'_, '_>, top: Pixels) -> Self {
        let normal = renderer
            .frame
            .as_ref()
            .zip(renderer.widths.as_ref())
            .filter(|(_, widths)| widths.key == live.index_key())
            .map(|(frame, widths)| frame.geometry.layout(&widths.columns, current(live)));
        let zoom = normal.as_ref().map_or(1., Layout::zoom);
        let first = normal
            .as_ref()
            .map(|layout| top.as_f32() + layout.heading().start);
        let opening = normal
            .as_ref()
            .filter(|layout| !layout.is_fitted())
            .and_then(|layout| {
                let columns = &renderer.widths.as_ref()?.columns;
                (0..live.index().columns())
                    .map(|i| columns.column_size(layout, i).map(|size| size.0))
                    .collect()
            });
        Self {
            zoom,
            opening,
            first,
            drag: None,
            mouse: None,
            touch: None,
            touch_in_grid: Rc::default(),
            sizes: Vec::new(),
            widths: None,
            scroll: current(live),
            painted: None,
            transition: paint::Transition::default(),
        }
    }

    fn accepts(&self, painted: &Rc<Painted>, live: &Live<'_, '_>) -> bool {
        self.painted
            .as_ref()
            .is_some_and(|p| Rc::ptr_eq(p, painted))
            && painted.matches(live)
            && self.widths.as_ref().is_some_and(|w| {
                w.key == live.index_key() && w.previews.metrics.matches(&Metrics::new(live))
            })
    }

    fn draw(
        &mut self,
        live: &Live<'_, '_>,
        renderer: &Renderer,
        p: Palette,
        (bounds, sheet): (gpui::Bounds<Pixels>, Option<f32>),
        window: &Window,
        base: &crate::surfaces::Layer,
    ) -> Option<(Div, Rc<Painted>)> {
        self.painted = None;
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        if width <= 0. || height <= 0. {
            return None;
        }
        let mut motion = Motion::default();
        let area = Area {
            width,
            height,
            usable: Bounds {
                left: 0.,
                top: 0.,
                right: width,
                bottom: height,
            },
            motion: &mut motion,
            passive: true,
            movable: false,
        };
        let mut frame = Frame::new(live, &area, window.scale_factor());
        let mut font = window.text_style().font();
        font.features = TABULAR.clone();
        self.widths = Widths::measure(self.widths.take(), live, &font, &frame, window);
        let widths = self.widths.as_ref()?;
        let manual = live.column_widths();
        self.sizes.clear();
        self.sizes.extend(
            widths
                .previews
                .natural
                .iter()
                .enumerate()
                .map(|(i, &natural)| manual.get(i).copied().flatten().unwrap_or(natural.max(48.))),
        );
        let sizes = self.sizes.as_slice();
        let first = self.first.map(|y| y - bounds.origin.y.as_f32());
        // Retain the renderer's actual fitted edges, including pixel-snapped
        // row heights and stretched columns. Only translate the painted layer.
        let retained = renderer
            .frame
            .as_ref()
            .zip(renderer.widths.as_ref())
            .filter(|(old, w)| {
                old.key == live.surface_key()
                    && w.key == live.index_key()
                    && old.geometry.scale == frame.scale
                    && old.geometry.view.row_numbers == frame.view.row_numbers
                    && old.geometry.view.compact == frame.view.compact
                    && old.geometry.view.header == frame.view.header
                    && old.geometry.view.records == frame.view.records
            })
            .and_then(|(old, w)| {
                let mut view = old.geometry.view;
                view.pins = frame.view.pins;
                let layout = w.columns.layout(
                    view,
                    Scroll::default(),
                    old.geometry.usable,
                    old.geometry.scale,
                );
                let offset = translation(
                    &layout,
                    sizes,
                    width,
                    height,
                    header_position(first?, sheet),
                    frame.scale,
                )?;
                Some((view, offset))
            });
        let (columns, offset, vertical) = if let Some((view, offset)) = retained {
            frame.view = view;
            (None, offset, false)
        } else {
            // Overflow uses the document's regular widths. Measuring every
            // zoom for a possible fit can widen those by a point or two.
            let original = renderer
                .widths
                .as_ref()
                .filter(|w| {
                    w.key == live.index_key()
                        && w.previews.metrics.matches(&widths.previews.metrics)
                })
                .and(self.opening.as_deref());
            let (columns, mut offset, vertical) = place(
                &mut frame.view,
                sizes,
                self.zoom,
                first,
                manual,
                original,
                sheet,
            )?;
            if vertical && sheet.is_none() {
                clear_window_buttons(
                    &mut frame.view,
                    &columns,
                    &mut offset,
                    bounds,
                    pell_platform::caption(window),
                    window.viewport_size().width,
                );
            }
            (Some(columns), offset, vertical)
        };
        if !vertical {
            self.scroll.record = 0;
            self.scroll.offset = 0.;
        }
        let mut layout = match &columns {
            Some(columns) => columns.preview_layout(frame.view, self.scroll),
            None => {
                self.scroll.x = 0.;
                frame.usable = renderer.frame.as_ref()?.geometry.usable;
                frame.layout(&renderer.widths.as_ref()?.columns, self.scroll)
            }
        };
        self.scroll = layout.scroll();
        let bar = columns
            .as_ref()
            .and_then(|columns| Scrollbar::new(columns, frame.view, &layout));
        if bar.is_none() {
            self.drag = None;
        }
        // The panel floats over the document. Use the window edge for
        // painting, but keep the smaller frame for input and scrolling.
        let mut paint_frame = Frame { ..frame };
        if columns.is_some() {
            let viewport = window.viewport_size();
            let origin = bounds.origin + offset;
            let view = &mut paint_frame.view;
            view.width = view.width.max((viewport.width - origin.x).as_f32());
            view.height = view.height.max((viewport.height - origin.y).as_f32());
            layout.extend_preview_paint(view.width, view.height);
        }
        let drawing = motion.sample(&layout, paint_frame.view, true);
        let rows = paint::rows(
            live,
            &layout,
            &paint_frame,
            None,
            p,
            &drawing,
            paint::Artwork {
                base,
                lift: &motion.glass.layer,
                widths,
                layers: self.transition.layers(),
            },
        )
        .ok()?;
        let content = div()
            .absolute()
            .left(offset.x)
            .top(offset.y)
            .w(px(paint_frame.view.width))
            .h(px(paint_frame.view.height))
            .font(font)
            .child(rows);
        let content = div()
            .absolute()
            .inset_0()
            .child(content)
            .children(bar.map(|b| {
                b.paint(p, sheet.is_some()).when(base.enabled(), |d| {
                    d.child(paint::rounded_fill(base, p.quiet, 0.65, 3.))
                })
            }))
            .when(base.enabled(), |d| d.child(base.end_base()));
        let painted = Rc::new(Painted {
            key: live.surface_key(),
            style: live.style().clone(),
            manual: live.column_widths().to_vec(),
            origin: bounds.origin + offset,
            frame,
            columns,
            scroll: self.scroll,
            vertical,
            bar,
        });
        self.painted = Some(painted.clone());
        Some((content, painted))
    }
}

fn translation(
    layout: &Layout<'_>,
    sizes: &[f32],
    width: f32,
    height: f32,
    first: f32,
    scale: f32,
) -> Option<Point<Pixels>> {
    if !layout.is_fitted() {
        return None;
    }
    let left = layout.grip_start();
    let right = layout.column(sizes.len().checked_sub(1)?)?.end;
    let room = width - (right - left);
    let bottom = layout.body_top() + layout.rows().len() as f32 * layout.row_height();
    let y = first - layout.heading().start;
    if room < 40. * layout.zoom()
        || first < 0.
        || bottom + y + PREVIEW_CLEARANCE > height
        || sizes.iter().enumerate().any(|(i, size)| {
            layout
                .column(i)
                .is_none_or(|c| c.end - c.start + 1. < *size * layout.zoom())
        })
    {
        return None;
    }
    Some(point(
        px(((room / 2. - left) * scale).round() / scale),
        px(y),
    ))
}

// Use the normal grid's scrolling layout for pin limits, row windows and hit
// testing. Keep the opening baseline as close as the new bounds allow.
fn place(
    view: &mut Viewport,
    sizes: &[f32],
    zoom: f32,
    first: Option<f32>,
    manual: &[Option<f32>],
    original: Option<&[f32]>,
    sheet: Option<f32>,
) -> Option<(Columns, Point<Pixels>, bool)> {
    let natural = sizes.iter().sum::<f32>();
    let probe = Columns::new(&[], 1.)?;
    let normal = probe.layout(*view, Scroll::default());
    let gutter = normal.gutter().end;
    // The gutter includes a 20pt insertion strip outside the visible table.
    // The style stage reserves 18pt on either side and 20pt above and below.
    let lead = gutter - 20.;
    let least = lead + natural;
    let across = ((view.width - 36.) / least).min((view.width - 18.) / (least + 20.));
    let down = (view.height - 40.) / (normal.row_height() * view.records.max(1) as f32);
    let fit = zoom.min(across).min(down);

    let (columns, x) = if fit >= 0.9 {
        let left = ((view.width - least * fit) / 2.).min(view.width - (least + 20.) * fit);
        // Columns uses an unscaled gutter and trailing clearance. Translate
        // both hit testing and paint, leaving clearance beyond the clip.
        let x = left + lead * fit - gutter;
        view.width = (view.width - x).max(gutter + natural * fit + 20.);
        (Columns::new(sizes, fit)?, x)
    } else {
        let regular = original
            .unwrap_or(sizes)
            .iter()
            .enumerate()
            .map(|(i, width)| {
                manual
                    .get(i)
                    .copied()
                    .flatten()
                    .unwrap_or(width.clamp(48., 248.))
            })
            .collect::<Vec<_>>();
        if sheet.is_none() && regular.iter().sum::<f32>() + gutter + 20. > view.width {
            view.height = (view.height - BAR_LANE).max(0.);
        }
        (Columns::new(&regular, 1.)?, 0.)
    };
    let layout = columns.preview_layout(*view, Scroll::default());
    let top = layout.body_top();
    let tall =
        top + layout.row_height() * view.records.saturating_sub(usize::from(view.header)) as f32;
    // The sheet moves over the rows. Interpolate from the original header
    // even while all rows still fit, so crossing that threshold has no jump.
    let y = if sheet.is_some() {
        let top = header_position(first.unwrap_or(HEADER_TOP), sheet);
        (top - layout.heading().start).clamp(0., view.height)
    } else {
        first
            .map_or(
                (view.height - tall - layout.heading().start) / 2.,
                |first| first - layout.heading().start,
            )
            .clamp(0., (view.height - tall).max(0.))
    };
    view.height -= y;
    let vertical = tall + PREVIEW_CLEARANCE > view.height;
    Some((columns, point(px(x), px(y)), vertical))
}

const HEADER_TOP: f32 = crate::frame::TOP + crate::frame::GROUP + crate::frame::CLEAR;
const BAR_LANE: f32 = 16.;
const BAR_HEIGHT: f32 = 6.;

fn header_position(first: f32, sheet: Option<f32>) -> f32 {
    first + (HEADER_TOP - first) * sheet.unwrap_or(0.)
}

fn sheet_progress(width: Pixels, progress: f32, reduced: bool) -> Option<f32> {
    (width <= px(pell_design::placement::COMPACT_WIDTH)).then_some(if reduced {
        1.
    } else {
        progress
    })
}

// Overflow can push the fixed header up into the traffic lights. Shorten
// the scrolling viewport by exactly the translation so its bottom stays put.
fn clear_window_buttons(
    view: &mut Viewport,
    columns: &Columns,
    offset: &mut Point<Pixels>,
    bounds: gpui::Bounds<Pixels>,
    caption: pell_platform::Caption,
    client: Pixels,
) {
    use crate::chrome::Chrome;
    let Some(lights) = Chrome::lights(caption, client) else {
        return;
    };
    if bounds.left() >= lights.right() || bounds.right() <= lights.left() {
        return;
    }
    let heading = columns
        .preview_layout(*view, Scroll::default())
        .heading()
        .start;
    let top = bounds.top() + offset.y + px(heading);
    let header = px(HEADER_TOP);
    let shift = (header - top).clamp(px(0.), px(view.height));
    offset.y += shift;
    view.height -= shift.as_f32();
}

/// The thumb tracks only the scrolling columns. Query the layout for its
/// limit so both dragging and the wheel include the final column clearance.
#[derive(Clone, Copy)]
struct Scrollbar {
    start: f32,
    travel: f32,
    thumb: f32,
    left: f32,
    limit: f32,
}

impl Scrollbar {
    fn new(columns: &Columns, view: Viewport, layout: &Layout<'_>) -> Option<Self> {
        let limit = columns
            .layout(
                view,
                Scroll {
                    x: f32::MAX,
                    ..layout.scroll()
                },
            )
            .scroll()
            .x;
        let start = layout.boundary();
        let width = view.width - start - 8.;
        if limit < 0.01 || width <= 24. {
            return None;
        }
        let thumb = (width * width / (width + limit)).max(24.);
        let travel = width - thumb;
        Some(Self {
            start,
            travel,
            thumb,
            left: start + travel * (layout.scroll().x / limit),
            limit,
        })
    }

    fn scroll(self, x: f32, grab: f32) -> f32 {
        ((x - grab - self.start) / self.travel).clamp(0., 1.) * self.limit
    }

    fn hit(self, bounds: gpui::Bounds<Pixels>, at: Point<Pixels>) -> bool {
        bounds.contains(&at)
            && at.x >= bounds.left() + px(self.start)
            && at.y >= bounds.bottom() - px(BAR_LANE)
    }

    fn bottom(floating: bool) -> f32 {
        if floating {
            3.
        } else {
            (BAR_LANE - BAR_HEIGHT) / 2.
        }
    }

    fn paint(self, p: Palette, floating: bool) -> Div {
        div()
            .absolute()
            .left(px(self.left))
            .bottom(px(Self::bottom(floating)))
            .w(px(self.thumb))
            .h(px(BAR_HEIGHT))
            .rounded(px(3.))
            .bg(gpui::rgb(p.quiet))
            .opacity(0.65)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Bar,
    Cell(usize, usize, Role),
}

fn activation(pressed: Option<Target>, released: Option<Target>) -> Option<Role> {
    match released {
        Some(Target::Cell(_, _, role)) if pressed == released => Some(role),
        _ => None,
    }
}

// A tap is dispatched as two separate mouse events. Capture both before
// the panel can handle them, even if the contact began over empty grid space.
fn crosses_grid(touch: bool, started_inside: bool, ends_inside: bool) -> bool {
    touch && started_inside && !ends_inside
}

fn guard_taps(start: Rc<Cell<bool>>, bounds: gpui::Bounds<Pixels>) -> gpui::Canvas<()> {
    gpui::canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let contact = start.clone();
            window.on_mouse_event(move |event: &gpui::TouchDragEvent, phase, _, _| {
                if phase.capture() && event.phase == gpui::TouchPhase::Started {
                    contact.set(bounds.contains(&event.start_position));
                }
            });
            let down = start.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase.capture()
                    && crosses_grid(
                        window.last_input_was_touch(),
                        down.get(),
                        bounds.contains(&event.position),
                    )
                {
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                if phase.capture()
                    && crosses_grid(
                        window.last_input_was_touch(),
                        start.get(),
                        bounds.contains(&event.position),
                    )
                {
                    cx.stop_propagation();
                }
            });
        },
    )
}

impl Painted {
    fn matches(&self, live: &GridState<'_, impl std::ops::Deref<Target = TablePane>>) -> bool {
        self.key == live.surface_key()
            && self.frame.view.pins == live.layout_pins()
            && self.frame.view.row_numbers == live.row_numbers()
            && self.manual == live.column_widths()
            && &self.style == live.style()
    }

    fn target(
        &self,
        bounds: gpui::Bounds<Pixels>,
        at: Point<Pixels>,
        renderer: &Renderer,
        live: &GridState<'_, impl std::ops::Deref<Target = TablePane>>,
    ) -> Option<Target> {
        if !bounds.contains(&at) {
            return None;
        }
        if self.bar.is_some_and(|bar| bar.hit(bounds, at)) {
            return Some(Target::Bar);
        }
        let local = at - self.origin;
        let layout = match &self.columns {
            Some(columns) => columns.preview_layout(self.frame.view, self.scroll),
            None => self
                .frame
                .layout(&renderer.widths.as_ref()?.columns, self.scroll),
        };
        let Hit::Cell { row, column } = layout.hit(local.x.as_f32(), local.y.as_f32())? else {
            return None;
        };
        let view = self.frame.view;
        let skin = live
            .style()
            .resolve(paint::style_layout(live, view, &layout), Default::default());
        let kind = if view.header && row == 0 {
            pell_views::table_style::Row::Header
        } else {
            pell_views::table_style::Row::Body(row - usize::from(view.header))
        };
        let numeric = live.numeric_scales().is_some_and(|s| s[column].is_some());
        Some(Target::Cell(
            row,
            column,
            skin.cell(kind, column, numeric, None, 0xffffff)?.role,
        ))
    }
}

impl Host {
    fn preview_press(
        &mut self,
        painted: &Rc<Painted>,
        bounds: gpui::Bounds<Pixels>,
        at: Point<Pixels>,
        touch: bool,
    ) {
        let Some(scene) = self.table.as_mut() else {
            return;
        };
        let Some(stage) = scene.stage.as_mut() else {
            return;
        };
        let renderer = &scene.renderer;
        stage.drag = None;
        let target = grid(&mut self.sessions).and_then(|live| {
            if !stage.accepts(painted, &live) || stage.scroll != painted.scroll {
                return None;
            }
            painted.target(bounds, at, renderer, &live)
        });
        if touch {
            stage.touch = target;
        } else {
            stage.mouse = target;
        }
    }

    pub(crate) fn clear_style_grid(&mut self) {
        if let Some(scene) = self.table.as_mut()
            && scene.stage.take().is_some()
            && let Some(mut live) = grid(&mut self.sessions)
            && live.index_key() == scene.index
        {
            live.set_pinned_preview(false);
        }
    }

    pub(crate) fn style_grid(
        &mut self,
        p: Palette,
        bounds: gpui::Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let root = div().relative().size_full();
        let reduced = cx.reduce_motion() || pell_platform::reduced_motion();
        let progress = self.style_progress();
        let sheet = sheet_progress(window.viewport_size().width, progress, reduced);
        let (Some(scene), Some(mut live)) = (self.table.as_mut(), grid(&mut self.sessions)) else {
            return root;
        };
        if scene.index != live.index_key() {
            scene.stage = None;
            return root;
        }
        scan_numbers(&mut live, cx);
        let renderer = &scene.renderer;
        let top = scene.desktop.map_or(px(0.), |d| d.0);
        let stage = scene
            .stage
            .get_or_insert_with(|| Box::new(Stage::new(renderer, &live, top)));
        let root = root.child(guard_taps(stage.touch_in_grid.clone(), bounds));
        if stage
            .transition
            .sample(live.style(), reduced, std::time::Instant::now())
        {
            window.request_animation_frame();
        }
        // During entry and exit, faded window chrome paints below the grid.
        // Only a settled stage has a fully known base.
        if progress == 1.
            && p.theme
                .local_surface(pell_design::appearance::SurfaceRole::Island)
                .is_some()
            && let Some(materials) = &self.materials
        {
            self.local.enable(materials, cx);
        }
        let Some((content, painted)) = stage.draw(
            &live,
            renderer,
            p,
            (bounds, sheet),
            window,
            &self.local.layer,
        ) else {
            return root;
        };
        // Observe the initial contact without claiming the gesture. GPUI
        // synthesizes both mouse events for a tap at the release position.
        let contact = painted.clone();
        let touch = cx.listener(move |host, event: &gpui::TouchDragEvent, _, _| {
            if event.phase == gpui::TouchPhase::Started && host.style_open() {
                host.preview_press(&contact, bounds, event.start_position, true);
            }
        });
        let wheel = painted.clone();
        let press = painted.clone();
        let movement = painted.clone();
        root.child(
            div()
                .id("table-style-grid")
                .absolute()
                .inset_0()
                .role(gpui::Role::Grid)
                .aria_label(live.accessible_name())
                .aria_row_count(live.display_rows() + usize::from(!live.header()))
                .aria_column_count(live.index().columns())
                .child(content)
                .child(gpui::canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        window.on_mouse_event(
                            move |event: &gpui::TouchDragEvent, phase, window, cx| {
                                if phase.capture() {
                                    touch(event, window, cx);
                                }
                            },
                        );
                    },
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |host, event: &MouseDownEvent, window, cx| {
                        if !host.style_open() {
                            return;
                        }
                        let touch = window.last_input_was_touch();
                        if !touch {
                            host.preview_press(&press, bounds, event.position, false);
                        }
                        let Some(stage) =
                            host.table.as_mut().and_then(|scene| scene.stage.as_mut())
                        else {
                            return;
                        };
                        let original = if touch { stage.touch } else { stage.mouse };
                        if original != Some(Target::Bar) {
                            return;
                        }
                        let Some(bar) = press.bar.filter(|bar| bar.hit(bounds, event.position))
                        else {
                            return;
                        };
                        let x = (event.position.x - bounds.left()).as_f32();
                        let Some(live) = grid(&mut host.sessions) else {
                            return;
                        };
                        if !stage.accepts(&press, &live) {
                            return;
                        }
                        let grab = if (bar.left..=bar.left + bar.thumb).contains(&x) {
                            x - bar.left
                        } else {
                            bar.thumb / 2.
                        };
                        stage.drag = Some(grab);
                        stage.scroll.x = bar.scroll(x, grab);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_move(
                    cx.listener(move |host, event: &MouseMoveEvent, window, cx| {
                        if !host.style_open() {
                            return;
                        }
                        let Some(stage) =
                            host.table.as_mut().and_then(|scene| scene.stage.as_mut())
                        else {
                            return;
                        };
                        let (Some(grab), Some(bar)) = (stage.drag, movement.bar) else {
                            return;
                        };
                        if event.pressed_button != Some(MouseButton::Left)
                            || !window.is_window_active()
                        {
                            stage.drag = None;
                            return;
                        }
                        let Some(live) = grid(&mut host.sessions) else {
                            return;
                        };
                        if !stage.accepts(&movement, &live) {
                            return;
                        }
                        stage.scroll.x =
                            bar.scroll((event.position.x - bounds.origin.x).as_f32(), grab);
                        cx.notify();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|host, _, _, _| {
                        if let Some(stage) =
                            host.table.as_mut().and_then(|scene| scene.stage.as_mut())
                        {
                            stage.drag = None;
                        }
                    }),
                )
                .on_scroll(cx.listener(move |host, event: &ScrollEvent, _, cx| {
                    if !host.style_open() {
                        return;
                    }
                    let Some(stage) = host.table.as_mut().and_then(|scene| scene.stage.as_mut())
                    else {
                        return;
                    };
                    let Some(live) = grid(&mut host.sessions) else {
                        return;
                    };
                    if !stage.accepts(&wheel, &live) {
                        return;
                    }
                    cx.stop_propagation();
                    let view = wheel.frame.view;
                    let Some(columns) = &wheel.columns else {
                        return;
                    };
                    let height = columns.preview_layout(view, stage.scroll).row_height();
                    let delta = event.delta.pixel_delta(px(height));
                    let (x, y) = if (event.modifiers.shift
                        || (!wheel.vertical && wheel.bar.is_some()))
                        && delta.x == px(0.)
                    {
                        (-delta.y.as_f32(), 0.)
                    } else {
                        (-delta.x.as_f32(), -delta.y.as_f32())
                    };
                    let next = shifted(
                        stage.scroll,
                        usize::from(view.header),
                        height,
                        x,
                        if wheel.vertical { y } else { 0. },
                    );
                    stage.scroll = columns.preview_layout(view, next).scroll();
                    cx.notify();
                }))
                .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
                    if !host.style_open() || event.is_right_click() {
                        return;
                    }
                    let Some(scene) = host.table.as_ref() else {
                        return;
                    };
                    let Some(stage) = scene.stage.as_ref() else {
                        return;
                    };
                    let Some(live) = grid(&mut host.sessions) else {
                        return;
                    };
                    if !stage.accepts(&painted, &live) || stage.scroll != painted.scroll {
                        return;
                    }
                    let released = painted.target(bounds, event.position(), &scene.renderer, &live);
                    let original = match event {
                        ClickEvent::Keyboard(_) => released,
                        ClickEvent::Mouse(_) if !window.last_input_was_touch() => stage.mouse,
                        _ => stage.touch,
                    };
                    if original == Some(Target::Bar) || released == Some(Target::Bar) {
                        cx.stop_propagation();
                        return;
                    }
                    if let Some(role) = activation(original, released) {
                        cx.stop_propagation();
                        host.style_hit(role, window, cx);
                    }
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::presentation::gallery_table::{COMMA, synthetic};

    fn viewport(width: f32) -> Viewport {
        Viewport {
            width,
            height: 800.,
            header: true,
            row_numbers: true,
            compact: false,
            records: 4,
            pins: 1,
        }
    }

    #[test]
    fn paint_continues_under_the_panel_without_moving_the_grid_or_its_hit_targets() {
        let columns = Columns::new(&[120.; 9], 1.).expect("wide table");
        let mut view = viewport(366.);
        view.records = 100;
        view.height = 246.;
        let mut layout = columns.preview_layout(
            view,
            Scroll {
                x: 65.,
                record: 3,
                offset: 9.,
            },
        );
        let anchor = (layout.column(0), layout.column(2), layout.row(3));
        let scroll = layout.scroll();
        let hits = layout.hit(222., 80.);
        let before = (layout.columns(), layout.rows());
        layout.extend_preview_paint(740., 611.);
        assert_eq!(layout.scroll(), scroll);
        assert_eq!((layout.column(0), layout.column(2), layout.row(3)), anchor);
        assert_eq!(layout.hit(222., 80.), hits);
        assert_eq!(layout.hit(390., 80.), None);
        assert_eq!(layout.hit(222., 310.), None);
        assert_eq!(layout.columns()[0], before.0[0]);
        assert!(layout.columns()[1].end > before.0[1].end);
        assert!(layout.rows().end > before.1.end);
        let last = layout
            .column(layout.columns()[1].end - 1)
            .expect("right edge");
        assert!(last.start < 740. && last.end >= 740.);
        let bottom = layout.row(layout.rows().end - 1).expect("bottom edge");
        assert!(bottom.start < 611. && bottom.end >= 611.);
    }

    #[test]
    fn keeps_opening_size_then_shrinks_before_scrolling() {
        for (width, expected) in [
            (866., 1.25),
            (678., 1.),
            (616., 598. / 660.),
            (612., 0.9),
            (400., 1.),
        ] {
            let mut view = viewport(width);
            let (columns, offset, vertical) =
                place(&mut view, &[120.; 5], 1.25, None, &[], None, None).expect("placement");
            let layout = columns.layout(
                view,
                Scroll {
                    x: 500.,
                    ..Scroll::default()
                },
            );
            assert_eq!(layout.zoom(), expected);
            if width == 616. {
                assert!(Scrollbar::new(&columns, view, &layout).is_none());
            }
            assert_eq!(layout.scroll().x > 0., width == 400.);
            assert!(!vertical);
            if width == 866. {
                let left = offset.x.as_f32() + layout.grip_start();
                let right = offset.x.as_f32() + layout.column(4).expect("visible").end;
                assert_eq!((left + right) / 2., width / 2.);
            }
        }
        let mut tall = viewport(866.);
        tall.records = 10000;
        let (columns, _, vertical) =
            place(&mut tall, &[120.; 5], 1.25, None, &[], None, None).expect("placement");
        assert!(vertical);
        assert!(columns.layout(tall, Scroll::default()).rows().len() < 32);
    }

    #[test]
    fn sheet_tracks_the_header_in_both_directions_even_before_rows_overflow() {
        let client = px(430.);
        assert_eq!(sheet_progress(client, 0.2, true), Some(1.));
        assert_eq!(sheet_progress(px(740.), 1., false), None);
        for (records, height, sheet_top) in [(12, 661., 296.), (8, 666., 298.)] {
            for progress in [0., 0.25, 0.5, 0.75, 1., 0.75, 0.5, 0.25, 0.] {
                let mut view = viewport(430.);
                view.pins = 0;
                view.records = records;
                let edge = height + (sheet_top - height) * progress;
                view.height = edge;
                let (columns, offset, vertical) = place(
                    &mut view,
                    &[120.; 5],
                    1.,
                    Some(105.),
                    &[],
                    None,
                    sheet_progress(client, progress, false),
                )
                .expect("moving sheet layout");
                let layout = columns.preview_layout(view, Scroll::default());
                let y = offset.y.as_f32();
                assert_eq!(layout.heading().start + y, 105. - (105. - 58.) * progress);
                assert_eq!(view.height + y, edge);
                if progress != 1. {
                    continue;
                }
                assert!(vertical);
                assert_eq!(layout.body_top() + y, 90.);
                assert_eq!(layout.row(6).expect("sixth visible row").end + y, 282.);
                assert_eq!(layout.hit(80., 31. - y), None);
                assert_eq!(
                    layout.hit(80., 83. - y),
                    Some(Hit::Cell { row: 0, column: 0 })
                );
                assert_eq!(
                    layout.hit(80., 275. - y),
                    Some(Hit::Cell { row: 6, column: 0 })
                );
                let end = columns.preview_layout(
                    view,
                    Scroll {
                        record: usize::MAX,
                        ..Scroll::default()
                    },
                );
                assert_eq!(
                    end.row(records - 1)
                        .expect("last source row at end of preview")
                        .end
                        + y,
                    edge - 20.
                );
            }
        }
    }

    #[test]
    fn preview_scroll_limit_is_local_and_short_tables_stay_put() {
        let columns = Columns::new(&[120.; 5], 1.).expect("five fixed columns");
        let mut view = viewport(430.);
        view.height = 246.;
        let end = Scroll {
            record: usize::MAX,
            ..Scroll::default()
        };
        assert_eq!(columns.preview_layout(view, end).scroll().record, 1);
        assert_eq!(columns.preview_layout(view, end).scroll().offset, 0.);
        view.records = 12;
        let normal = columns.layout(view, end);
        let preview = columns.preview_layout(view, end);
        assert_eq!(normal.row(11).expect("last row in normal view").end, 146.);
        assert_eq!(preview.row(11).expect("last row in preview").end, 226.);
        assert_eq!(columns.layout(view, end).scroll(), normal.scroll());
    }

    #[test]
    fn floating_scrollbar_owns_presses_and_releases_above_the_sheet() {
        let mut view = viewport(430.);
        view.pins = 0;
        let columns = Columns::new(&[120.; 5], 1.).expect("five fixed columns");
        let layout = columns.layout(view, Scroll::default());
        let bar = Scrollbar::new(&columns, view, &layout).expect("horizontal overflow thumb");
        let bounds = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(430.), px(296.)));
        let bottom = bounds.bottom().as_f32() - Scrollbar::bottom(true);
        assert_eq!((bottom - BAR_HEIGHT, bottom), (287., 293.));
        assert_eq!(Scrollbar::bottom(false), 5.);
        let thumb = point(px(bar.left + 5.), px(290.));
        let row = point(px(bar.left + 5.), px(275.));
        assert!(bar.hit(bounds, thumb));
        assert!(!bar.hit(bounds, row));
        let contact = point(px(80.), px(281.));
        let release = point(px(80.), px(279.));
        assert!(bar.hit(bounds, contact));
        assert!(!bar.hit(bounds, release));
        let cell = Some(Target::Cell(6, 0, Role::Row));
        assert_eq!(activation(Some(Target::Bar), cell), None);
        assert_eq!(activation(cell, Some(Target::Bar)), None);
        assert_eq!(activation(cell, cell), Some(Role::Row));
    }

    #[test]
    fn wide_cells_fit_before_capping_and_keep_opening_widths_when_scrolled() {
        let mut wide = viewport(850.);
        let (columns, _, _) = place(&mut wide, &[450., 120.], 1., None, &[], None, None)
            .expect("wide table placement");
        let layout = columns.layout(wide, Scroll::default());
        let first = layout.column(0).expect("wide first column");
        assert_eq!(first.end - first.start, 450.);
        let mut narrow = viewport(366.);
        let (columns, _, _) = place(
            &mut narrow,
            &[450., 120., 151.],
            1.,
            None,
            &[Some(450.)],
            Some(&[450., 118., 150.]),
            None,
        )
        .expect("scrolled table placement");
        let layout = columns.layout(
            narrow,
            Scroll {
                x: 10000.,
                ..Scroll::default()
            },
        );
        let last = layout.column(2).expect("last column at scroll limit");
        assert_eq!(last.end - last.start, 150.);
        assert_eq!(layout.scroll().x, 60. + 450. + 118. + 150. + 20. - 366.);
    }

    #[test]
    fn fitted_sheet_moves_before_the_opening_position_would_clip() {
        let mut view = viewport(430.);
        view.height = 666.;
        let sizes = [64.; 2];
        let automatic = pell_design::table::Automatic::new(&sizes, Some(4))
            .expect("automatic two-column layout");
        let pane = Bounds {
            left: 0.,
            top: 0.,
            right: 430.,
            bottom: 500.,
        };
        let layout = automatic.layout(view, Scroll::default(), pane, 2.);
        assert!(translation(&layout, &sizes, 430., 298., 200., 2.).is_none());
        for progress in [0., 0.5, 1., 0.5, 0.] {
            let first = header_position(200., Some(progress));
            let offset = translation(&layout, &sizes, 430., 666. - 368. * progress, first, 2.)
                .expect("fitted sheet translation");
            assert_eq!(
                layout.heading().start + offset.y.as_f32(),
                200. - (200. - 58.) * progress
            );
        }
    }

    #[test]
    fn fitted_sheet_keeps_the_last_row_clear_or_allows_scrolling() {
        let mut view = viewport(430.);
        view.height = 580.;
        let sizes = [64.; 2];
        let automatic = pell_design::table::Automatic::new(&sizes, Some(4))
            .expect("automatic two-column layout");
        let pane = Bounds {
            left: 0.,
            top: 0.,
            right: 430.,
            bottom: 500.,
        };
        let layout = automatic.layout(view, Scroll::default(), pane, 2.);
        assert_eq!(layout.row_height(), 48.);
        assert!(translation(&layout, &sizes, 430., 279., HEADER_TOP, 2.).is_some());
        assert!(translation(&layout, &sizes, 430., 259., HEADER_TOP, 2.).is_none());
        view.height = 259.;
        let (columns, offset, vertical) = place(
            &mut view,
            &sizes,
            layout.zoom(),
            Some(200.),
            &[],
            None,
            Some(1.),
        )
        .expect("scrollable sheet placement");
        assert!(vertical);
        let end = columns.preview_layout(
            view,
            Scroll {
                record: usize::MAX,
                ..Scroll::default()
            },
        );
        assert_eq!(
            end.row(3).expect("fourth row at scroll limit").end + offset.y.as_f32(),
            239.
        );
    }

    #[test]
    fn moving_sheet_cannot_receive_a_tap_started_in_the_grid() {
        let grid =
            |height| gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(430.), px(height)));
        let at = point(px(80.), px(320.));
        let began = grid(400.).contains(&at);
        let ended = grid(296.).contains(&at);
        assert!(crosses_grid(true, began, ended));
        assert!(!crosses_grid(false, began, ended));
        assert!(!crosses_grid(true, began, began));
        assert!(!crosses_grid(true, ended, ended));
    }

    #[test]
    fn motion_cannot_transfer_a_press_to_another_cell() {
        let mut live =
            synthetic(b"key,text\na,one\nb,two\nc,three", COMMA).expect("three-row CSV fixture");
        live.set_header(true);
        let bounds = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(430.), px(296.)));
        let mut view = viewport(430.);
        view.pins = 0;
        let mut painted = Painted {
            key: live.surface_key(),
            style: live.style().clone(),
            manual: vec![],
            origin: point(px(0.), px(88.)),
            frame: Frame {
                view,
                scale: 2.,
                usable: Bounds {
                    left: 0.,
                    top: 0.,
                    right: 430.,
                    bottom: 296.,
                },
            },
            columns: Some(Columns::new(&[120.; 2], 1.).expect("two fixed columns")),
            bar: None,
            scroll: Scroll::default(),
            vertical: false,
        };
        let at = point(px(80.), px(118.));
        let renderer = Renderer::default();
        let pressed = painted.target(bounds, at, &renderer, &live);
        assert_eq!(pressed, Some(Target::Cell(0, 0, Role::Header)));
        painted.origin.y = px(50.);
        let released = painted.target(bounds, at, &renderer, &live);
        assert_eq!(released, Some(Target::Cell(1, 0, Role::Row)));
        assert_eq!(activation(pressed, released), None);
        assert_eq!(
            activation(Some(Target::Cell(2, 0, Role::Row)), released),
            None
        );
    }

    #[test]
    fn fitted_rows_only_translate_and_overflow_scrolls_to_the_last_column() {
        let mut view = viewport(1240.);
        view.records = 11;
        let sizes = [104.; 5];
        let automatic = pell_design::table::Automatic::new(&sizes, Some(11)).expect("columns");
        let pane = Bounds {
            left: 0.,
            top: 0.,
            right: 1240.,
            bottom: 530.,
        };
        let layout = automatic.layout(view, Scroll::default(), pane, 2.);
        assert_eq!(layout.row_height(), 39.5);
        let first = 129. + layout.heading().start;
        let offset = translation(&layout, &sizes, 866., 801., first, 2.).expect("fits");
        assert_eq!(layout.body_top() + offset.y.as_f32(), 215.5);
        assert!(translation(&layout, &sizes, 366., 511., first, 2.).is_none());
        view.width = 366.;
        view.height = 511.;
        let (columns, _, _) = place(
            &mut view,
            &sizes,
            layout.zoom(),
            Some(first),
            &[],
            None,
            None,
        )
        .expect("scrolls");
        let start = columns.layout(view, Scroll::default());
        assert_eq!(start.row_height(), 32.);
        let bar = Scrollbar::new(&columns, view, &start).expect("thumb");
        assert_eq!(bar.left, start.boundary());
        let end = columns.layout(
            view,
            Scroll {
                x: bar.scroll(view.width, 0.),
                ..start.scroll()
            },
        );
        let moved = Scrollbar::new(&columns, view, &end).expect("thumb");
        assert_eq!(moved.left, bar.start + bar.travel);
        assert_eq!(end.column(4).expect("last").end, view.width - 20.);
    }

    #[test]
    fn stage_maps_window_coordinates_to_live_roles_without_moving_the_cursor() {
        let mut live =
            synthetic(b"key,text,value\na,one,1\nb,two,2\ntotal,sum,3", COMMA).expect("grid");
        live.set_header(true);
        live.set_total(true);
        live.set_requested_pins(1);
        live.set_selected(Some((2, 1)));
        live.start_numeric_scan()
            .expect("scan")
            .run()
            .expect("numbers");
        let before = current(&live);
        let origin = point(px(71.), px(43.));
        let frame = Frame {
            view: viewport(500.),
            scale: 2.,
            usable: Bounds {
                left: 0.,
                top: 0.,
                right: 500.,
                bottom: 800.,
            },
        };
        let painted = Painted {
            key: live.surface_key(),
            style: live.style().clone(),
            manual: live.column_widths().to_vec(),
            origin,
            frame,
            columns: Some(Columns::new(&[100.; 3], 1.).expect("columns")),
            bar: None,
            scroll: Scroll::default(),
            vertical: false,
        };
        for (x, y, role) in [
            (65., 25., Some(Role::Header)),
            (65., 55., Some(Role::Pinned)),
            (165., 55., Some(Role::Row)),
            (265., 55., Some(Role::Number)),
            (65., 120., Some(Role::Total)),
            (20., 55., None),
            (400., 55., None),
        ] {
            assert_eq!(
                painted
                    .target(
                        gpui::Bounds::new(origin, gpui::size(px(500.), px(800.))),
                        origin + point(px(x), px(y)),
                        &Renderer::default(),
                        &live
                    )
                    .map(|target| match target {
                        Target::Cell(_, _, role) => role,
                        Target::Bar => unreachable!(),
                    }),
                role
            );
        }
        assert_eq!(live.selected, Some((2, 1)));
        assert_eq!(current(&live), before);
        assert!(painted.matches(&live));
        live.toggle_row_numbers();
        assert!(!painted.matches(&live));
        live.toggle_row_numbers();
        live.set_column_widths(vec![Some(120.)]);
        assert!(!painted.matches(&live));
    }
}
