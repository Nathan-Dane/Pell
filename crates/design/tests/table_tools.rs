use pell_design::table::{Automatic, Bounds, Scroll, Viewport, tools};

fn place(width: f32, sidebar: f32) -> tools::Layout {
    tools::layout(width, 420., sidebar, [70., 42., 24.]).expect("controls fit")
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
fn client_width_switches_both_islands_together() {
    let normal = place(631., 0.);
    assert_eq!(normal.bar, rect(14., 366., 339., 406.));
    assert_eq!(normal.divider, rect(193., 377.5, 194., 394.5));
    let status = normal.status.expect("position");
    assert!(!status.show_details);
    assert_eq!(status.bounds, rect(527., 374., 617., 406.));

    for width in [630., 430., 396., 395.] {
        let small = place(width, 274.);
        assert_eq!(small.bar, rect(8., 366., 282., 406.));
        assert_eq!(small.divider, rect(159., 377.5, 160., 394.5));
        assert_eq!(small.usable.right, width);
        for (i, x) in [12., 41., 70., 99., 128., 163., 192., 221., 250.]
            .into_iter()
            .enumerate()
        {
            assert_eq!(small.targets[i], rect(x, 370., x + 28., 402.));
        }
        if width < 396. {
            assert!(small.status.is_none());
        } else {
            let status = small.status.expect("position");
            assert!(!status.show_details);
            assert_eq!(status.bounds, rect(width - 98., 370., width - 8., 402.));
        }
    }
}

#[test]
fn center_and_details_depend_on_the_pane() {
    let wide = place(1034., 274.);
    assert_eq!(wide.bar, rect(491.5, 366., 816.5, 406.));
    assert_eq!(wide.targets[4], rect(631.5, 370., 663.5, 402.));
    assert_eq!(wide.targets[5], rect(678.5, 370., 710.5, 402.));
    let status = wide.status.expect("full");
    assert!(status.show_details);
    assert_eq!(status.bounds, rect(836., 374., 1020., 406.));
    let mid = place(1033.75, 274.);
    assert_eq!(mid.bar.left, 288.);
    assert!(!mid.status.expect("position").show_details);
    assert_eq!(mid.usable, rect(0., 0., 759.75, 366.));
    let long = tools::layout(760., 420., 0., [220., 80., 50.]).expect("bar");
    let clipped = long.status.expect("position");
    assert!(!clipped.show_details);
    assert_eq!(clipped.bounds.left, long.bar.right);
}

#[test]
fn overlays_center_on_the_target_and_stay_inside_the_client() {
    let layout = place(396., 0.);
    assert_eq!(layout.popover(0, 100.), Some(rect(8., 258., 276., 358.)));
    assert_eq!(layout.popover(8, 100.), Some(rect(120., 258., 388., 358.)));
    assert_eq!(
        layout.tip(1, 71.5, 24.5),
        Some(rect(19.25, 333.5, 90.75, 358.))
    );
    assert_eq!(layout.tip(8, 800., 500.), Some(rect(8., 8., 388., 358.)));
    assert!(layout.popover(9, 20.).is_none());
    let short = tools::layout(280., 80.5, 0., [0.; 3]).expect("bar");
    assert_eq!(short.popover(0, 100.), Some(rect(8., 8., 272., 18.5)));
    let minimum = tools::layout(274., 40., 0., [0.; 3]).expect("bar");
    assert_eq!(minimum.bar, rect(0., 0., 274., 40.));
    assert!(minimum.tip(0, 50., 20.).is_none());
    assert!(tools::layout(273., 40., 0., [0.; 3]).is_none());
    assert!(tools::layout(430., 39., 0., [0.; 3]).is_none());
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
