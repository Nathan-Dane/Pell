use super::*;

const BLACK: Color = Color { rgb: 0, alpha: 1. };
const CLEAR: Color = Color { rgb: 0, alpha: 0. };
const EFFECT: Backdrop = Backdrop {
    blur: 6.,
    saturation: 1.,
};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<f32> {
    Bounds::new(point(x, y), size(w, h))
}

fn render(x: f32, viewport: Bounds<f32>) -> Output {
    let mut grid =
        Grid::new(rect(0., 0., 60., 24.), viewport, 0xffffff, EFFECT.blur).expect("small island");
    grid.rect(rect(x, 6., 8., 12.), BLACK).expect("ink");
    grid.finish(CLEAR, EFFECT, [0; 3], [255; 3])
}

#[test]
fn moving_ink_changes_both_axes_and_leaves_no_stale_tile() {
    let view = rect(0., 0., 100., 100.);
    let middle = |x| {
        let Output::Image {
            width,
            height,
            bgra,
        } = render(x, view)
        else {
            panic!("missing tile")
        };
        assert_eq!((width, height, bgra.len()), (30, 12, 30 * 12 * 4));
        assert!(bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert!(bgra[4 * (6 * 30 + 6)] <= bgra[4 * 6]);
        bgra[4 * 6 * 30..4 * 7 * 30].to_vec()
    };
    let left = middle(8.);
    let right = middle(44.);
    assert!(left[4 * 6] < right[4 * 6]);
    assert!(right[4 * 24] < left[4 * 24]);
    assert!(matches!(render(90., view), Output::Clear));
}

#[test]
fn padding_reaches_outside_island_but_never_outside_viewport() {
    let Output::Image { bgra, .. } = render(-8., rect(-12., 0., 100., 24.)) else {
        panic!("missing halo")
    };
    assert!(bgra[4 * 6 * 30] < 255);
    assert_eq!(bgra[4 * (6 * 30 + 29)], 255);
    assert!(matches!(render(-8., rect(0., 0., 60., 24.)), Output::Clear));
}

#[test]
fn saturation_then_rgb_limits_then_translucent_tint() {
    let red = [255., 0., 0.];
    assert_eq!(tint(red, CLEAR, 0., [0; 3], [255; 3]), [54, 54, 54, 255]);
    assert_eq!(
        tint(
            red,
            Color {
                rgb: 0xff00ff,
                alpha: 0.5
            },
            1.,
            [0, 20, 40],
            [205, 255, 255]
        ),
        [148, 10, 230, 255]
    );
    assert_eq!(
        tint(red, CLEAR, 0., [10, 20, 70], [40, 80, 100]),
        [70, 54, 40, 255]
    );
}

#[test]
fn reject_invalid_sizes_and_excessive_filter_or_paint_work() {
    let view = rect(0., 0., 8192., 8192.);
    for extent in [0., f32::NAN, f32::INFINITY, 8192.] {
        assert!(Grid::new(rect(0., 0., extent, extent), view, 0, 14.).is_none());
    }
    let mut grid = Grid::new(rect(0., 0., 256., 100.), view, 0, 14.).expect("island");
    grid.remaining = 1;
    assert!(grid.rect(view, BLACK).is_none());
}

#[test]
fn a_full_sidebar_is_sampled_more_coarsely_within_the_same_limits() {
    for (width, height, fits) in [
        (244., 700., true),
        (1424., 844., true),
        (1904., 1024., true),
        (2544., 1384., true),
        (5104., 1384., false),
    ] {
        let area = rect(8., 48., width, height);
        let grid = Grid::new(area, area, 0, 20.);
        assert_eq!(grid.is_some(), fits, "{width} {height}");
        let Some(grid) = grid else { continue };
        assert!(grid.pixels.len() <= 48_000);
        assert!(grid.x.step <= 10. && grid.y.step <= 10.);
        // The tile and its guard texels fit the atlas.
        assert!(grid.x.count <= 510 && grid.y.count <= 510);
    }
    let island = rect(0., 0., 600., 40.);
    let grid = Grid::new(island, island, 0, 16.8).expect("island");
    assert!(grid.x.step <= 16.8 / 3., "small surfaces keep full detail");
}

#[test]
fn traffic_light_exclusion_also_clips_the_island_halo() {
    let viewport = rect(0., 0., 400., 200.);
    let area =
        crate::viewport::PaintArea::new(viewport.map(gpui::px), gpui::px(88.), gpui::px(48.), 2.);
    let mut grid = Grid::new(rect(92., 8., 80., 40.), viewport, 0xffffff, 16.8).expect("island");
    grid.clip_caption(area);
    let hidden = rect(70., 20., 18., 28.);
    assert_eq!(grid.cost(hidden), 0);
    grid.rect(hidden, BLACK).expect("hidden");
    assert!(!grid.touched);
    grid.rect(rect(88., 20., 8., 8.), BLACK).expect("beside");
    assert!(grid.touched);
    assert!(grid.cost(rect(70., 48., 8., 8.)) > 0);
}
