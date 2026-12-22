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
    grid.finish(
        CLEAR,
        EFFECT,
        Limits {
            low: [0; 3],
            high: [255; 3],
            span: 0.,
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
        span: 0.,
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
        high: [43, 43, 49],
        span: 44.,
    };
    let paper = [22., 28., 39.];
    assert_eq!(limits.ease(paper, paper), paper);
    let mut last = limits.ease([-255.; 3], paper);
    assert!(last.iter().all(|v| *v >= 0.));
    for value in -254..=510 {
        let next = limits.ease([value as f32; 3], paper);
        for c in 0..3 {
            assert!(next[c] >= last[c] && next[c] <= limits.high[c] as f32);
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
                0xfafcfd, 0xf7f8fa, 0xf4f5f7, 0xf0f2f4, 0xeeeff1, 0xececed, 0xebebeb,
            ],
        ),
        (
            ColorScheme::Dark,
            SurfaceRole::Island,
            [
                0x2d3440, 0x2e3540, 0x2f3541, 0x303641, 0x313641, 0x313742, 0x313742,
            ],
        ),
        (
            ColorScheme::Light,
            SurfaceRole::SpaceSheet,
            [
                0xf5f8fc, 0xf2f5f9, 0xeff2f6, 0xecf0f4, 0xeaedf1, 0xe8ebee, 0xe7eaec,
            ],
        ),
        (
            ColorScheme::Dark,
            SurfaceRole::SpaceSheet,
            [
                0x282e39, 0x2a313b, 0x2c333d, 0x2e353f, 0x303641, 0x323842, 0x343943,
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
            grid.touched = true;
            let limits = Limits {
                low: local.min_rgb,
                high: local.max_rgb,
                span: local.ink_span,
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
        _: &gpui::RenderGlyphParams,
        bounds: Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        let area = bounds.size.width.0 * bounds.size.height.0;
        Ok((bounds.size, vec![90; area as usize]))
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

#[test]
fn a_full_sidebar_and_the_other_islands_share_one_frame_of_dense_text() {
    let limits = Limits {
        low: [0; 3],
        high: [255; 3],
        span: 0.,
    };
    for (width, height) in [(1920., 1080.), (1920., 1200.), (2560., 1440.)] {
        for runs in [1, 3] {
            let rows: Vec<_> = (0..(height / 24.) as usize + 1)
                .map(|seed| dense_row(seed, runs))
                .collect();
            let window = rect(0., 0., width, height).map(gpui::px);
            let view = crate::viewport::PaintArea::new(window, gpui::px(88.), gpui::px(48.), 2.);
            // The header paints Files, the tabs and the trailing island first.
            let surfaces = [
                (rect(96., 8., 40., 40.), 16.8),
                (rect(width / 2. - 400., 8., 800., 40.), 16.8),
                (rect(width - 90., 8., 80., 40.), 16.8),
                (rect(8., 52., width - 16., height - 60.), 20.),
            ];
            let mut blur = Blur::new(Arc::new(Blocks::default()));
            // The first frame rasterizes every mask and the second reuses them.
            for _ in 0..2 {
                blur.begin_frame();
                for (i, (area, sigma)) in surfaces.iter().enumerate() {
                    let ink = Color { rgb: 0, alpha: 1. };
                    let source = rows
                        .iter()
                        .enumerate()
                        .map(|(row, layout)| Primitive::Line {
                            origin: point(gpui::px(width / 2. - 400.), gpui::px(row as f32 * 24.)),
                            height: gpui::px(24.),
                            layout,
                            ink,
                        });
                    let effect = Backdrop {
                        blur: *sigma,
                        saturation: 1.,
                    };
                    let output = blur.render(
                        area.map(gpui::px),
                        view,
                        2.,
                        0xffffff,
                        CLEAR,
                        effect,
                        limits,
                        source,
                    );
                    assert!(
                        !matches!(output, Output::Opaque),
                        "surface {i} at {width} x {height} with {runs} runs"
                    );
                    if i % 2 == 1 {
                        assert!(matches!(output, Output::Image { .. }));
                    }
                }
            }
        }
    }
}

#[test]
fn rows_out_of_reach_cost_nothing_and_the_halo_is_kept() {
    let limits = Limits {
        low: [0; 3],
        high: [255; 3],
        span: 0.,
    };
    let view = crate::viewport::PaintArea::new(
        rect(0., 0., 900., 2000.).map(gpui::px),
        gpui::px(0.),
        gpui::px(0.),
        2.,
    );
    let area = rect(100., 1000., 300., 40.).map(gpui::px);
    let near = dense_row(1, 1);
    // Far more glyphs than one frame may visit, in a row that cannot matter.
    let far = {
        let mut row = dense_row(0, 1);
        row.runs = vec![row.runs[0].clone(); 400];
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
