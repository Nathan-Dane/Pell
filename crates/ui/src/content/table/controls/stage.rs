//! The style panel borrows the live table but owns a separate viewport.
//! Dropping this state leaves the document renderer and pane cursor untouched.
use super::super::{
    Area, Bounds, Frame, GridState, Hit, Layout, Metrics, Motion, Renderer, Scroll, SurfaceKey,
    TABULAR, TablePane, Widths, current, paint, shifted,
};
use super::{Host, Palette, grid, scan_numbers};
use gpui::{
    ClickEvent, Context, Div, Pixels, Point, ScrollEvent, Window, div, point, prelude::*, px,
};
use pell_design::table::{Columns, Viewport};
use pell_views::table_style::{Role, Style};
use std::rc::Rc;

type Live<'a, 'b> = GridState<'a, &'b mut TablePane>;

pub(super) struct Stage {
    // Capture once, so stepping through styles never compounds a previous fit.
    zoom: f32,
    original: Vec<f32>,
    widths: Option<Widths>,
    scroll: Scroll,
    painted: Option<Rc<Painted>>,
}

struct Painted {
    key: SurfaceKey,
    style: Style,
    manual: Vec<Option<f32>>,
    origin: Point<Pixels>,
    frame: Frame,
    columns: Columns,
    scroll: Scroll,
    vertical: bool,
}

impl Stage {
    fn new(renderer: &Renderer, live: &Live<'_, '_>) -> Self {
        let normal = renderer
            .frame
            .as_ref()
            .zip(renderer.widths.as_ref())
            .filter(|(_, widths)| widths.key == live.index_key())
            .map(|(frame, widths)| frame.geometry.layout(&widths.columns, current(live)));
        let zoom = normal.as_ref().map_or(1., Layout::zoom);
        let original = normal
            .as_ref()
            .map(|layout| {
                let widths = renderer.widths.as_ref().expect("painted widths");
                (0..live.index().columns())
                    .map(|i| {
                        widths
                            .columns
                            .column_size(layout, i)
                            .expect("indexed column")
                            .0
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            zoom,
            original,
            widths: None,
            scroll: current(live),
            painted: None,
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
        p: Palette,
        bounds: gpui::Bounds<Pixels>,
        window: &Window,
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
        let measured = frame.layout(&widths.columns, Scroll::default());
        let sizes = (0..live.index().columns())
            .map(|i| {
                let (current, natural, _) = widths.columns.column_size(&measured, i)?;
                Some(
                    if let Some(manual) = live.column_widths().get(i).copied().flatten() {
                        manual
                    } else if let Some(&original) = self.original.get(i) {
                        original.max(natural.min(248.))
                    } else {
                        current
                    },
                )
            })
            .collect::<Option<Vec<_>>>()?;
        let (columns, offset, vertical) = place(&mut frame.view, &sizes, self.zoom)?;
        if !vertical {
            self.scroll.record = 0;
            self.scroll.offset = 0.;
        }
        let layout = columns.layout(frame.view, self.scroll);
        self.scroll = layout.scroll();
        let drawing = motion.sample(&layout, frame.view, true);
        let rows = paint::rows(
            live,
            &layout,
            &frame,
            None,
            p,
            &drawing,
            (&motion.glass.layer, widths),
        )
        .ok()?;
        let content = div()
            .absolute()
            .left(offset.x)
            .top(offset.y)
            .w(px(frame.view.width))
            .h(px(frame.view.height))
            .font(font)
            .child(rows);
        let painted = Rc::new(Painted {
            key: live.surface_key(),
            style: live.style().clone(),
            manual: live.column_widths().to_vec(),
            origin: bounds.origin + offset,
            frame,
            columns,
            scroll: self.scroll,
            vertical,
        });
        self.painted = Some(painted.clone());
        Some((content, painted))
    }
}

// Use the normal grid's scrolling layout for pin limits, row windows and hit
// testing. Centre each axis independently when the whole table fits there.
fn place(view: &mut Viewport, sizes: &[f32], zoom: f32) -> Option<(Columns, Point<Pixels>, bool)> {
    let natural = sizes.iter().sum::<f32>();
    let probe = Columns::new(&[], 1.)?;
    let normal = probe.layout(*view, Scroll::default());
    let gutter = normal.gutter().end;
    let baseline = normal.row_height();
    let strip = if view.header { 0. } else { normal.body_top() };
    let across = (view.width - gutter - 20.) / natural.max(1.);
    let down = (view.height - strip - 48.) / (baseline * view.records.max(1) as f32);
    let scale = zoom.min(across).min(down).max(0.9);
    let columns = Columns::new(sizes, scale)?;
    let layout = columns.layout(*view, Scroll::default());
    let top = layout.body_top();
    let tall =
        top + layout.row_height() * view.records.saturating_sub(usize::from(view.header)) as f32;
    let vertical = tall > view.height;
    let x = ((view.width - gutter - natural * scale - 20.) / 2.).max(0.);
    let y = ((view.height - tall - layout.heading().start) / 2.).max(0.);
    view.width -= x;
    view.height -= y;
    Some((columns, point(px(x), px(y)), vertical))
}

impl Painted {
    fn matches(&self, live: &GridState<'_, impl std::ops::Deref<Target = TablePane>>) -> bool {
        self.key == live.surface_key()
            && self.frame.view.pins == live.layout_pins()
            && self.frame.view.row_numbers == live.row_numbers()
            && self.manual == live.column_widths()
            && &self.style == live.style()
    }

    fn role(
        &self,
        at: Point<Pixels>,
        live: &GridState<'_, impl std::ops::Deref<Target = TablePane>>,
    ) -> Option<Role> {
        let local = at - self.origin;
        let layout = self.columns.layout(self.frame.view, self.scroll);
        let Hit::Cell { row, column } = layout.hit(local.x.as_f32(), local.y.as_f32())? else {
            return None;
        };
        let view = self.frame.view;
        let skin = live
            .style()
            .resolve(paint::style_layout(live, view, &layout), Default::default());
        let row = if view.header && row == 0 {
            pell_views::table_style::Row::Header
        } else {
            pell_views::table_style::Row::Body(row - usize::from(view.header))
        };
        let numeric = live.numeric_scales().is_some_and(|s| s[column].is_some());
        Some(skin.cell(row, column, numeric, None, 0xffffff)?.role)
    }
}

impl Host {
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
        let root = div().relative().size_full().overflow_hidden();
        let (Some(scene), Some(mut live)) = (self.table.as_mut(), grid(&mut self.sessions)) else {
            return root;
        };
        if scene.index != live.index_key() {
            scene.stage = None;
            return root;
        }
        scan_numbers(&mut live, cx);
        let renderer = &scene.renderer;
        let stage = scene
            .stage
            .get_or_insert_with(|| Box::new(Stage::new(renderer, &live)));
        let Some((content, painted)) = stage.draw(&live, p, bounds, window) else {
            return root;
        };
        let wheel = painted.clone();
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
                    let height = wheel.columns.layout(view, stage.scroll).row_height();
                    let delta = event.delta.pixel_delta(px(height));
                    let (x, y) = if event.modifiers.shift && delta.x == px(0.) {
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
                    stage.scroll = wheel.columns.layout(view, next).scroll();
                    cx.notify();
                }))
                .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
                    if !host.style_open() || event.is_right_click() {
                        return;
                    }
                    let Some(stage) = host.table.as_ref().and_then(|scene| scene.stage.as_ref())
                    else {
                        return;
                    };
                    let Some(live) = grid(&mut host.sessions) else {
                        return;
                    };
                    if !stage.accepts(&painted, &live) || stage.scroll != painted.scroll {
                        return;
                    }
                    if let Some(role) = painted.role(event.position(), &live) {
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
    fn keeps_opening_size_then_shrinks_before_scrolling() {
        for (width, expected) in [(866., 1.25), (680., 1.), (400., 0.9)] {
            let mut view = viewport(width);
            let (columns, offset, vertical) =
                place(&mut view, &[120.; 5], 1.25).expect("placement");
            let layout = columns.layout(
                view,
                Scroll {
                    x: 500.,
                    ..Scroll::default()
                },
            );
            assert_eq!(layout.zoom(), expected);
            assert_eq!(layout.scroll().x > 0., width == 400.);
            assert!(!vertical);
            if width == 866. {
                let left = offset.x.as_f32() + 20.;
                let right = offset.x.as_f32() + layout.column(4).expect("visible").end;
                assert_eq!((left + right) / 2., width / 2.);
            }
        }
        let mut tall = viewport(866.);
        tall.records = 10000;
        let (columns, _, vertical) = place(&mut tall, &[120.; 5], 1.25).expect("placement");
        assert!(vertical);
        assert!(columns.layout(tall, Scroll::default()).rows().len() < 32);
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
            columns: Columns::new(&[100.; 3], 1.).expect("columns"),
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
            assert_eq!(painted.role(origin + point(px(x), px(y)), &live), role);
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
