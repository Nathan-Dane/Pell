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
        let mut grid = synthetic(b"a,b,c\n1,2,3", COMMA).expect("valid table fixture");
        grid.set_selected(selected.map(|c| (c.row, c.column)));
        if selected.is_some() {
            grid.extend_range((1, 2));
        }
        let ranges = grid.selection();
        let mut active = 0;
        for row in [None, Some(0), Some(1)] {
            for column in 0..3 {
                let (marked, claim) =
                    paint::cell_state(&ranges, selected, row, column, focused, dragging);
                assert_eq!(marked, selected.is_some() && row.is_some() && column >= 1);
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
            row_numbers: true,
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
    assert_eq!(paint::clips(&layout, 400.), [60.0..160., 160.0..400.]);
    assert_eq!(layout.column(3), Some(135.0..235.));
    assert_eq!(layout.fade(), Some(160.0..174.));
    assert_eq!(layout.body_top(), 49.);
    assert_eq!(layout.row(3), Some(42.0..74.));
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

fn fixed_widths(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Widths {
    let font = gpui::font("system-ui");
    let metrics = Metrics::new(grid);
    let natural = vec![100.; grid.index().columns()];
    Widths {
        key: grid.index_key(),
        fonts: metrics
            .text
            .each_ref()
            .map(|text| typography::native_font(&font, text)),
        font,
        columns: Automatic::new(&natural, None).expect("positive widths"),
        previews: Previews {
            metrics,
            natural,
            ..Previews::default()
        },
        refined: false,
        dragging: false,
    }
}

pub(crate) fn scrolling_renderer(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Renderer {
    let frame = Frame {
        view: Viewport {
            row_numbers: true,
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
    let widths = fixed_widths(grid);
    let row_height = frame
        .layout(&widths.columns, Scroll::default())
        .row_height();
    Renderer {
        widths: Some(widths),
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
    assert!(!renderer.pick(&mut grid, key, 60., 57.));
    let fresh = grid.surface_key();
    assert!(!renderer.pick(&mut grid, fresh, 60., 57.));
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
    let mut frame = Frame {
        view: Viewport {
            row_numbers: true,
            width: 410.,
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
            right: 410.,
            bottom: 800.,
        },
    };
    let layout = frame.layout(&columns, Scroll::default());
    assert_eq!(layout.gutter(), 0.0..80.);
    assert_eq!(layout.grip_start(), 20.);
    for row_numbers in [true, false] {
        frame.view.row_numbers = row_numbers;
        let layout = frame.layout(&columns, Scroll::default());
        let first = layout.column(0).expect("first column");
        assert_eq!(layout.gutter().end, first.start);
        let start = if row_numbers { 44. } else { first.start };
        assert_eq!(layout.number_start(), start);
    }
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
    assert_eq!(preview_width(multiline, multiline.preview(), measure), 90.);
    assert_eq!(
        preview_width(&sample.cells[0], sample.cells[0].preview(), measure),
        70.
    );
}

#[test]
fn selection_uses_projected_rows_and_reveals_cells_across_pins() {
    use pell_views::surface::table::Direction;
    let mut grid =
        synthetic(b"h,a,b,c,d,e\nz1,1\nhidden,2\nz3,3\nz2,4", COMMA).expect("valid table");
    grid.set_header(true);
    grid.set_requested_pins(1);
    let widths = fixed_widths(&grid);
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
            row_numbers: true,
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
    assert!(!renderer.pick(&mut grid, key, 10., 57.));
    assert!(renderer.pick(&mut grid, key, 60., 57.));
    assert_eq!(grid.selected, Some((3, 0)));
    assert!(renderer.navigate(&mut grid, key, Movement::Down));
    assert_eq!(grid.selected, Some((4, 0)));
    assert!(renderer.navigate(&mut grid, key, Movement::LastCell));
    assert_eq!(grid.selected, Some((1, 5)));
    assert!(grid.position.x > 0.);
    let scrolled = grid.position;
    assert_eq!(scrolled.record, 2);
    redraw(&mut renderer, &grid);
    assert!(renderer.pick(&mut grid, key, 60., 27.));
    assert_eq!(grid.selected, Some((0, 0)));
    assert_eq!(grid.position, scrolled);
    assert!(renderer.navigate(&mut grid, key, Movement::Right));
    assert_eq!(grid.position.x, 0.);
    assert!(renderer.scroll(&mut grid, key, 200., 0.));
    assert_eq!(grid.selected, Some((0, 1)));
    redraw(&mut renderer, &grid);
    assert!(renderer.pick(&mut grid, key, 180., 57.));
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
        assert!(renderer.pick(&mut grid, key, 80., 57.));
        assert_eq!(grid.selected, Some((0, 0)));
        for _ in 0..2 {
            assert!(renderer.scroll(&mut grid, key, dx, dy));
            let pending = grid.position;
            assert!(!renderer.pick(&mut grid, key, 80., 57.));
            assert_eq!(grid.selected, Some((0, 0)));
            assert_eq!(grid.position, pending);
        }
        assert_eq!(grid.position.record, target.0 as u64);
        assert_eq!(grid.position.x, 2. * dx);
        redraw(&mut renderer, &grid);
        assert!(renderer.pick(&mut grid, key, 80., 57.));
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
                    row_numbers: true,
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
fn pointer_invalidates_on_cell_heading_and_gutter_transitions() {
    let grid = pell_views::presentation::gallery_table::small();
    let renderer = scrolling_renderer(&grid);
    let layout = renderer
        .painted_layout(&grid, grid.surface_key())
        .expect("painted");
    let mut motion = Motion::default();
    let mut invalidations = 0;
    for (point, expected) in [
        (Some((90., 12.)), 0),
        (Some((90., 22.)), 1),
        (Some((96., 22.)), 1),
        (Some((90., 41.)), 2),
        (Some((200., 72.)), 3),
        (Some((60., 72.)), 4),
        (Some((59., 72.)), 5),
        (Some((0., 52.)), 5),
        (Some((0., 73.)), 6),
        (Some((60., 73.)), 7),
        (Some((98., 105.)), 8),
        (None, 9),
        (None, 9),
        (Some((400., 105.)), 9),
    ] {
        invalidations += usize::from(motion.update_pointer(Some(&layout), 400., point));
        assert_eq!(invalidations, expected, "{point:?}");
        assert_eq!(motion.pointer, point);
    }
}

#[test]
fn grip_leaves_the_selected_row_as_soon_as_the_pointer_does() {
    use pell_design::table::motion::Time;
    use std::time::Duration;

    let mut grid = synthetic(b"a,b\nc,d", COMMA).expect("sample");
    grid.set_selected(Some((0, 0)));
    let renderer = scrolling_renderer(&grid);
    let view = renderer.frame.as_ref().expect("frame").geometry.view;
    let layout = renderer
        .painted_layout(&grid, grid.surface_key())
        .expect("painted");
    let mut motion = Motion::default();
    let mut sample = |pointer, ms| {
        motion.pointer = pointer;
        motion.sample_at(&layout, view, false, Time::At(Duration::from_millis(ms)))
    };
    let idle = sample(None, 0);
    assert_eq!(idle.rows[0].grip, None);
    assert_eq!(idle.rows[0].highlight_start(&layout), layout.number_start());
    sample(Some((75., 57.)), 1);
    let over = sample(Some((75., 57.)), 150);
    assert!(over.rows[0].grip.is_some());
    assert_eq!(over.rows[0].highlight_start(&layout), layout.grip_start());
    let away = sample(Some((75., 89.)), 151);
    assert_eq!(away.rows[0].grip, None);
    assert_eq!(away.rows[0].highlight_start(&layout), layout.number_start());
    assert!(sample(Some((75., 89.)), 300).rows[1].grip.is_some());
    assert!(sample(None, 301).rows.iter().all(|r| r.grip.is_none()));
    assert_eq!(grid.selected, Some((0, 0)));
}

#[test]
fn stationary_hover_tracks_scroll_and_reduced_motion_settles() {
    let input = "a,b,c\n".repeat(100);
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("sample");
    let key = grid.surface_key();
    let mut renderer = scrolling_renderer(&grid);
    let view = renderer.frame.as_ref().expect("frame").geometry.view;
    let mut motion = Motion::default();
    motion.pointer = Some((53., 57.));
    motion.reduced = true;
    let layout = renderer.painted_layout(&grid, key).expect("painted");
    let first = motion.sample(&layout, view, false);
    assert!(!first.animate);
    assert_eq!(first.rows[0].grip, Some(1.));
    assert!(renderer.scroll(&mut grid, key, 0., 32.));
    assert!(renderer.painted_layout(&grid, key).is_none());
    assert!(!motion.update_pointer(None, view.width, Some((95., 57.))));
    redraw(&mut renderer, &grid);
    let layout = renderer.painted_layout(&grid, key).expect("redrawn");
    assert_eq!(layout.hover(57.), Some(1));
    let next = motion.sample(&layout, view, false);
    assert_eq!(next.rows[0].grip, Some(0.48));
    let locked = motion.sample(&layout, view, true);
    assert_eq!(locked.rows[0].grip, None);
    assert_eq!(
        locked.rows[0].highlight_start(&layout),
        layout.number_start()
    );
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
        top: 169.,
        scroll: Scroll::default(),
    };
    motion.preview = Some(preview);
    paint(&mut renderer, &mut motion, &grid, at(0));
    let parted = paint(&mut renderer, &mut motion, &grid, at(210));
    assert_eq!(parted.rows[2].offset, -32.);
    assert!(!renderer.pick(&mut grid, key, 75., 89.));
    motion.land(false);
    assert!(renderer.hit_layout(&grid, key).is_none());
    paint(&mut renderer, &mut motion, &grid, at(220));
    let returning = paint(&mut renderer, &mut motion, &grid, at(300));
    assert!(returning.rows[2].offset < 0.);
    assert!(renderer.hit_layout(&grid, key).is_none());
    assert!(!renderer.pick(&mut grid, key, 75., 89.));
    motion.pointer = Some((35., 89.));
    let settled = paint(&mut renderer, &mut motion, &grid, at(430));
    assert!(settled.animate);
    let layout = renderer.hit_layout(&grid, key).expect("stable gutter");
    assert_eq!(layout.hit(35., 89.), Some(Hit::Grip(1)));
    assert!(renderer.pick(&mut grid, key, 75., 89.));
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
            row_numbers: true,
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
    let widths = Widths::prepare(
        old,
        grid,
        font,
        frame,
        typography::native_font,
        |_, text, style, size| {
            calls += 1;
            let advance = if style.weight.value() >= 600 { 12. } else { 8. };
            (text.len() as f32 * advance + if size == 16. { 3. } else { 0. }) * size / 13.
        },
    )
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
    // Five bold characters at 12 px plus heading padding and sort control.
    assert_eq!(scrolling.as_ref().map(|r| r.end - r.start), Some(104.));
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
    let fonts = std::array::from_fn(|_| gpui::font("system-ui"));
    let mut read = |last: &str, outside: &str| {
        let source = format!("head\n{}{}\n{}", "\"a\nb\"\n".repeat(126), last, outside);
        let grid = synthetic(source.as_bytes(), COMMA).expect("sample");
        let cells = grid.width_sample(grid.surface_key()).expect("width sample");
        assert_eq!(cells.records, 0..128);
        let mut calls = Vec::new();
        let widths = previews.maxima(&cells, false, &fonts, &mut |_, text, _, _| {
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

#[test]
fn empty_space_has_no_row_hover() {
    let grid = synthetic(b"a,b\nc,d", COMMA).expect("sample");
    let renderer = scrolling_renderer(&grid);
    let view = renderer.frame.as_ref().expect("frame").geometry.view;
    let layout = renderer
        .hit_layout(&grid, grid.surface_key())
        .expect("layout");
    let mut motion = Motion::default();
    for (x, y, expected) in [(70., 57., true), (350., 57., false), (70., 160., false)] {
        motion.pointer = Some((x, y));
        assert_eq!(
            motion
                .sample(&layout, view, false)
                .hover
                .and_then(Hit::row)
                .is_some(),
            expected
        );
    }
}

#[test]
fn resizing_updates_only_view_widths_and_rejects_stale_frames() {
    let mut grid = synthetic(b"a,b,c,d,e\n1,2,3,4,5", COMMA).expect("table");
    let mut renderer = scrolling_renderer(&grid);
    assert_eq!(renderer.column_size(5), None);
    assert!(!renderer.resize(&mut grid, 0, Some(f32::NAN), false));
    assert!(renderer.resize(&mut grid, 0, Some(900.), true));
    assert_eq!(renderer.column_size(0), Some((800., 100., 800.)));
    assert_eq!(grid.column_widths()[0], Some(800.));
    let key = grid.surface_key();
    assert!(renderer.scroll(&mut grid, key, 700., 0.));
    assert!(renderer.resize(&mut grid, 0, Some(20.), true));
    assert_eq!(renderer.column_size(0), Some((40., 100., 800.)));
    assert_eq!(grid.position.x, 700.);
    assert!(renderer.resize(&mut grid, 0, None, false));
    assert!(grid.position.x < 700.);
    assert_eq!(renderer.column_size(0), Some((100., 100., 800.)));
    assert!(grid.column_widths().iter().all(Option::is_none));
    grid.set_header(true);
    assert!(!renderer.resize(&mut grid, 1, Some(170.), false));
    assert!(grid.column_widths().iter().all(Option::is_none));
}

#[test]
fn header_sort_respects_editing_and_resize_targets() {
    let grid = synthetic(b"a,b\nc,d", COMMA).expect("sample");
    let mut renderer = scrolling_renderer(&grid);
    for header in [false, true] {
        renderer
            .frame
            .as_mut()
            .expect("painted frame")
            .geometry
            .view
            .header = header;
        let l = renderer
            .hit_layout(&grid, grid.surface_key())
            .expect("current layout");
        let x = l.column(0).expect("first column").end;
        let y = l.heading().start + 8.;
        assert_eq!(paint::sort_target(&l, x - 42., y), (!header).then_some(0));
        assert_eq!(paint::sort_target(&l, x - 26.1, y), (!header).then_some(0));
        assert_eq!(paint::sort_target(&l, x - 26., y), Some(0));
        assert_eq!(paint::sort_target(&l, x - 6.1, y), Some(0));
        assert_eq!(paint::sort_target(&l, x - 6., y), (!header).then_some(0));
        assert_eq!(paint::sort_target(&l, x - 14., y), Some(0));
        assert_eq!(paint::sort_target(&l, x - 4., y), None);
        assert_eq!(paint::sort_target(&l, x - 14., l.body_top() + 2.), None);
    }
}

#[test]
fn hiding_numbers_retires_old_hit_geometry() {
    let mut grid = synthetic(b"a,b\nc,d", COMMA).expect("sample");
    let renderer = scrolling_renderer(&grid);
    let key = grid.surface_key();
    assert!(renderer.hit_layout(&grid, key).is_some());
    grid.toggle_row_numbers();
    assert!(renderer.hit_layout(&grid, key).is_none());
}

#[test]
fn lift_and_landing_follow_the_painted_row_even_on_an_exact_drop() {
    use pell_design::table::{DragPreview, RowMove, motion::Time};
    use std::time::Duration;
    let grid = synthetic(b"a,b\nc,d\ne,f", COMMA).expect("sample");
    let renderer = scrolling_renderer(&grid);
    let view = renderer.frame.as_ref().expect("frame").geometry.view;
    let layout = renderer
        .painted_layout(&grid, grid.surface_key())
        .expect("painted");
    let start = layout.row(0).expect("first").start;
    let end = layout.row(1).expect("second").start;
    let mut motion = Motion::default();
    let frame = |motion: &mut Motion, ms| {
        motion.sample_at(&layout, view, false, Time::At(Duration::from_millis(ms)))
    };
    let preview = |top, to| DragPreview {
        movement: RowMove { from: 0, to },
        top,
        scroll: Scroll::default(),
    };
    motion.preview = Some(preview(start + 3., 0));
    let pickup = frame(&mut motion, 0).lift.expect("picked up");
    assert_eq!((pickup.top, pickup.level), (start, 0.));
    assert_eq!(pickup.destination, 0);
    motion.preview = Some(preview(end, 1));
    let rising = frame(&mut motion, 50).lift.expect("rising");
    assert_eq!(rising.level, 0.875);
    assert!(rising.lag < 0.);
    assert_eq!((rising.source, rising.destination), (0, 1));
    let dragged = frame(&mut motion, 100).lift.expect("drag");
    assert_eq!((dragged.top, dragged.level), (end, 1.));
    motion.land(true);
    let mut next = Motion::default();
    next.landing = motion.landing.take();
    let dropped = frame(&mut next, 100).lift.expect("landing");
    assert_eq!((dropped.source, dropped.top, dropped.level), (1, end, 1.));
    let midway = frame(&mut next, 164).lift.expect("still settling");
    assert_eq!(dropped.destination, 1);
    assert_eq!(dropped.lag, dragged.lag);
    assert_eq!(midway.level, 0.125);
    assert_eq!(midway.lag, dragged.lag * midway.level);
    assert!(!frame(&mut next, 228).displaced());

    motion.preview = Some(preview(end, 1));
    frame(&mut motion, 300);
    assert_eq!(frame(&mut motion, 400).lift.expect("drag").destination, 1);
    motion.land(false);
    let cancel = frame(&mut motion, 410).lift.expect("return");
    assert_eq!((cancel.source, cancel.destination), (0, 0));
}

#[test]
fn appearance_uses_source_scales_and_preserves_original_cells() {
    use pell_views::table_style::{Case, Places, Preset};
    let mut grid = synthetic(b"amount,id,year\n1.005,0042,1999\n0,0043,2000\n3,0044,2001\n4,0045,2002\nn/a,0046,2003\n999,0047,2004", COMMA).expect("sample");
    assert_eq!(grid.style(), &Preset::Plain.style());
    assert!(!grid.total());
    let old = grid.start_numeric_scan().expect("initial");
    grid.set_header(true);
    grid.set_total(true);
    assert_eq!(old.run(), Err(TableError::Stale));
    grid.start_numeric_scan()
        .expect("new")
        .run()
        .expect("analysis");
    assert!(grid.visible_total());
    let mut style = Preset::Bars.style();
    style.places = Places::Two;
    style.row.case = Case::Upper;
    let pending = grid
        .start_order(Order {
            sort: None,
            filter: Some((0, "1".into())),
        })
        .expect("filter");
    grid.set_style(style);
    let metrics = Metrics::new(&grid);
    let scale = metrics.scale(0).expect("four out of five");
    assert_eq!(scale.mark("4").expect("maximum").to, 1.);
    let zero = scale.mark("0").expect("zero");
    assert_eq!(zero.from, zero.to);
    let cells = grid.width_sample(grid.surface_key()).expect("sample");
    for (col, expected) in ["1.01", "0042", "1999"].into_iter().enumerate() {
        let value = cells.cell(1, col).expect("data");
        assert_eq!(
            display(value, &grid.style().row, metrics.scale(col), metrics.places),
            expected
        );
    }
    assert_eq!(grid.cell_text(1, 0).as_deref(), Some("1.005"));
    grid.accept_order(pending.run(|| false).expect("run"))
        .expect("style did not cancel filter");
    assert!(grid.total() && !grid.visible_total());
    assert!(grid.start_numeric_scan().is_none());
    assert_eq!(Metrics::new(&grid).scale(0), Some(scale));
}

#[test]
fn temporary_pin_changes_geometry_only_until_real_pins_take_over() {
    let mut grid = synthetic(b"a,b,c\n1,2,3", COMMA).expect("table");
    grid.set_selected(Some((1, 1)));
    grid.set_column_widths(vec![Some(90.), None, None]);
    let key = grid.surface_key();
    let mut motion = Motion::default();
    let area = Area {
        width: 400.,
        height: 280.,
        usable: sizing_frame(2, 400., 280., false).usable,
        motion: &mut motion,
        passive: false,
        movable: true,
    };
    let mount = grid.mount_preview();
    grid.set_pinned_preview(true);
    let frame = Frame::new(&grid, &area, 1.);
    let columns = Automatic::new(&[100.; 3], None).expect("columns");
    let layout = frame.layout(&columns, Scroll::default());
    assert_eq!(layout.columns()[0], 0..1);
    assert_eq!(grid.requested_pins(), 0);
    assert_eq!(grid.selected, Some((1, 1)));
    assert_eq!(grid.column_widths(), [Some(90.), None, None]);
    grid.set_pinned_preview(false);
    assert_eq!(grid.surface_key(), key);
    assert_eq!(grid.layout_pins(), 0);
    grid.set_pinned_preview(true);
    drop(mount);
    assert_eq!(grid.layout_pins(), 0);
    let _remounted = grid.mount_preview();
    grid.set_pinned_preview(true);
    grid.set_requested_pins(2);
    assert_eq!(grid.layout_pins(), 2);
    grid.set_requested_pins(0);
    assert_eq!(grid.layout_pins(), 0);
    let mut one = synthetic(b"a\nb", COMMA).expect("one column");
    one.set_pinned_preview(true);
    assert_eq!(one.layout_pins(), 0);
}

#[test]
fn measurement_tracks_transformed_text_and_size_without_changing_source() {
    use pell_views::table_style::{Case, Preset, Weight};
    let mut grid = synthetic("head,b\nstraße,2".as_bytes(), COMMA).expect("table");
    grid.set_header(true);
    let mut style = Preset::Editorial.style();
    style.row.case = Case::Upper;
    style.row.size = 18;
    style.row.weight = Weight::Heavy;
    grid.set_style(style);
    let frame = sizing_frame(2, 180., 150., false);
    let font = gpui::font("system-ui");
    let mut found = false;
    let widths = Widths::prepare(
        None,
        &grid,
        &font,
        &frame,
        typography::native_font,
        |face, text, style, size| {
            if text == "STRASSE" {
                assert_eq!(style.weight, Weight::Heavy);
                assert_eq!(face.weight, FontWeight(800.));
                assert_eq!(size, 18.);
                found = true;
            }
            50.
        },
    )
    .expect("widths");
    assert!(found);
    assert_eq!(grid.cell_text(1, 0).as_deref(), Some("straße"));
    grid.set_style(Preset::Plain.style());
    assert!(measured(Some(widths), &grid, &frame, &font).1 > 0);
}

#[test]
fn ink_and_underline_do_not_reshape_the_sample() {
    let mut grid = synthetic(b"City,Name\nRibe,Ada\nYork,Lee", COMMA).expect("sample");
    let frame = sizing_frame(3, 700., 500., false);
    let font = gpui::font("system-ui");
    let (widths, initial) = measured(None, &grid, &frame, &font);
    assert!(initial > 0);
    let mut style = grid.style().clone();
    style.row.ink = pell_views::table_style::Ink::Green;
    style.head.underline = true;
    grid.set_style(style);
    assert_eq!(measured(Some(widths), &grid, &frame, &font).1, 0);
}
