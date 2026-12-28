use pell_design::placement::{self, EDGE, GROUP, LowerInput};
use pell_design::table::{Automatic, Bounds, Scroll, Viewport, tools};
use pell_design::{CONTROL_HEIGHT, ISLAND_INSET};

fn place(width: f32, sidebar: f32) -> tools::Layout {
    tools::layout(width, 420., sidebar, 2., [70., 42.]).expect("controls fit")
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
            assert_eq!(layout.targets.len(), 10);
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
                if i == 6 {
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
fn save_as_remains_reachable_at_every_spacing_step() {
    for width in 353..=430 {
        let layout = place(width as f32, 0.);
        for pair in layout.targets.windows(2) {
            assert!(pair[0].right <= pair[1].left);
        }
        let save_as = layout.targets[9];
        assert!(save_as.right - save_as.left >= 31.);
        assert_eq!(save_as.right + ISLAND_INSET, layout.bar.right);
        assert!(layout.bar.right <= width as f32 - EDGE);
        assert!(layout.tip(9, 72., 30.).is_some());
    }
}

#[test]
fn status_drops_details_then_position_before_displacing_tools() {
    for (width, expected) in [
        (430., None),
        (586.75, None),
        (587., Some((90., false))),
        (630., Some((90., false))),
        (631., Some((90., false))),
        (698.75, Some((90., false))),
        (699., Some((146., true))),
        (759., Some((146., true))),
        (760., Some((146., true))),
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
    let long = tools::layout(760., 420., 0., 2., [220., 80.]).expect("bar");
    assert!(long.status.is_none());
    assert_eq!(long.bar, place(760., 0.).bar);
    assert!(place(735., 257.).status.is_none());
}

#[test]
fn overlays_center_on_the_target_and_stay_inside_the_client() {
    let layout = place(396., 0.);
    assert_eq!(layout.popover(0, 100.), Some(rect(8., 258., 276., 358.)));
    assert_eq!(layout.popover(9, 100.), Some(rect(120., 258., 388., 358.)));
    assert_eq!(
        layout.tip(1, 71.5, 24.5),
        Some(rect(36.75, 333.5, 108.25, 358.))
    );
    assert_eq!(layout.tip(9, 800., 500.), Some(rect(8., 8., 388., 358.)));
    assert!(layout.popover(10, 20.).is_none());
    let short = tools::layout(353., 80.5, 0., 2., [0.; 2]).expect("bar");
    assert_eq!(short.popover(0, 100.), Some(rect(8., 8., 276., 18.5)));
    let minimum = tools::layout(353., 40., 0., 2., [0.; 2]).expect("bar");
    assert_eq!(minimum.bar, rect(14., 0., 339., 40.));
    assert!(minimum.tip(0, 50., 20.).is_none());
    assert!(tools::layout(352., 40., 0., 2., [0.; 2]).is_none());
    assert!(tools::layout(430., 39., 0., 2., [0.; 2]).is_none());
}

#[test]
fn desktop_panels_and_hints_clear_stacked_status_without_moving_targets() {
    for width in [430., 478., 1080.] {
        let mut layout = place(width, 0.);
        let targets = layout.targets;
        let mut lower = placement::lower(LowerInput {
            client_width: width,
            left_inset: 0.,
            right_inset: 0.,
            tools_width: layout.bar.right - layout.bar.left,
            tools_height: GROUP,
            status: Some(placement::StatusInput {
                side: placement::StatusSide::Right,
                document_width: 146.,
                selection_width: None,
                selection_kind: Some(placement::SelectionKind::Text),
            }),
            sheet_open: false,
        });
        let status = lower.status.as_mut().expect("status");
        assert_eq!(status.stacked, width < 1080.);
        if width == 478. {
            // A wrapped status grows above its original shell.
            status.shell.height += 24.;
            lower.clearance += 24.;
        }
        let anchor = if status.stacked {
            420. - status.shell.bottom - status.shell.height
        } else {
            layout.bar.top
        };
        layout.place_in_frame(lower, 420.);
        assert_eq!(layout.targets, targets);
        for index in [1, 4] {
            let panel = layout.popover(index, 210.).expect("pins or filter");
            let hint = layout.tip(index, 120., 30.).expect("hint");
            assert_eq!(panel.bottom, anchor - 8.);
            assert_eq!(hint.bottom, panel.bottom);
            assert_eq!(panel.bottom - panel.top, 210.);
        }
    }
}

#[test]
fn only_automatic_fit_reserves_the_toolbar_height() {
    let layout = place(430., 0.);
    let view = Viewport {
        row_numbers: true,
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
