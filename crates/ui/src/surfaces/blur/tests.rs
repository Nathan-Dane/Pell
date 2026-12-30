use super::*;

impl Blur {
    pub(in crate::surfaces) fn assert_same_admission(&self, other: &Self) {
        self.budget.assert_same_admission(&other.budget);
    }
}

const BLACK: Color = Color { rgb: 0, alpha: 1. };
/// All local faces share the same kernel.
const RADIUS: f32 = 24.;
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
    grid.finish(
        CLEAR,
        EFFECT,
        Limits {
            low: [0; 3],
            high: [255; 3],
            gain: 1.,
        },
    )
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
    let limits = |low, high| Limits {
        low,
        high,
        gain: 1.,
    };
    // Paper on a limit leaves no room, so these show each stage exactly.
    let at =
        |paper, fill, saturation, low, high| tint(red, paper, fill, saturation, limits(low, high));
    let half = Color {
        rgb: 0xff00ff,
        alpha: 0.5,
    };
    assert_eq!(
        at([205., 20., 40.], half, 1., [0, 20, 40], [205, 20, 40]),
        [148, 10, 230, 255]
    );
    // Without saturation red is a dark gray. Each channel eases into its room.
    let [b, g, r, _] = at([10.; 3], CLEAR, 0., [10; 3], [40, 80, 255]);
    assert!(10 < r && r < g && g < b && b < 55 && r < 40);
}

#[test]
fn easing_keeps_paper_fixed_and_never_passes_a_limit() {
    let limits = Limits {
        low: [0; 3],
        high: [96; 3],
        gain: 2.,
    };
    let paper = [23.; 3];
    assert_eq!(limits.ease(paper, paper), paper);
    let mut last = limits.ease([-255.; 3], paper);
    assert!(last.iter().all(|v| *v >= 0.));
    for value in -254..=510 {
        let next = limits.ease([value as f32; 3], paper);
        for c in 0..3 {
            // Nearly at the limit, rounding can step back a little.
            assert!(next[c] >= last[c] - 1e-3 && next[c] <= limits.high[c] as f32);
        }
        last = next;
    }
}

#[test]
fn ordinary_ink_densities_reach_different_faces_through_the_whole_filter() {
    use pell_design::appearance::{ColorScheme, SurfaceRole, Theme};
    // Even ink wider than the filter, as prose looks at this radius. Values are
    // RGB at 0, 5, 10, 15, 20, 30 and 100% ink.
    let densities = [0., 0.05, 0.10, 0.15, 0.20, 0.30, 1.];
    for (scheme, role, expected) in [
        (
            ColorScheme::Light,
            SurfaceRole::Island,
            [
                0xffffff, 0xf9f9f9, 0xf3f3f3, 0xededed, 0xe9e9e9, 0xe5e5e5, 0xe4e4e4,
            ],
        ),
        (
            ColorScheme::Dark,
            SurfaceRole::Island,
            [
                0x242424, 0x2a2a2a, 0x303030, 0x353535, 0x373737, 0x393939, 0x393939,
            ],
        ),
        (
            ColorScheme::Light,
            SurfaceRole::SpaceSheet,
            [
                0xffffff, 0xf6f6f6, 0xededed, 0xe7e7e7, 0xe4e4e4, 0xe2e2e2, 0xe2e2e2,
            ],
        ),
        (
            ColorScheme::Dark,
            SurfaceRole::SpaceSheet,
            [
                0x292929, 0x2b2b2b, 0x2c2c2c, 0x2d2d2d, 0x2e2e2e, 0x2e2e2e, 0x2e2e2e,
            ],
        ),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let p = theme.palette();
        let local = theme.local_surface(role).expect("standard contrast");
        let effect = local.recipe.backdrop.expect("local filter");
        let area = rect(0., 0., 300., 40.);
        let faces = densities.map(|alpha| {
            let view = area.dilate(200.);
            let mut grid = Grid::new(area, view, p.paper, effect.blur).expect("island");
            grid.rect(view, Color { rgb: p.ink, alpha }).expect("ink");
            grid.touched.fill(true);
            let limits = Limits {
                low: local.min_rgb,
                high: local.max_rgb,
                gain: local.ink_gain,
            };
            let Output::Image { bgra, .. } = grid.finish(local.recipe.fill, effect, limits) else {
                panic!("missing tile")
            };
            let pixels = bgra.as_chunks::<4>().0;
            assert!(pixels.iter().all(|p| *p == pixels[0]), "even ink");
            let [b, g, r, _] = pixels[0];
            u32::from_be_bytes([0, r, g, b])
        });
        assert_eq!(
            faces.map(|v| format!("{v:06x}")),
            expected.map(|v: u32| format!("{v:06x}")),
            "{scheme:?} {role:?}"
        );
        // Up to 20% every step shows, even where a hard limit was flat from 10%.
        assert!(faces[..5].windows(2).all(|pair| pair[0] != pair[1]));
    }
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
        let grid = Grid::new(area, area, 0, RADIUS);
        assert_eq!(grid.is_some(), fits, "{width} {height}");
        let Some(grid) = grid else { continue };
        assert!(grid.pixels.len() <= 48_000);
        assert!(grid.step <= 10.);
        // The tile and its guard texels fit the atlas.
        assert!(grid.tiles[0].x.count <= 510 && grid.tiles[0].y.count <= 510);
    }
    let island = rect(0., 0., 600., 40.);
    let grid = Grid::new(island, island, 0, RADIUS).expect("island");
    assert!(grid.step <= RADIUS / 3., "small surfaces keep full detail");
}

#[test]
fn text_behind_the_traffic_lights_reaches_the_island_beside_them() {
    let viewport = rect(0., 0., 400., 200.);
    let mut grid = Grid::new(rect(92., 8., 80., 40.), viewport, 0xffffff, RADIUS).expect("island");
    let corner = rect(70., 20., 18., 28.);
    assert!(grid.cost(corner) > 0);
    grid.rect(corner, BLACK).expect("halo");
    assert!(grid.touched.contains(&true));
}

/// Fixed metrics and solid glyphs, so admission does not depend on a font.
#[derive(Default)]
pub(in crate::surfaces) struct Blocks {
    /// Each run that the filter considers asks for its font once.
    pub runs: std::sync::atomic::AtomicUsize,
}

impl PlatformTextSystem for Blocks {
    fn add_fonts(&self, _: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        Ok(())
    }
    fn all_font_names(&self) -> Vec<String> {
        Vec::new()
    }
    fn font_id(&self, _: &gpui::Font) -> gpui::Result<gpui::FontId> {
        Ok(gpui::FontId(0))
    }
    fn font_metrics(&self, id: gpui::FontId) -> gpui::FontMetrics {
        self.runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        gpui::NoopTextSystem.font_metrics(id)
    }
    fn typographic_bounds(
        &self,
        id: gpui::FontId,
        glyph: gpui::GlyphId,
    ) -> gpui::Result<Bounds<f32>> {
        gpui::NoopTextSystem.typographic_bounds(id, glyph)
    }
    fn advance(&self, id: gpui::FontId, glyph: gpui::GlyphId) -> gpui::Result<gpui::Size<f32>> {
        gpui::NoopTextSystem.advance(id, glyph)
    }
    fn glyph_for_char(&self, _: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        Some(gpui::GlyphId(ch as u32))
    }
    fn glyph_raster_bounds(
        &self,
        _: &gpui::RenderGlyphParams,
    ) -> gpui::Result<Bounds<gpui::DevicePixels>> {
        let px = gpui::DevicePixels;
        Ok(Bounds::new(point(px(0), px(-20)), size(px(16), px(24))))
    }
    fn rasterize_glyph(
        &self,
        key: &gpui::RenderGlyphParams,
        bounds: Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        let mut size = bounds.size;
        size.width.0 += i32::from(key.subpixel_variant.x != 0);
        size.height.0 += i32::from(key.subpixel_variant.y != 0);
        let area = size.width.0 * size.height.0;
        Ok((size, vec![90; area as usize]))
    }
    fn layout_line(&self, text: &str, size: Pixels, runs: &[gpui::FontRun]) -> LineLayout {
        gpui::NoopTextSystem.layout_line(text, size, runs)
    }
    fn recommended_rendering_mode(&self, _: gpui::FontId, _: Pixels) -> gpui::TextRenderingMode {
        gpui::TextRenderingMode::Grayscale
    }
}

/// A dense row of 100 glyphs in one or more font runs.
pub(in crate::surfaces) fn dense_row(seed: usize, runs: usize) -> LineLayout {
    let mut row = LineLayout {
        font_size: gpui::px(17.),
        width: gpui::px(800.),
        ascent: gpui::px(16.),
        descent: gpui::px(4.),
        runs: Vec::new(),
        len: 100,
    };
    for run in 0..runs {
        let mut glyphs = gpui::ShapedGlyphs::default();
        for i in (0..100).filter(|i| i * runs / 100 == run) {
            glyphs.push(gpui::ShapedGlyph {
                id: gpui::GlyphId(((seed * 7 + i) % 50) as u32),
                position: point(gpui::px(i as f32 * 8.), gpui::px(0.)),
                index: i,
                is_emoji: false,
            });
        }
        row.runs.push(gpui::ShapedRun {
            font_id: gpui::FontId(run),
            glyphs,
        });
    }
    row
}

// All faces sample the same source on both cold and warm frames. Outer
// islands beyond the paragraph's halo must remain clear.
fn check_group<'a>(
    blur: &mut Blur,
    view: Bounds<Pixels>,
    surfaces: &[(Bounds<f32>, bool)],
    source: impl IntoIterator<Item = Primitive<'a>>,
) {
    blur.begin_frame();
    let areas: Vec<_> = surfaces
        .iter()
        .map(|(area, _)| area.map(gpui::px))
        .collect();
    let filtered = blur
        .filter(&areas, view, 2., 0xffffff, RADIUS, source)
        .expect("group within frame budget");
    assert_eq!(blur.passes, 1);
    let effect = Backdrop {
        blur: RADIUS,
        saturation: 1.3,
    };
    let limits = Limits {
        low: [0; 3],
        high: [255; 3],
        gain: 1.,
    };
    for (i, (area, ink)) in surfaces.iter().enumerate() {
        match filtered.face(i, CLEAR, effect, limits) {
            Output::Image {
                width,
                height,
                bgra,
            } if *ink => {
                assert_eq!(bgra.len(), (width * height * 4) as usize);
                assert!(
                    bgra.as_chunks::<4>().0.iter().any(|pixel| pixel[1] < 255),
                    "{area:?}"
                );
            }
            Output::Clear if !ink => {}
            _ => panic!("unexpected filter output at {area:?}"),
        }
    }
}

#[test]
fn a_full_sidebar_and_the_other_islands_share_one_frame_of_dense_text() {
    for (width, height) in [(1920., 1080.), (1920., 1200.), (2560., 1440.)] {
        for runs in [1, 3] {
            let rows: Vec<_> = (0..(height / 24.) as usize + 1)
                .map(|seed| dense_row(seed, runs))
                .collect();
            let view = rect(0., 0., width, height).map(gpui::px);
            let surfaces = [
                (rect(96., 8., 40., 40.), false),
                (rect(width / 2. - 400., 8., 800., 40.), true),
                (rect(width - 90., 8., 80., 40.), false),
                (rect(8., 52., width - 16., height - 60.), true),
            ];
            let mut blur = Blur::new(Arc::new(Blocks::default()));
            for _ in 0..2 {
                let source = rows
                    .iter()
                    .enumerate()
                    .map(|(row, layout)| Primitive::Line {
                        origin: point(gpui::px(width / 2. - 400.), gpui::px(row as f32 * 24.)),
                        height: gpui::px(24.),
                        layout,
                        ink: BLACK,
                    });
                check_group(&mut blur, view, &surfaces, source);
            }
        }
    }
}

#[test]
fn rows_out_of_reach_cost_nothing_and_the_halo_is_kept() {
    let limits = Limits {
        low: [0; 3],
        high: [255; 3],
        gain: 1.,
    };
    let view = rect(0., 0., 900., 2000.).map(gpui::px);
    let area = rect(100., 1000., 300., 40.).map(gpui::px);
    let near = dense_row(1, 1);
    // Far more glyphs than one frame may visit, in a row that cannot matter.
    let far = {
        let mut row = dense_row(0, 1);
        row.runs = vec![row.runs[0].clone(); 6000];
        row
    };
    let render = |tops: &[(f32, &LineLayout)]| {
        let source = tops.iter().map(|&(top, layout)| Primitive::Line {
            origin: point(gpui::px(100.), gpui::px(top)),
            height: gpui::px(24.),
            layout,
            ink: BLACK,
        });
        let effect = Backdrop {
            blur: 16.8,
            saturation: 1.,
        };
        Blur::new(Arc::new(Blocks::default()))
            .render(area, view, 2., 0xffffff, CLEAR, effect, limits, source)
    };
    let pixels = |output| match output {
        Output::Image { bgra, .. } => bgra,
        _ => panic!("missing tile"),
    };
    // The filter reaches about 50 px past the island. Each row there counts.
    let alone = pixels(render(&[(1010., &near)]));
    for halo in [960., 1050.] {
        assert!(
            pixels(render(&[(1010., &near), (halo, &near)])) != alone,
            "{halo}"
        );
    }
    for away in [0., 1900.] {
        assert!(
            pixels(render(&[(1010., &near), (away, &far)])) == alone,
            "{away}"
        );
    }
    assert!(matches!(render(&[(1010., &far)]), Output::Opaque));
}

#[test]
fn prose_shows_as_soft_shapes_under_an_island_in_both_themes() {
    use pell_design::appearance::{ColorScheme, SurfaceRole, Theme};
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let p = theme.palette();
        let local = theme
            .local_surface(SurfaceRole::Island)
            .expect("standard contrast");
        let effect = local.recipe.backdrop.expect("local filter");
        assert_eq!(effect.blur, RADIUS);
        let area = rect(0., 0., 400., 40.);
        // Lines of 7 px high text every 24 px, about as dark as real glyphs,
        // that end halfway across the island.
        let face = |scroll: f32, end: f32| {
            let mut grid =
                Grid::new(area, area.dilate(100.), p.paper, effect.blur).expect("island");
            for line in -4..6 {
                for word in 0..12 {
                    let x = -100. + word as f32 * 42.;
                    let top = line as f32 * 24. - scroll;
                    let color = Color {
                        rgb: p.ink,
                        alpha: 0.4,
                    };
                    let width = 34_f32.min(end - x);
                    if width > 0. {
                        grid.rect(rect(x, top, width, 7.), color).expect("word");
                    }
                }
            }
            let limits = Limits {
                low: local.min_rgb,
                high: local.max_rgb,
                gain: local.ink_gain,
            };
            let Output::Image { width, bgra, .. } = grid.finish(local.recipe.fill, effect, limits)
            else {
                panic!("missing tile")
            };
            let green: Vec<i32> = bgra
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[1].into())
                .collect();
            (width as usize, green)
        };
        let (width, prose) = face(0., 200.);
        let row = &prose[2 * width..3 * width];
        let blank = row[width - 1];
        let shift = (row[width / 8] - blank).abs();
        assert!(shift >= 10, "{scheme:?} prose moves the face by {shift}");
        // The end of a line fades out instead of showing an edge.
        let step = row
            .windows(2)
            .map(|w| (w[0] - w[1]).abs())
            .max()
            .expect("samples");
        assert!(step <= 5, "{scheme:?} edge of {step}");
        // Separate lines blend, wherever the text has scrolled to.
        for scroll in [0., 6., 12., 18.] {
            let (width, tile) = face(scroll, 400.);
            let column: Vec<_> = tile.iter().skip(width / 2).step_by(width).collect();
            let ripple =
                **column.iter().max().expect("samples") - **column.iter().min().expect("samples");
            assert!(ripple <= 3, "{scheme:?} ripple of {ripple}");
        }
    }
}

#[test]
fn long_paragraphs_and_mixed_scripts_keep_every_surface_filtered() {
    // An unwrapped paragraph far wider than the window.
    let long = |glyphs: usize| {
        let mut row = dense_row(0, 1);
        let line = &row.runs[0].glyphs;
        let mut all = gpui::ShapedGlyphs::default();
        for i in 0..glyphs {
            let mut glyph = line[i % line.len()].clone();
            glyph.position.x = gpui::px(i as f32 * 8.);
            all.push(glyph);
        }
        row.runs[0].glyphs = all;
        row
    };
    for row in [long(4000), long(15_000), dense_row(0, 25)] {
        for files in [
            None,
            Some(rect(14., 66., 420., 864.)),
            Some(rect(14., 66., 1484., 864.)),
        ] {
            let view = rect(0., 0., 1512., 944.).map(gpui::px);
            let mut surfaces = vec![
                (rect(100., 12., 40., 40.), true),
                (rect(576., 12., 355., 40.), true),
                (rect(700., 890., 74., 40.), true),
            ];
            surfaces.extend(files.map(|area| (area, true)));
            let mut blur = Blur::new(Arc::new(Blocks::default()));
            for _ in 0..2 {
                // Every other row is blank, like the space between paragraphs.
                let source = (0..20).map(|i| Primitive::Line {
                    origin: point(gpui::px(100.), gpui::px(i as f32 * 48.)),
                    height: gpui::px(24.),
                    layout: &row,
                    ink: BLACK,
                });
                check_group(&mut blur, view, &surfaces, source);
            }
        }
    }
}

#[test]
fn sparse_storage_and_both_filter_axes_ignore_empty_gaps_and_overlap() {
    let a = rect(16., 16., 80., 40.);
    let b = rect(7016., 7016., 80., 40.);
    let view = rect(0., 0., 8000., 8000.);
    let single = Grid::new(a, view, 0, 24.).expect("single");
    let mut grid = Grid::union(&[a, b, a], view, 0, 24.).expect("sparse");
    assert_eq!(grid.input.len, 2 * single.input.len);
    assert_eq!(grid.cost(rect(500., 500., 6000., 6000.)), 0);
    let pad = (grid.weights.len() / 2) as i32;
    assert_eq!(
        Plane::new(&grid.tiles, 0, pad).len,
        2 * Plane::new(&single.tiles, 0, pad).len
    );
    grid.rect(view, BLACK).expect("sparse paint");
    let filtered = grid.filter();
    assert_eq!(filtered.plane.len, 2 * Plane::new(&single.tiles, 0, 0).len);
    assert_eq!(filtered.active, [true, true, true]);
}

#[test]
fn fractional_overlapping_faces_match_independent_window_aligned_samples() {
    let view = rect(-100., -100., 600., 500.);
    let areas = [
        rect(-23.25, 8., 200., 47.),
        rect(50., 23.75, 89., 92.),
        rect(34., -10., 160., 80.),
    ];
    let filter = |areas: &[Bounds<f32>]| {
        let mut grid = Grid::union(areas, view, 0xffffff, 24.).expect("grid");
        grid.rect(rect(38., 12., 32., 80.), BLACK).expect("ink");
        grid.rect(
            rect(10., -23., 64., 77.),
            Color {
                rgb: 0x00ff00,
                alpha: 0.6,
            },
        )
        .expect("selection");
        grid.filter()
    };
    let pixels = |filtered: &Filtered, index| {
        let Output::Image { bgra, .. } = filtered.face(
            index,
            CLEAR,
            Backdrop {
                blur: 24.,
                saturation: 1.3,
            },
            Limits {
                low: [0; 3],
                high: [255; 3],
                gain: 1.,
            },
        ) else {
            panic!("ink")
        };
        bgra
    };
    let shared = filter(&areas);
    for (i, area) in areas.into_iter().enumerate() {
        assert!(pixels(&shared, i) == pixels(&filter(&[area]), 0));
    }
}

#[test]
fn remembered_cells_match_admission_at_the_selected_fractional_step() {
    let viewport = rect(0., 0., 1800., 300.);
    let face = rect(100.25, 100.5, 1300., 24.);
    let grid = Grid::new(face, viewport, 0xffffff, 6.5).expect("coarser grid");
    assert_eq!(grid.step, 6.5 / 2.5);
    let mut sampling = Sampling::default();
    sampling.include(&grid.filter());
    let grid = Grid::new(face, viewport, 0xffffff, 6.5).expect("same grid");
    for edge in [grid.clips[0].left(), grid.clips[0].right()] {
        for offset in [-1., -0.5, -0.001, 0., 0.001, 0.5] {
            let mark = rect(edge + offset, 110., 0.5, 10.);
            assert_eq!(sampling.overlaps(mark), grid.cost(mark) > 0);
        }
    }
}
