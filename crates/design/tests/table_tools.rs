use pell_design::placement::{self, EDGE, GROUP, LowerInput};
use pell_design::table::{Automatic, Bounds, Scroll, Viewport, tools};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET};

fn place(width: f32, sidebar: f32) -> tools::Layout {
    tools::layout(width, 420., sidebar, 2., [70., 42., 24.]).expect("controls fit")
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> Bounds {
    Bounds {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn tools_follow_shared_placement_across_pane_widths() {
    for pane in [430., 478., 630., 631., 759., 760., 1080.] {
        for sidebar in [0., 257.] {
            let width = pane + sidebar;
            let layout = place(width, sidebar);
            let bar = layout.bar;
            let shared = placement::lower(LowerInput {
                client_width: width,
                left_inset: sidebar,
                right_inset: 0.,
                tools_width: bar.right - bar.left,
                tools_height: GROUP,
                status: None,
                sheet_open: false,
            })
            .tools
            .expect("tools");
            assert_eq!(bar.left, shared.left);
            assert_eq!(bar.left + bar.right, width + sidebar);
            assert_eq!(bar.bottom, 420. - shared.bottom);
            assert_eq!(bar.top, bar.bottom - shared.height);
            assert_eq!(layout.usable, rect(0., 0., pane, bar.top));
            let mut x = bar.left + ISLAND_INSET;
            for (i, target) in layout.targets.iter().enumerate() {
                if i == 5 {
                    assert!(layout.divider.left >= x);
                    x = layout.divider.right + (layout.divider.left - x) + 2.;
                }
                assert_eq!(
                    *target,
                    rect(
                        x,
                        bar.top + ISLAND_INSET,
                        x + CONTROL_HEIGHT,
                        bar.bottom - ISLAND_INSET
                    )
                );
                x = target.right + 2.;
            }
            assert_eq!(x - 2. + ISLAND_INSET, bar.right);
        }
    }
}

#[test]
fn status_drops_details_then_position_before_displacing_tools() {
    for (width, expected) in [
        (430., None),
        (552.75, None),
        (553., Some((90., false))),
        (630., Some((90., false))),
        (631., Some((90., false))),
        (740.75, Some((90., false))),
        (741., Some((184., true))),
        (759., Some((184., true))),
        (760., Some((184., true))),
    ] {
        let layout = place(width, 0.);
        assert_eq!(layout.bar.left + layout.bar.right, width);
        assert_eq!(
            layout.status.map(|s| {
                assert_eq!(s.bounds.right, width - EDGE);
                assert_eq!(s.bounds.bottom, layout.bar.bottom);
                assert!(s.bounds.left >= layout.bar.right + 10.);
                (s.bounds.right - s.bounds.left, s.show_details)
            }),
            expected
        );
    }
    let long = tools::layout(760., 420., 0., 2., [220., 80., 50.]).expect("bar");
    assert!(long.status.is_none());
    assert_eq!(long.bar, place(760., 0.).bar);
    assert!(place(735., 257.).status.is_none());
}

#[test]
fn overlays_center_on_the_target_and_stay_inside_the_client() {
    let layout = place(396., 0.);
    assert_eq!(layout.popover(0, 100.), Some(rect(8., 258., 276., 358.)));
    assert_eq!(layout.popover(8, 100.), Some(rect(120., 258., 388., 358.)));
    assert_eq!(
        layout.tip(1, 71.5, 24.5),
        Some(rect(53.75, 333.5, 125.25, 358.))
    );
    assert_eq!(layout.tip(8, 800., 500.), Some(rect(8., 8., 388., 358.)));
    assert!(layout.popover(9, 20.).is_none());
    let short = tools::layout(353., 80.5, 0., 2., [0.; 3]).expect("bar");
    assert_eq!(short.popover(0, 100.), Some(rect(8., 8., 276., 18.5)));
    let minimum = tools::layout(353., 40., 0., 2., [0.; 3]).expect("bar");
    assert_eq!(minimum.bar, rect(14., 0., 339., 40.));
    assert!(minimum.tip(0, 50., 20.).is_none());
    assert!(tools::layout(352., 40., 0., 2., [0.; 3]).is_none());
    assert!(tools::layout(430., 39., 0., 2., [0.; 3]).is_none());
}

#[test]
fn only_automatic_fit_reserves_the_toolbar_height() {
    let layout = place(430., 0.);
    let view = Viewport {
        width: 430.,
        height: 420.,
        records: 11,
        header: false,
        compact: false,
        pins: 0,
    };
    let columns = Automatic::new(&[100.], Some(view.records)).expect("columns");
    let full = rect(0., 0., view.width, view.height);
    assert!(
        columns
            .layout(view, Scroll::default(), full, 1.)
            .is_fitted()
    );
    let end = Scroll {
        record: usize::MAX,
        ..Scroll::default()
    };
    let regular = columns.layout(view, end, layout.usable, 1.);
    assert!(!regular.is_fitted());
    assert_eq!(regular.row(10).expect("last").end, 320.);
}
