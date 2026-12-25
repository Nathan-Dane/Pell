use super::*;
use pell_views::{
    presentation::gallery_table::{COMMA, synthetic},
    surface::table::Order,
};

#[test]
fn only_the_focused_grids_selected_record_claims_accessibility_focus() {
    let cell = Some(DisplayCell { row: 0, column: 1 });
    for (selected, focused, dragging, expected) in [
        (cell, true, false, 1),
        (None, true, false, 0),
        (cell, false, false, 0),
        (cell, true, true, 0),
    ] {
        let mut active = 0;
        for row in [None, Some(0), Some(1)] {
            for column in 0..3 {
                let (marked, claim) = paint::cell_state(selected, row, column, focused, dragging);
                assert_eq!(marked, selected.is_some() && row == Some(0) && column == 1);
                active += usize::from(claim);
            }
        }
        assert_eq!(active, expected);
    }
}

fn coverage(bytes: &[u8]) -> Option<usize> {
    let grid = synthetic(bytes, COMMA).expect("safe sample");
    complete_records(
        &grid,
        &grid
            .width_sample(grid.surface_key())
            .expect("current width sample"),
    )
}

#[test]
fn fit_requires_complete_unclipped_records_including_the_header() {
    assert_eq!(coverage(b"a,b\n1,\n2"), Some(3));
    assert_eq!(coverage(b"a,b\n1,\"open"), None);
    assert_eq!(coverage(b"a,b\n1,\"x\ny\""), None);
    assert_eq!(coverage("x\n".repeat(129).as_bytes()), None);
    assert_eq!(
        coverage(("x,".repeat(64) + "x\n").repeat(64).as_bytes()),
        None
    );

    let input = "h".repeat(257) + "\n1";
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("safe header");
    grid.set_header(true);
    let sample = grid
        .width_sample(grid.surface_key())
        .expect("header sample");
    assert_eq!(complete_records(&grid, &sample), None);
}

#[test]
fn stale_samples_never_certify_fit_and_filters_keep_file_coverage() {
    let mut grid = synthetic(b"a,b\nax,1\nay,2", COMMA).expect("safe sample");
    let sample = grid
        .width_sample(grid.surface_key())
        .expect("original sample");
    grid.set_header(true);
    assert_eq!(complete_records(&grid, &sample), None);
    let order = Order {
        filter: Some((0, "a".into())),
        sort: None,
    };
    let reply = grid
        .start_order(order)
        .expect("valid filter")
        .run(|| false)
        .expect("filter projection");
    grid.accept_order(reply).expect("current projection");
    assert_eq!(grid.display_rows(), grid.index().records());
    assert_eq!(
        complete_records(
            &grid,
            &grid
                .width_sample(grid.surface_key())
                .expect("filtered sample")
        ),
        Some(3)
    );
}

#[test]
fn moving_cells_clip_at_the_pin_and_body_edges() {
    let columns = Automatic::new(&[100.; 10], None).expect("positive widths");
    let frame = Frame {
        view: Viewport {
            width: 400.,
            height: 280.,
            records: 100,
            compact: false,
            header: true,
            pins: 1,
        },
        scale: 1.,
        usable: Bounds {
            left: 0.,
            top: 0.,
            right: 400.,
            bottom: 280.,
        },
    };
    let layout = frame.layout(
        &columns,
        Scroll {
            record: 3,
            offset: 7.,
            x: 225.,
        },
    );
    assert_eq!(layout.columns(), [0..1, 3..6]);
    assert_eq!(paint::clips(&layout, 400.), [54.0..154., 154.0..400.]);
    assert_eq!(layout.column(3), Some(129.0..229.));
    assert_eq!(layout.fade(), Some(154.0..168.));
    assert_eq!(layout.body_top(), 32.);
    assert_eq!(layout.row(3), Some(25.0..57.));
    let up = shifted(layout.scroll(), 1, layout.row_height(), -25., -8.);
    assert_eq!(
        up,
        Scroll {
            record: 2,
            offset: 31.,
            x: 200.
        }
    );
    let top = frame.layout(&columns, shifted(up, 1, 32., -300., -200.));
    assert_eq!(
        top.scroll(),
        Scroll {
            record: 1,
            ..Scroll::default()
        }
    );
}

pub(crate) fn scrolling_renderer(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Renderer {
    let frame = Frame {
        view: Viewport {
            width: 400.,
            height: 280.,
            records: grid.display_rows(),
            compact: false,
            header: false,
            pins: 0,
        },
        scale: 1.,
        usable: Bounds {
            left: 0.,
            top: 0.,
            right: 400.,
            bottom: 280.,
        },
    };
    let columns =
        Automatic::new(&vec![100.; grid.index().columns()], None).expect("positive widths");
    let row_height = frame.layout(&columns, Scroll::default()).row_height();
    Renderer {
        widths: Some(Widths {
            key: grid.index_key(),
            font: gpui::font("system-ui"),
            previews: Previews::default(),
            refined: false,
            columns,
        }),
        frame: Some(PaintedFrame {
            displaced: false,
            key: grid.surface_key(),
            geometry: frame,
            position: grid.position,
            row_height,
        }),
        pins: (0, 0),
    }
}

#[test]
fn passive_resize_updates_pins_without_restoring_hit_targets() {
    let mut grid = pell_views::presentation::gallery_table::small();
    grid.set_requested_pins(2);
    grid.set_header(true);
    grid.set_selected(Some((10, 0)));
    let key = grid.surface_key();
    let mut renderer = scrolling_renderer(&grid);
    let mut motion = Motion::default();
    let mut draw = |renderer: &mut Renderer, width, passive| {
        let area = Area {
            width,
            height: 280.,
            usable: Bounds {
                left: 0.,
                top: 0.,
                right: width,
                bottom: 230.,
            },
            motion: &mut motion,
            passive,
            movable: true,
        };
        let frame = Frame::new(&grid, &area, 1.);
        renderer.draw(
            &mut grid,
            area,
            false,
            Palette::new(Default::default()),
            frame,
        )
    };
    for (width, passive, pins) in [
        (400., true, 2),
        (400., false, 2),
        (400., true, 2),
        (300., true, 1),
        (240., true, 0),
        (400., true, 2),
        (400., false, 2),
    ] {
        let (_, animate) = draw(&mut renderer, width, passive).expect("paint rows");
        assert_eq!(renderer.pins(), (pins, pins));
        assert_eq!(renderer.painted(key), !passive);
        assert!(!animate);
    }
    assert!(renderer.frame.as_ref().expect("active").position.record > 0);
    renderer.widths = None;
    assert!(draw(&mut renderer, 400., false).is_none());
    assert_eq!(renderer.pins(), (0, 0));
    assert!(!renderer.painted(key));
    assert!(!grid.take_reveal());
}

#[test]
fn desktop_table_navigation_can_start_without_a_pointer() {
    let mut grid = synthetic(b"one,two\nthree,four", COMMA).expect("sample");
    let key = grid.surface_key();
    let renderer = scrolling_renderer(&grid);
    assert_eq!(grid.selected, None);
    assert!(renderer.navigate(&mut grid, key, Movement::Right));
    assert_eq!(grid.selected, Some((0, 1)));
}

#[test]
fn old_scroll_events_cannot_move_a_new_frame() {
    let input = "x,y\n".repeat(50);
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("safe sample");
    let key = grid.surface_key();
    let renderer = scrolling_renderer(&grid);
    let row_height = renderer.row_height();
    assert!(renderer.scroll(&mut grid, key, 0., row_height));
    assert_eq!(grid.position.record, 1);
    grid.set_header(true);
    let before = grid.position;
    assert!(!renderer.scroll(&mut grid, key, 0., row_height));
    assert_eq!(grid.position, before);
    assert!(!renderer.pick(&mut grid, key, 60., 40.));
    let fresh = grid.surface_key();
    assert!(!renderer.pick(&mut grid, fresh, 60., 40.));
    assert_eq!(grid.selected, None);
    assert!(grid.take_reveal());
    let widths = renderer.widths.as_ref().expect("cached widths");
    assert!(widths.matches(&grid, &widths.font));
    assert!(!widths.matches(&grid, &gpui::font("another")));
    assert!(!widths.matches(
        &synthetic(input.as_bytes(), COMMA).expect("new index"),
        &widths.font
    ));
}

#[test]
fn fitted_heading_keeps_its_margin_when_the_grip_is_clipped() {
    let columns = Automatic::new(&[100., 100.], Some(10)).expect("positive widths");
    let frame = Frame {
        view: Viewport {
            width: 392.,
            height: 800.,
            records: 10,
            compact: false,
            header: true,
            pins: 1,
        },
        scale: 1.,
        usable: Bounds {
            left: 0.,
            top: 0.,
            right: 392.,
            bottom: 800.,
        },
    };
    let layout = frame.layout(&columns, Scroll::default());
    assert_eq!(layout.gutter(), 0.0..76.);
    assert_eq!(paint::heading_start(&layout), 16.);
}

#[test]
fn samples_fit_only_with_full_coverage_and_reserve_the_multiline_marker() {
    use pell_views::presentation::gallery_table;
    let small = gallery_table::small();
    let sample = small
        .width_sample(small.surface_key())
        .expect("small table");
    assert_eq!(
        complete_records(&small, &sample),
        Some(small.index().records())
    );

    let large = gallery_table::large();
    let sample = large
        .width_sample(large.surface_key())
        .expect("large table");
    assert_eq!(complete_records(&large, &sample), None);
    let multiline = sample
        .cells
        .iter()
        .find(|c| c.kind == CellKind::Multiline)
        .expect("multiline note");
    let measure = |s: &str| if s == TURN { 13. } else { 70. };
    assert_eq!(preview_width(multiline, measure), 90.);
    assert_eq!(preview_width(&sample.cells[0], measure), 70.);
}

#[test]
fn selection_uses_projected_rows_and_reveals_cells_across_pins() {
    use pell_views::surface::table::Direction;
    let mut grid =
        synthetic(b"h,a,b,c,d,e\nz1,1\nhidden,2\nz3,3\nz2,4", COMMA).expect("valid table");
    grid.set_header(true);
    grid.set_requested_pins(1);
    let widths = Widths {
        key: grid.index_key(),
        font: gpui::font("system-ui"),
        previews: Previews::default(),
        refined: false,
        columns: Automatic::new(&[100.; 6], None).expect("valid columns"),
    };
    let reply = grid
        .start_order(Order {
            filter: Some((0, "z".into())),
            sort: Some((0, Direction::Descending)),
        })
        .expect("valid order")
        .run(|| false)
        .expect("projection");
    grid.accept_order(reply).expect("current order");
    assert!(widths.matches(&grid, &widths.font));
    let key = grid.surface_key();
    let frame = Frame {
        view: Viewport {
            width: 400.,
            height: 190.,
            records: grid.display_rows(),
            compact: false,
            header: true,
            pins: 1,
        },
        scale: 1.,
        usable: Bounds {
            left: 0.,
            top: 0.,
            right: 400.,
            bottom: 190.,
        },
    };
    let mut renderer = Renderer {
        widths: Some(widths),
        frame: Some(PaintedFrame {
            displaced: false,
            key,
            geometry: frame,
            position: grid.position,
            row_height: 32.,
        }),
        pins: (1, 1),
    };
    assert!(!renderer.pick(&mut grid, key, 10., 40.));
    assert!(renderer.pick(&mut grid, key, 60., 40.));
    assert_eq!(grid.selected, Some((3, 0)));
    assert!(renderer.navigate(&mut grid, key, Movement::Down));
    assert_eq!(grid.selected, Some((4, 0)));
    assert!(renderer.navigate(&mut grid, key, Movement::LastCell));
    assert_eq!(grid.selected, Some((1, 5)));
    assert!(grid.position.x > 0.);
    let scrolled = grid.position;
    assert_eq!(scrolled.record, 2);
    redraw(&mut renderer, &grid);
    assert!(renderer.pick(&mut grid, key, 60., 10.));
    assert_eq!(grid.selected, Some((0, 0)));
    assert_eq!(grid.position, scrolled);
    assert!(renderer.navigate(&mut grid, key, Movement::Right));
    assert_eq!(grid.position.x, 0.);
    assert!(renderer.scroll(&mut grid, key, 200., 0.));
    assert_eq!(grid.selected, Some((0, 1)));
    redraw(&mut renderer, &grid);
    assert!(renderer.pick(&mut grid, key, 180., 40.));
    assert_eq!(grid.selected, Some((4, 3)));
    assert!(grid.position.x <= 184.);
    grid.set_compact(true);
    assert!(!renderer.navigate(&mut grid, key, Movement::Up));
    assert_eq!(grid.selected, Some((4, 3)));
}

fn redraw(renderer: &mut Renderer, grid: &GridState<'_>) {
    renderer.frame.as_mut().expect("painted frame").position = grid.position;
}

#[test]
fn clicks_wait_for_redraw_while_wheel_deltas_accumulate_on_each_axis() {
    let input = "a,b,c,d,e,f\n".repeat(20);
    for (dx, dy, target) in [(0., 32., (2, 0)), (100., 0., (0, 2))] {
        let mut grid = synthetic(input.as_bytes(), COMMA).expect("safe table");
        let key = grid.surface_key();
        let mut renderer = scrolling_renderer(&grid);
        assert!(renderer.pick(&mut grid, key, 80., 40.));
        assert_eq!(grid.selected, Some((0, 0)));
        for _ in 0..2 {
            assert!(renderer.scroll(&mut grid, key, dx, dy));
            let pending = grid.position;
            assert!(!renderer.pick(&mut grid, key, 80., 40.));
            assert_eq!(grid.selected, Some((0, 0)));
            assert_eq!(grid.position, pending);
        }
        assert_eq!(grid.position.record, target.0 as u64);
        assert_eq!(grid.position.x, 2. * dx);
        redraw(&mut renderer, &grid);
        assert!(renderer.pick(&mut grid, key, 80., 40.));
        assert_eq!(grid.selected, Some(target));
    }
}

#[test]
fn toolbar_clearance_and_projection_keep_fitted_columns_stable() {
    let columns = Automatic::new(&[78., 72., 64.], Some(11)).expect("whole sample");
    for width in [760., 759., 631., 630., 430.] {
        let tools =
            pell_design::table::tools::layout(width, 700., 0., crate::BUTTON_GAP, [80., 36.])
                .expect("toolbar fits");
        assert_eq!(tools.bar.left + tools.bar.right, width);
        for compact in [false, true] {
            let mut frame = Frame {
                view: Viewport {
                    width,
                    height: 700.,
                    records: 11,
                    compact,
                    header: false,
                    pins: 1,
                },
                usable: tools.usable,
                scale: 2.,
            };
            let full = frame.layout(&columns, Scroll::default());
            assert!(full.is_fitted());
            assert!(full.row(10).expect("last record visible").end <= tools.bar.top);
            frame.view.header = true;
            frame.view.records = 5;
            let filtered = frame.layout(&columns, Scroll::default());
            assert_eq!(filtered.column(2), full.column(2));
            assert_eq!(filtered.row_height(), full.row_height());
            assert_eq!(filtered.columns()[0], 0..1);
        }
    }
}

#[test]
fn pointer_invalidates_only_on_row_and_gutter_transitions() {
    let grid = pell_views::presentation::gallery_table::small();
    let renderer = scrolling_renderer(&grid);
    let layout = renderer
        .painted_layout(&grid, grid.surface_key())
        .expect("painted");
    let mut motion = Motion::default();
    let mut invalidations = 0;
    for (point, expected) in [
        (Some((90., 12.)), 0),
        (Some((90., 24.)), 1),
        (Some((200., 55.)), 1),
        (Some((54., 55.)), 1),
        (Some((53., 55.)), 2),
        (Some((0., 35.)), 2),
        (Some((0., 56.)), 3),
        (Some((54., 56.)), 4),
        (Some((98., 88.)), 5),
        (None, 6),
        (None, 6),
        (Some((400., 88.)), 6),
    ] {
        invalidations += usize::from(motion.update_pointer(Some(&layout), 400., point));
        assert_eq!(invalidations, expected, "{point:?}");
        assert_eq!(motion.pointer, point);
    }
}

#[test]
fn stationary_hover_tracks_scroll_and_reduced_motion_settles() {
    let input = "a,b,c\n".repeat(100);
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("sample");
    let key = grid.surface_key();
    let mut renderer = scrolling_renderer(&grid);
    let view = renderer.frame.as_ref().expect("frame").geometry.view;
    let mut motion = Motion::default();
    motion.pointer = Some((53., 40.));
    motion.reduced = true;
    let layout = renderer.painted_layout(&grid, key).expect("painted");
    let first = motion.sample(&layout, view, false);
    assert!(!first.animate);
    assert_eq!(first.rows[0].opacity.grip, 1.);
    assert!(renderer.scroll(&mut grid, key, 0., 32.));
    assert!(renderer.painted_layout(&grid, key).is_none());
    assert!(!motion.update_pointer(None, view.width, Some((95., 40.))));
    redraw(&mut renderer, &grid);
    let layout = renderer.painted_layout(&grid, key).expect("redrawn");
    assert_eq!(layout.hover(40.), Some(1));
    let next = motion.sample(&layout, view, false);
    assert_eq!(next.rows[0].opacity.grip, 0.48);
    assert_eq!(next.rows[0].opacity.number, 0.);
    let locked = motion.sample(&layout, view, true);
    assert_eq!(locked.rows[0].opacity.grip, 0.);
    assert_eq!(locked.rows[0].opacity.number, 1.);
    assert!(!locked.animate);
}

#[test]
fn presses_wait_for_return_paint_but_drag_updates_and_hover_fades_do_not() {
    use pell_design::table::{DragPreview, RowMove, motion::Time};
    use std::time::Duration;

    let input = "a,b,c\n".repeat(100);
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("sample");
    let key = grid.surface_key();
    let mut renderer = scrolling_renderer(&grid);
    let view = renderer.frame.as_ref().expect("frame").geometry.view;
    let mut motion = Motion::default();
    let at = |ms| Time::At(Duration::from_millis(ms));
    let paint = |renderer: &mut Renderer, motion: &mut Motion, grid: &GridState<'_>, time| {
        let layout = renderer.painted_layout(grid, key).expect("drag layout");
        let drawing = motion.sample_at(&layout, view, false, time);
        renderer.frame.as_mut().expect("painted").displaced = drawing.displaced();
        drawing
    };
    let preview = DragPreview {
        movement: RowMove { from: 1, to: 4 },
        top: 152.,
        scroll: Scroll::default(),
    };
    motion.preview = Some(preview);
    paint(&mut renderer, &mut motion, &grid, at(0));
    let parted = paint(&mut renderer, &mut motion, &grid, at(210));
    assert_eq!(parted.rows[2].offset, -32.);
    assert!(!renderer.pick(&mut grid, key, 75., 72.));
    motion.land(false);
    assert!(renderer.hit_layout(&grid, key).is_none());
    paint(&mut renderer, &mut motion, &grid, at(220));
    let returning = paint(&mut renderer, &mut motion, &grid, at(300));
    assert!(returning.rows[2].offset < 0.);
    assert!(renderer.hit_layout(&grid, key).is_none());
    assert!(!renderer.pick(&mut grid, key, 75., 72.));
    motion.pointer = Some((35., 72.));
    let settled = paint(&mut renderer, &mut motion, &grid, at(430));
    assert!(settled.animate);
    let layout = renderer.hit_layout(&grid, key).expect("stable gutter");
    assert_eq!(layout.hit(35., 72.), Some(Hit::Grip(1)));
    assert!(renderer.pick(&mut grid, key, 75., 72.));
    assert_eq!(grid.selected, Some((1, 0)));
    motion.preview = Some(preview);
    paint(&mut renderer, &mut motion, &grid, Time::Instant);
    motion.land(false);
    assert!(!paint(&mut renderer, &mut motion, &grid, Time::Instant).displaced());
    assert!(renderer.hit_layout(&grid, key).is_some());
}

fn sizing_frame(rows: usize, width: f32, height: f32, compact: bool) -> Frame {
    Frame {
        view: Viewport {
            width,
            height,
            records: rows,
            compact,
            header: false,
            pins: 0,
        },
        usable: Bounds {
            left: 0.,
            top: 0.,
            right: width,
            bottom: height,
        },
        scale: 1.,
    }
}

fn measured(
    old: Option<Widths>,
    grid: &GridState<'_, impl Deref<Target = TablePane>>,
    frame: &Frame,
    font: &Font,
) -> (Widths, usize) {
    let mut calls = 0;
    let widths = Widths::prepare(old, grid, font, frame, |text, bold, size| {
        calls += 1;
        let advance = if bold { 12. } else { 8. };
        (text.len() as f32 * advance + if size == 16. { 3. } else { 0. }) * size / 13.
    })
    .expect("measure");
    (widths, calls)
}

pub(super) fn check_widths(
    old: Option<Widths>,
    grid: &GridState<'_, impl Deref<Target = TablePane>>,
) -> (Widths, usize) {
    let font = gpui::font("system-ui");
    let wide = sizing_frame(grid.display_rows(), 1400., 900., false);
    let (cached, calls) = measured(old, grid, &wide, &font);
    let (fresh, _) = measured(None, grid, &wide, &font);
    for frame in [wide, sizing_frame(grid.display_rows(), 200., 140., false)] {
        let a = frame.layout(&cached.columns, Scroll::default());
        let b = frame.layout(&fresh.columns, Scroll::default());
        assert_eq!(a.is_fitted(), b.is_fitted());
        for i in 0..grid.index().columns() {
            assert_eq!(a.column(i), b.column(i));
        }
    }
    (cached, calls)
}

#[test]
fn filtered_resize_and_compact_refine_once_and_keep_scrolling_widths() {
    let mut grid = synthetic(b"first,a\nsecond,a\nthird,b\nfourth,b", COMMA).expect("sample");
    let order = grid
        .start_order(Order {
            sort: None,
            filter: Some((1, "b".into())),
        })
        .expect("filter")
        .run(|| false)
        .expect("projection");
    grid.accept_order(order).expect("current");
    assert_eq!(grid.display_rows(), 2);
    let font = gpui::font("system-ui");
    let narrow = sizing_frame(2, 160., 500., false);
    let short = sizing_frame(2, 600., 170., false);
    let compact = sizing_frame(2, 600., 170., true);
    let (widths, count) = measured(None, &grid, &narrow, &font);
    assert_eq!(count, 7);
    let scrolling = narrow.layout(&widths.columns, Scroll::default()).column(0);
    assert_eq!(scrolling.as_ref().map(|r| r.end - r.start), Some(86.));
    let (widths, calls) = measured(Some(widths), &grid, &short, &font);
    assert_eq!(calls, 0);
    assert!(!short.layout(&widths.columns, Scroll::default()).is_fitted());
    let (mut widths, calls) = measured(Some(widths), &grid, &compact, &font);
    assert_eq!(calls, count * 3);
    for frame in [&narrow, &compact, &short, &compact] {
        let calls;
        (widths, calls) = measured(Some(widths), &grid, frame, &font);
        assert_eq!(calls, 0);
        let layout = frame.layout(&widths.columns, Scroll::default());
        assert_eq!(layout.is_fitted(), frame.view.compact);
        if !layout.is_fitted() {
            assert_eq!(layout.column(0), scrolling);
        }
    }
    let (_, calls) = measured(Some(widths), &grid, &compact, &gpui::font("another"));
    assert_eq!(calls, count * 4);
}

#[test]
fn sample_boundary_evicts_departed_previews_and_reuses_multiline_marker() {
    let mut previews = Previews::default();
    let mut read = |last: &str, outside: &str| {
        let source = format!("head\n{}{}\n{}", "\"a\nb\"\n".repeat(126), last, outside);
        let grid = synthetic(source.as_bytes(), COMMA).expect("sample");
        let cells = grid.width_sample(grid.surface_key()).expect("width sample");
        assert_eq!(cells.records, 0..128);
        let mut calls = Vec::new();
        let widths = previews.maxima(&cells, false, &mut |text, _, _| {
            calls.push(text.to_owned());
            text.len() as f32 * 8.
        });
        (widths, calls)
    };
    let (wide, calls) = read("very long", "new");
    assert_eq!(calls, ["head", "a", TURN, "very long"]);
    let (narrow, calls) = read("new", "very long");
    assert_eq!(calls, ["new"]);
    assert!(narrow[0] < wide[0]);
    assert_eq!(read("very long", "new").1, ["very long"]);
}
