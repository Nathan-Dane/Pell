use super::*;
use pell_views::{
    presentation::gallery_table::{COMMA, synthetic},
    surface::table::Order,
};

fn coverage(bytes: &[u8]) -> Option<usize> {
    let grid = synthetic(bytes, COMMA).unwrap();
    complete_records(&grid, &grid.width_sample(grid.surface_key()).unwrap())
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
    let mut grid = synthetic(input.as_bytes(), COMMA).unwrap();
    grid.set_header(true);
    let sample = grid.width_sample(grid.surface_key()).unwrap();
    assert_eq!(complete_records(&grid, &sample), None);
}

#[test]
fn stale_and_filtered_windows_never_certify_fit() {
    let mut grid = synthetic(b"a,b\nax,1\nay,2", COMMA).unwrap();
    let sample = grid.width_sample(grid.surface_key()).unwrap();
    grid.set_header(true);
    assert_eq!(complete_records(&grid, &sample), None);
    let order = Order {
        filter: Some((0, "a".into())),
        sort: None,
    };
    let reply = grid.start_order(order).unwrap().run(|| false).unwrap();
    grid.accept_order(reply).unwrap();
    assert_eq!(grid.display_rows(), grid.index().records());
    assert_eq!(
        complete_records(&grid, &grid.width_sample(grid.surface_key()).unwrap()),
        None
    );
}

#[test]
fn moving_cells_clip_at_the_pin_and_body_edges() {
    let columns = Automatic::new(&[100.; 10], None).unwrap();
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
