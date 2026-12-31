use super::super::{Batch, Blur, Cache};
use super::*;
use crate::surfaces::blur::tests::{Blocks, dense_row};
use gpui::{point, px, size};
use std::sync::atomic::Ordering;

const INK: Color = Color { rgb: 0, alpha: 1. };

fn area(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

fn request(bounds: Bounds<Pixels>) -> Request {
    Request {
        bounds,
        missing: MissingPolicy::Reject,
        scale: 2.,
        paper: 0xffffff,
        fill: Color {
            rgb: 0xf4f8ff,
            alpha: 0.7,
        },
        backdrop: Backdrop {
            blur: 20.,
            saturation: 1.2,
        },
        limits: Limits {
            low: [0; 3],
            high: [255; 3],
            gain: 1.,
        },
    }
}

/// Files, tabs and a sheet, in paint order. Text runs under all three.
fn surfaces() -> Vec<Request> {
    vec![
        request(area(96., 8., 40., 40.)),
        request(area(200., 8., 400., 40.)),
        request(area(8., 52., 300., 500.)),
    ]
}

#[derive(Clone)]
struct Page {
    clip: Bounds<Pixels>,
    scale: f32,
    rows: Vec<Arc<LineLayout>>,
    origin: Point<Pixels>,
    height: f32,
    ink: Color,
    selection: Option<(Bounds<Pixels>, Color)>,
}

impl Page {
    fn new() -> Self {
        Self {
            clip: area(0., 0., 800., 600.),
            scale: 2.,
            rows: (0..25).map(|seed| Arc::new(dense_row(seed, 1))).collect(),
            origin: point(px(20.), px(0.)),
            height: 24.,
            ink: INK,
            selection: None,
        }
    }

    fn source(&self) -> Source {
        let mut source = Source::new(self.clip, self.scale);
        if let Some((bounds, color)) = self.selection {
            source.rect(bounds, color.rgb, color.alpha);
        }
        for (i, row) in self.rows.iter().enumerate() {
            let origin = self.origin + point(px(0.), px(i as f32 * self.height));
            source.push(|| Ink::Line(origin, px(self.height), row.clone(), self.ink));
        }
        source
    }
}

struct Window {
    text: Arc<Blocks>,
    cache: Cache,
}

/// Comparable faces, and how many font runs the filter considered for them.
type Frame = (Vec<Option<Vec<u8>>>, usize);

impl Window {
    fn new() -> Self {
        let text = Arc::<Blocks>::default();
        Self {
            cache: Cache {
                blur: Blur::new(text.clone()),
                images: Images::default(),
                reuse: Default::default(),
            },
            text,
        }
    }

    fn frame(&mut self, page: &Page, requests: &[Request]) -> Frame {
        self.paint(&[(&page.source(), requests)])
    }

    fn paint(&mut self, batches: &[(&Source, &[Request])]) -> Frame {
        let before = self.text.runs.load(Ordering::Relaxed);
        self.cache.blur.begin_frame();
        self.cache.images.used = 0;
        let mut faces = Vec::new();
        for (stack, &(source, requests)) in batches.iter().enumerate() {
            let mut batch = Batch::new(stack);
            let indices: Vec<_> = requests.iter().map(|r| batch.register(Some(*r))).collect();
            faces.extend(indices.into_iter().map(|index| {
                match batch.face(&mut self.cache, source, index?) {
                    Face::Opaque => None,
                    Face::Clear => Some(Vec::new()),
                    Face::Image { image, .. } => image.as_bytes(0).map(<[u8]>::to_vec),
                }
            }));
            batch.close(&mut self.cache);
        }
        self.cache.images.tiles.truncate(self.cache.images.used);
        (faces, self.text.runs.load(Ordering::Relaxed) - before)
    }
}

/// The same frames in two windows, one of which never reuses anything.
struct Pair(Window, Window);

impl Pair {
    fn new() -> Self {
        Self(Window::new(), Window::new())
    }

    /// Check equal faces and return them with the work that reuse still did.
    fn frame(&mut self, page: &Page, requests: &[Request]) -> Frame {
        self.paint(&[(&page.source(), requests)])
    }

    fn paint(&mut self, batches: &[(&Source, &[Request])]) -> Frame {
        let live = self.0.paint(batches);
        self.1.cache.reuse = Default::default();
        let (faces, _) = self.1.paint(batches);
        assert!(live.0 == faces, "reuse changed a face");
        self.0.cache.blur.assert_same_admission(&self.1.cache.blur);
        assert_eq!(self.0.cache.images.used, self.1.cache.images.used);
        assert_eq!(
            self.0.cache.images.tiles.len(),
            self.1.cache.images.tiles.len()
        );
        live
    }
}

#[test]
fn an_unchanged_frame_repeats_every_tile_without_filtering() {
    let page = Page::new();
    let mut pair = Pair::new();
    let (first, work) = pair.frame(&page, &surfaces());
    assert!(work > 0 && first.iter().all(|face| face.is_some()));
    let tiles = pair.0.cache.images.tiles.clone();
    for _ in 0..3 {
        // Each frame records its own source, as the editor does.
        let (again, work) = pair.frame(&page, &surfaces());
        assert_eq!(work, 0);
        assert!(again == first);
        let same = tiles.iter().zip(&pair.0.cache.images.tiles);
        assert!(same.into_iter().all(|(a, b)| Arc::ptr_eq(a, b)));
    }
}

#[test]
fn every_change_to_the_source_filters_again() {
    let page = Page::new();
    type Edit = (&'static str, fn(&mut Page));
    let edits: [Edit; 11] = [
        ("scroll down", |p| p.origin.y -= px(1.)),
        ("scroll a fraction", |p| p.origin.y -= px(0.25)),
        ("scroll sideways", |p| p.origin.x -= px(3.)),
        ("edit a row", |p| p.rows[3] = Arc::new(dense_row(31, 1))),
        ("reshape a row", |p| p.rows[3] = Arc::new(dense_row(3, 1))),
        ("swap rows", |p| p.rows.swap(0, 1)),
        ("remove a row", |p| drop(p.rows.pop())),
        ("line height", |p| p.height = 26.),
        ("ink", |p| p.ink.rgb = 0x303030),
        ("select", |p| {
            p.selection = Some((area(20., 60., 90., 24.), INK));
        }),
        ("viewport", |p| {
            p.clip = area(0., 0., 800., 500.);
        }),
    ];
    for (name, edit) in edits {
        let mut pair = Pair::new();
        pair.frame(&page, &surfaces());
        let mut next = page.clone();
        edit(&mut next);
        assert!(pair.frame(&next, &surfaces()).1 > 0, "{name}");
        assert_eq!(pair.frame(&next, &surfaces()).1, 0, "{name}");
        // Going back must not find the first frame either.
        assert!(pair.frame(&page, &surfaces()).1 > 0, "{name}");
    }

    let mut selected = page.clone();
    selected.selection = Some((area(20., 60., 90., 24.), INK));
    for (bounds, color) in [
        (area(20., 60., 98., 24.), INK),
        (area(20., 60., 90., 24.), Color { rgb: 0x88, ..INK }),
        (area(20., 60., 90., 24.), Color { alpha: 0.5, ..INK }),
    ] {
        let mut pair = Pair::new();
        pair.frame(&selected, &surfaces());
        let mut next = selected.clone();
        next.selection = Some((bounds, color));
        assert!(pair.frame(&next, &surfaces()).1 > 0);
    }
}

#[test]
fn every_change_to_a_surface_filters_again() {
    let page = Page::new();
    type Edit = (&'static str, fn(&mut Request));
    let edits: [Edit; 10] = [
        ("coverage", |r| r.missing = MissingPolicy::Settings),
        ("place", |r| r.bounds.origin.x += px(1.)),
        ("size", |r| r.bounds.size.height -= px(1.)),
        ("paper", |r| r.paper = 0x28282c),
        ("tint", |r| r.fill.rgb = 0x202838),
        ("opacity", |r| r.fill.alpha = 0.8),
        ("radius", |r| r.backdrop.blur = 16.8),
        ("saturation", |r| r.backdrop.saturation = 1.),
        ("limits", |r| r.limits.low = [195; 3]),
        ("easing", |r| r.limits.gain = 1.5),
    ];
    for (name, edit) in edits {
        for i in 0..3 {
            let mut pair = Pair::new();
            pair.frame(&page, &surfaces());
            let mut next = surfaces();
            edit(&mut next[i]);
            assert!(pair.frame(&page, &next).1 > 0, "{name} {i}");
            assert_eq!(pair.frame(&page, &next).1, 0, "{name} {i}");
        }
    }
    // Display scale reaches both the source and the surfaces.
    let mut pair = Pair::new();
    pair.frame(&page, &surfaces());
    let mut next = page.clone();
    next.scale = 1.;
    let requests: Vec<_> = surfaces()
        .into_iter()
        .map(|r| Request { scale: 1., ..r })
        .collect();
    assert!(pair.frame(&next, &requests).1 > 0);
}

#[test]
fn surfaces_can_come_go_and_change_order() {
    let page = Page::new();
    let all = surfaces();
    let mut pair = Pair::new();
    pair.frame(&page, &all);
    pair.frame(&page, &all[..2]);
    assert_eq!(
        pair.0.cache.reuse[0].faces.len(),
        2,
        "a closed sheet keeps no face"
    );
    assert!(pair.frame(&page, &all).1 > 0);
    pair.frame(&page, &[all[2], all[0], all[1]]);
    pair.frame(&page, &[]);
    assert!(pair.0.cache.reuse[0].faces.is_empty());
    assert!(pair.frame(&page, &all).1 > 0);
}

#[test]
fn reused_faces_still_count_towards_the_work_of_a_frame() {
    let page = Page::new();
    // Distinct paper colors need separate filters and share a frame budget.
    let sheets: Vec<_> = (0..4)
        .map(|i| Request {
            paper: 0xffffff - i,
            ..request(area(8. + i as f32, 52., 1900., 1020.))
        })
        .collect();
    let mut pair = Pair::new();
    let (faces, _) = pair.frame(&page, &sheets);
    let fit = faces.iter().take_while(|face| face.is_some()).count();
    assert!((1..4).contains(&fit), "{fit}");
    pair.frame(&page, &sheets[..fit]);
    assert_eq!(pair.frame(&page, &sheets[..fit]).1, 0);
    for _ in 0..3 {
        let (faces, work) = pair.frame(&page, &sheets[..=fit]);
        assert!(faces[fit - 1].is_some() && faces[fit].is_none());
        // An opaque face is tried again, together with its neighbors.
        assert!(work > 0);
        assert!(pair.0.cache.reuse[0].source.is_none());
    }
    pair.frame(&page, &sheets[..fit]);
    assert_eq!(pair.frame(&page, &sheets[..fit]).1, 0);

    // A ninth surface is opaque even after eight repeated ones.
    let mut islands: Vec<_> = (0..8)
        .map(|i| request(area(100. + i as f32 * 60., 8., 40., 40.)))
        .collect();
    let mut pair = Pair::new();
    pair.frame(&page, &islands);
    assert_eq!(pair.frame(&page, &islands).1, 0);
    islands.push(request(area(700., 8., 40., 40.)));
    let (faces, work) = pair.frame(&page, &islands);
    assert!(faces[..8].iter().all(Option::is_some));
    assert!(faces[8].is_none());
    assert!(work > 0 && pair.0.cache.reuse[0].is_empty());
}

#[test]
fn retains_no_shaped_text_and_never_matches_a_later_row() {
    let page = Page::new();
    let mut window = Window::new();
    window.frame(&page, &surfaces());
    let row = Arc::downgrade(&page.rows[0]);
    drop(page);
    assert!(row.upgrade().is_none(), "the text is gone");
    // Fresh rows cannot take the address of a remembered one.
    let (_, work) = window.frame(&Page::new(), &surfaces());
    assert!(work > 0);
}

fn glass() -> [Request; 2] {
    [96., 400.].map(|x| {
        let mut face = request(area(x, 96., 80., 40.));
        face.scale = 1.3;
        face.fill.alpha = 0.;
        face.backdrop.blur = 24.;
        face
    })
}

fn background() -> Source {
    let mut source = Source::new(area(0., 0., 800., 600.), 1.3);
    source.rect(source.clip, 0xe0e0e0, 1.);
    source
}

impl Pair {
    fn glass(&mut self, source: &Source, passes: usize) -> Vec<Option<Vec<u8>>> {
        let (faces, _) = self.paint(&[(source, &glass())]);
        assert_eq!(self.0.cache.blur.passes, passes);
        assert_eq!(self.1.cache.blur.passes, 1);
        faces
    }
}

#[test]
fn distant_line_motion_and_fading_reuse_both_filter_groups() {
    let mut pair = Pair::new();
    let mut requests = glass();
    requests[1].backdrop.blur = 19.5;
    let row = Arc::new(dense_row(0, 1));
    let mut frame = |x, alpha, passes, runs| {
        let mut source = background();
        source.line_color(
            point(px(x), px(100.)),
            px(24.),
            &row,
            Color { alpha, ..INK },
        );
        let (faces, work) = pair.paint(&[(&source, &requests)]);
        assert_eq!(pair.0.cache.blur.passes, passes);
        assert_eq!(pair.1.cache.blur.passes, 2);
        assert_eq!(work, runs);
        faces
    };
    let blank = frame(720., 1., 2, 2);
    assert!(frame(719.75, 0.6, 0, 2) == blank);
    assert!(frame(719.75, 0.3, 0, 0) == blank);
    assert!(frame(720., 0., 0, 2) == blank);
}

#[test]
fn incomplete_source_cannot_borrow_or_seed_a_line_hit() {
    let mut pair = Pair::new();
    let mut source = background();
    let row = Arc::new(dense_row(0, 1));
    source.line(point(px(900.), px(100.)), px(24.), &row, 0);
    pair.glass(&source, 1);
    source.complete = false;
    pair.glass(&source, 1);
    assert!(pair.0.cache.reuse[0].is_empty());
    source.complete = true;
    pair.glass(&source, 1);
    pair.glass(&source, 0);
}

#[test]
fn trailing_overhang_enters_and_leaves_the_second_fractional_halo() {
    let mut pair = Pair::new();
    let mut requests = glass();
    requests[1].backdrop.blur = 19.5;
    let mut row = dense_row(0, 1);
    // The last glyph paints before every other glyph and the line origin.
    let first = row.runs[0].glyphs[0].clone();
    let mut last = row.runs[0].glyphs[1].clone();
    last.position.x = px(-300.);
    row.runs[0].glyphs = gpui::ShapedGlyphs::from_vec(vec![first, last]);
    let row = Arc::new(row);
    let mut frame = |x, alpha, passes| {
        let mut source = background();
        source.line_color(
            point(px(x), px(100.)),
            px(24.),
            &row,
            Color { alpha, ..INK },
        );
        let (faces, _) = pair.paint(&[(&source, &requests)]);
        assert_eq!(pair.0.cache.blur.passes, passes);
        assert_eq!(pair.1.cache.blur.passes, 2);
        faces
    };
    let blank = frame(950., 1., 2);
    assert!(frame(940.25, 0.5, 0) == blank);
    frame(832.25, 1., 2);
    let visible = frame(720.25, 1., 2);
    assert_eq!(visible[0], blank[0]);
    assert_ne!(visible[1], blank[1]);
    assert_ne!(frame(720.25, 0.2, 2), visible);
    frame(832.25, 0.2, 2);
    assert!(frame(940.25, 0.2, 2) == blank);
    assert!(frame(950., 1., 0) == blank);
}

#[test]
fn raw_mask_and_clip_order_control_line_admission_inside_a_snapped_edge() {
    let mut pair = Pair::new();
    let row = Arc::new(dense_row(0, 1));
    let mask = |right| Clip::text(area(0., 0., right, 180.), 1.3);
    let narrow = mask(120.01);
    let wide = mask(120.7);
    assert_eq!(narrow.bounds, wide.bounds);
    let mut frame = |first, second, before: bool, x, passes| {
        let mut source = background();
        source.push(|| Ink::Clip(first));
        if !before {
            source.push(|| Ink::Clip(second));
        }
        source.line(point(px(x), px(100.)), px(24.), &row, 0);
        if before {
            source.push(|| Ink::Clip(second));
        }
        pair.glass(&source, passes)
    };
    let blank = frame(narrow, wide, true, 120.2, 1);
    assert!(frame(narrow, wide, true, 120.3, 0) == blank);
    frame(narrow, wide, false, 120.3, 1);
    frame(wide, narrow, true, 120.3, 1);
    assert!(frame(narrow, narrow, true, 120.3, 1) == blank);
}

#[test]
fn blinking_caret_crosses_both_padded_edges_of_the_gap() {
    let mut pair = Pair::new();
    let blank = pair.glass(&background(), 1);
    // Step eight with nine cells of padding leaves the gap [248, 328).
    let caret = |x, alpha| {
        let mut source = background();
        source.rounded(area(x, 100., 2., 24.), 1., Color { alpha, ..INK });
        source
    };
    for alpha in [1., 0.4, 0.] {
        assert!(pair.glass(&caret(250., alpha), 0) == blank);
    }
    assert!(pair.glass(&background(), 0) == blank);
    for (x, index) in [(180., 0), (396., 1)] {
        let visible = pair.glass(&caret(x, 1.), 1);
        assert!(visible[index] != blank[index]);
        assert!(visible[1 - index] == blank[1 - index]);
        assert!(pair.glass(&caret(x, 0.2), 1) != visible);
        assert!(pair.glass(&caret(300., 0.2), 1) == blank);
        pair.glass(&caret(310., 1.), 0);
        pair.glass(&caret(x, 1.), 1);
        assert!(pair.glass(&caret(x, 0.), 1) == blank);
        assert!(pair.glass(&caret(x + 0.25, 0.), 1) == blank);
        assert!(pair.glass(&background(), 1) == blank);
    }
}

#[test]
fn selection_growth_focus_clip_and_order_preserve_sampled_paint() {
    let mut pair = Pair::new();
    let selection = |width, rgb, clip, reverse| {
        let mut source = background();
        source.begin_clip(source.clip, clip);
        let bounds = area(255., 96., width, 40.);
        source.rect(bounds, rgb, 1.);
        source.rect(area(400., 96., 20., 40.), 0xff0000, 0.7);
        if reverse {
            let end = source.ink.len();
            source.ink.swap(end - 2, end - 1);
        }
        source
    };
    let full = background().clip;
    for (width, passes) in [(12., 1), (64., 0), (200., 1), (64., 1), (12., 0)] {
        pair.glass(&selection(width, 0, full, false), passes);
    }
    let focused = pair.glass(&selection(200., 0, full, false), 1);
    let inactive = pair.glass(&selection(200., 0xeeeeee, full, false), 1);
    assert!(focused != inactive);
    let reordered = pair.glass(&selection(200., 0xeeeeee, full, true), 1);
    assert!(inactive != reordered);
    let left = area(0., 0., 380., 600.);
    assert!(pair.glass(&selection(200., 0xeeeeee, left, true), 1) != reordered);
}

#[test]
fn device_fringe_and_missing_ink_break_reuse_at_fractional_scale() {
    use crate::surfaces::Layer;
    let mut pair = Pair::new();
    let raw = area(248.1, 100., 10., 20.);
    let mut source = background();
    pair.glass(&source, 1);
    source.rect(raw, 0, 1.);
    pair.glass(&source, 0);
    let covered = Layer::cover(raw, source.scale);
    source.rect(covered, 0, 1.);
    pair.glass(&source, 1);
    pair.glass(&source, 0);
    source.missing(covered);
    assert!(pair.glass(&source, 1)[0].is_none());
    assert!(pair.0.cache.reuse[0].is_empty());
    pair.glass(&background(), 1);
}

#[test]
fn deferred_stack_uses_its_own_sampling_and_appended_ink() {
    let mut pair = Pair::new();
    let requests = glass();
    let mut frame = |x, alpha, passes| {
        let document = || {
            let mut source = background();
            source.rounded(area(x, 100., 2., 24.), 1., INK);
            source
        };
        let mut overlay = document();
        overlay.begin_clip(overlay.clip, overlay.clip);
        overlay.rect(overlay.clip, 0x333333, alpha);
        let (faces, _) = pair.paint(&[(&document(), &requests[..1]), (&overlay, &requests[1..])]);
        assert_eq!(pair.0.cache.blur.passes, passes);
        assert_eq!(pair.1.cache.blur.passes, 2);
        faces
    };
    let initial = frame(300., 0.1, 2);
    assert!(frame(310., 0.1, 0) == initial);
    let popup = frame(420., 0.1, 1);
    assert!(popup[0] == initial[0] && popup[1] != initial[1]);
    let dimmed = frame(420., 0.6, 1);
    assert!(dimmed[0] == popup[0] && dimmed[1] != popup[1]);
    frame(120., 0.6, 2);
    frame(130., 0.6, 1);
}

#[test]
fn an_invalid_panel_image_in_the_gap_still_rejects_the_group() {
    let mut pair = Pair::new();
    let mut source = background();
    pair.glass(&source, 1);
    // No guard texels. Validation precedes raster coverage.
    let frame = image::Frame::new(image::RgbaImage::new(1, 1));
    let image = Arc::new(RenderImage::new([frame]));
    let weak = Arc::downgrade(&image);
    source.push(|| Ink::Panel(area(280., 100., 2., 24.), 1., INK, Some(image)));
    let (faces, _) = pair.paint(&[(&source, &glass())]);
    assert!(faces.iter().all(Option::is_none));
    assert_eq!(pair.0.cache.blur.passes, 0);
    assert_eq!(pair.1.cache.blur.passes, 0);
    assert!(pair.0.cache.reuse[0].is_empty());
    drop(source);
    assert!(weak.upgrade().is_none());
    pair.glass(&background(), 1);
}

fn stacked_sources(caret: bool) -> [Source; 3] {
    std::array::from_fn(|depth| {
        let mut source = background();
        let gap = area(300., 100., 2., 24.);
        for _ in 0..337 {
            source.rect(gap, 0, 1.);
        }
        if caret {
            source.rounded(gap, 1., INK);
        }
        for _ in 0..depth {
            source.begin_clip(source.clip, source.clip);
            source.rect(source.clip, 0x333333, 0.1);
        }
        source
    })
}

#[test]
fn gap_caret_can_exhaust_the_shared_primitive_budget_on_the_last_hit() {
    let mut pair = Pair::new();
    let face = [glass()[0]];
    // Each overlay adds a clip and scrim. The first also installs the base clip.
    // 338 + 341 + 343 fits. With the caret, 339 + 342 + 344 exceeds 1024.
    for (caret, live, uncached) in [(false, 3, 3), (false, 0, 3), (true, 0, 2), (false, 1, 3)] {
        let [base, dialog, popup] = stacked_sources(caret);
        let (faces, _) = pair.paint(&[(&base, &face), (&dialog, &face), (&popup, &face)]);
        assert!(faces[..2].iter().all(Option::is_some));
        assert_eq!(faces[2].is_none(), caret);
        assert_eq!(pair.0.cache.reuse[2].is_empty(), caret);
        assert_eq!(pair.0.cache.blur.passes, live);
        assert_eq!(pair.1.cache.blur.passes, uncached);
    }
}

#[test]
fn mixed_hits_and_misses_charge_only_groups_that_visit_ink() {
    let mut pair = Pair::new();
    let [base, dialog, mut popup] = stacked_sources(false);
    let face = [glass()[0]];
    let mut first = [face[0]; 2];
    // This separate paper group never traverses the source.
    first[1].paper = 0;
    first[1].bounds.origin.x = px(1200.);
    let frames = [(0., 0, 3, 3), (0., 0, 0, 3), (0.2, 2, 1, 3), (0.4, 1, 1, 2)];
    for (alpha, extra, live, uncached) in frames {
        first[0].fill.alpha = alpha;
        for _ in 0..extra {
            popup.rect(area(300., 100., 2., 24.), 0, 1.);
        }
        // After the full hit, only the base tint changes. The unchanged
        // dialog still counts, leaving exactly 345 slots for the popup.
        let (faces, _) = pair.paint(&[(&base, &first), (&dialog, &face), (&popup, &face)]);
        assert_eq!(faces[1], Some(Vec::new()));
        assert_eq!(faces[3].is_none(), uncached == 2);
        assert_eq!(pair.0.cache.blur.passes, live);
        assert_eq!(pair.1.cache.blur.passes, uncached);
    }
}

#[test]
fn reused_base_leaves_the_same_paint_cells_for_dialog_selection() {
    let mut pair = Pair::new();
    let requests = glass();
    let prefix = |selected| {
        let mut source = background();
        for _ in 1..74 {
            source.rect(source.clip, 0xe0e0e0, 1.);
        }
        if selected {
            source.rect(requests[1].bounds, 0, 1.);
        }
        source
    };
    // Two 28 by 23 padded grids charge 149 full fills including the scrim.
    // The selection misses the base and adds 50 cells to the dialog's 95,956
    // cumulative cost, just over the frame limit.
    for (selected, live, uncached) in [(false, 2, 2), (false, 0, 2), (true, 0, 1), (false, 1, 2)] {
        let base = prefix(selected);
        let mut dialog = prefix(selected);
        dialog.begin_clip(dialog.clip, dialog.clip);
        dialog.rect(dialog.clip, 0x333333, 0.1);
        let (faces, _) = pair.paint(&[(&base, &requests[..1]), (&dialog, &requests[1..])]);
        assert!(faces[0].is_some());
        assert_eq!(faces[1].is_none(), selected);
        assert_eq!(pair.0.cache.reuse[1].is_empty(), selected);
        assert_eq!(pair.0.cache.blur.passes, live);
        assert_eq!(pair.1.cache.blur.passes, uncached);
    }
}

#[test]
fn filter_limit_applies_before_and_after_a_stack_hit() {
    let mut pair = Pair::new();
    let base = background();
    let mut dialog = background();
    dialog.begin_clip(dialog.clip, dialog.clip);
    dialog.rect(dialog.clip, 0x333333, 0.1);
    let small = [glass()[0]];
    let mut large = small;
    // One large grid consumes just over half the filter allowance.
    large[0].bounds = area(96., 96., 1500., 1400.);
    for (first, second, live, uncached) in [
        (&small, &large, 2, 2),
        (&large, &large, 1, 1),
        (&large, &small, 1, 2),
        (&large, &large, 0, 1),
    ] {
        let (faces, _) = pair.paint(&[(&base, first), (&dialog, second)]);
        assert!(faces[0].is_some());
        assert_eq!(faces[1].is_none(), uncached == 1);
        assert_eq!(pair.0.cache.blur.passes, live);
        assert_eq!(pair.1.cache.blur.passes, uncached);
    }
}

#[test]
fn added_distant_runs_can_force_a_later_stack_opaque() {
    let mut pair = Pair::new();
    let face = [glass()[0]];
    let visible = Arc::new(dense_row(0, 1));
    let distant = Arc::new(dense_row(1, 4095));
    let origin = point(px(100.), px(100.));
    let mut dialog = background();
    dialog.line(origin, px(24.), &visible, 0);
    for (added, live, uncached) in [(false, 2, 2), (true, 0, 1), (true, 0, 1), (false, 1, 2)] {
        let mut base = background();
        base.line(origin, px(24.), &visible, 0);
        if added {
            base.line(point(px(900.), px(100.)), px(24.), &distant, 0);
        }
        let (faces, _) = pair.paint(&[(&base, &face), (&dialog, &face)]);
        assert!(faces[0].is_some());
        assert_eq!(faces[1].is_none(), added);
        assert_eq!(pair.0.cache.blur.passes, live);
        assert_eq!(pair.1.cache.blur.passes, uncached);
    }
}

#[test]
fn moving_one_long_row_changes_the_shared_scan_allowance() {
    let mut pair = Pair::new();
    let face = [glass()[0]];
    let mut row = dense_row(0, 1);
    let glyph = row.runs[0].glyphs[0].clone();
    row.runs[0].glyphs = gpui::ShapedGlyphs::from_vec(vec![glyph; 8192]);
    let row = Arc::new(row);
    let rows = |count| {
        let mut source = background();
        for _ in 0..count {
            source.line(point(px(900.), px(100.)), px(24.), &row, 0);
        }
        source
    };
    // Exactly 512 such scans fit. The moving row always misses horizontally,
    // but only the far vertical position skips its scan as well.
    let dialog = rows(257);
    for (near, live, uncached) in [(false, 2, 2), (false, 0, 2), (true, 0, 1), (false, 1, 2)] {
        let mut base = rows(255);
        let y = if near { 100. } else { 1000. };
        base.line(point(px(900.), px(y)), px(24.), &row, 0);
        let (faces, runs) = pair.paint(&[(&base, &face), (&dialog, &face)]);
        assert!(faces[0].is_some());
        assert_eq!(faces[1].is_none(), near);
        assert_eq!(pair.0.cache.blur.passes, live);
        assert_eq!(pair.1.cache.blur.passes, uncached);
        if live == 0 && !near {
            assert_eq!(runs, 0);
        }
    }
}

#[test]
fn shared_run_limit_counts_reused_rows_without_visiting_them_again() {
    let mut pair = Pair::new();
    let mut face = glass()[0];
    face.scale = 2.;
    let row = Arc::new(dense_row(0, 2048));
    let extra = Arc::new(dense_row(1, 1));
    let origin = point(px(0.), px(100.));
    let prefix = || {
        let mut source = Source::new(area(0., 0., 800., 600.), face.scale);
        source.line(origin, px(24.), &row, 0);
        source
    };
    let base = prefix();
    let mut dialog = prefix();
    dialog.begin_clip(dialog.clip, dialog.clip);
    dialog.rect(dialog.clip, 0x333333, 0.1);
    let requests = [face];
    let mut frame = |dialog: &Source, passes, runs, rejected| {
        let (faces, work) = pair.paint(&[(&base, &requests), (dialog, &requests)]);
        assert!(faces[0].is_some());
        assert_eq!(faces[1].is_none(), rejected);
        assert_eq!(work, runs);
        assert_eq!(pair.0.cache.blur.passes, passes);
    };
    frame(&dialog, 2, 4096, false);
    frame(&dialog, 0, 0, false);
    dialog.line(origin, px(24.), &extra, 0);
    frame(&dialog, 0, 2048, true);
}
