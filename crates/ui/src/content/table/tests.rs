use super::*;
use pell_views::{
    presentation::gallery_table::{COMMA, synthetic},
    surface::table::Order,
};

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
fn stale_and_filtered_windows_never_certify_fit() {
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
        None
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

#[test]
fn old_scroll_events_cannot_move_a_new_frame() {
    let input = "x,y\n".repeat(50);
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("safe sample");
    let key = grid.surface_key();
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
    };
    let columns = Automatic::new(&[100.; 2], None).expect("positive widths");
    let row_height = frame.layout(&columns, Scroll::default()).row_height();
    let renderer = Renderer {
        widths: Some(Widths {
            key,
            font: gpui::font("system-ui"),
            columns,
        }),
        frame: Some((frame, row_height)),
    };
    assert!(renderer.scroll(&mut grid, key, 0., row_height));
    assert_eq!(grid.position.record, 1);
    grid.set_header(true);
    let before = grid.position;
    assert!(!renderer.scroll(&mut grid, key, 0., row_height));
    assert_eq!(grid.position, before);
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
