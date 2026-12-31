use super::*;
use crate::surfaces::{
    blur::{Blur, Limits},
    local::Images,
};
use gpui::{Bounds, Pixels, point, px, size};
use pell_design::appearance::{Backdrop, Color};
use std::sync::Arc;

fn area(x: f32, y: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(80.), px(40.)))
}

fn request(x: f32, y: f32) -> Request {
    Request {
        bounds: area(x, y),
        missing: MissingPolicy::Reject,
        scale: 2.,
        paper: 0xffffff,
        fill: Color { rgb: 0, alpha: 0. },
        backdrop: Backdrop {
            blur: 24.,
            saturation: 1.3,
        },
        limits: Limits {
            low: [0; 3],
            high: [255; 3],
            gain: 1.,
        },
    }
}

fn cache() -> Cache {
    Cache {
        blur: Blur::new(Arc::new(gpui::NoopTextSystem)),
        images: Images::default(),
        reuse: Default::default(),
    }
}

fn source() -> Source {
    let mut source = Source::new(
        Bounds::new(point(px(0.), px(0.)), size(px(8000.), px(8000.))),
        2.,
    );
    source.rect(area(16., 16.), 0xff0000, 1.);
    source
}

#[test]
fn coincident_faces_share_one_pass_but_apply_their_own_limits_and_tint() {
    let mut cache = cache();
    let source = source();
    let first = request(16., 16.);
    let mut other = first;
    other.limits.low = [255; 3];
    other.fill = Color { rgb: 0, alpha: 0.5 };
    let faces = render(
        &mut cache,
        0,
        &source,
        &[first, other, request(7000., 7000.)],
    );
    assert_eq!(cache.blur.passes, 1);
    let [
        Face::Image { image: a, .. },
        Face::Image { image: b, .. },
        Face::Clear,
    ] = faces.as_slice()
    else {
        panic!("independent coverage")
    };
    assert_ne!(a.as_bytes(0), b.as_bytes(0));
    assert!(
        b.as_bytes(0)
            .expect("tile")
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [128, 128, 128, 255])
    );
}

#[test]
fn a_changed_suffix_recomputes_the_union_once_and_late_registration_cannot_extend_it() {
    let mut cache = cache();
    let source = source();
    let mut second = request(48., 32.);
    for expected in [1, 0, 1] {
        cache.blur.begin_frame();
        cache.images.used = 0;
        let mut batch = Batch::default();
        let first = batch.register(Some(request(16., 16.))).expect("first");
        let last = batch.register(Some(second)).expect("second");
        for index in [last, first] {
            assert!(matches!(
                batch.face(&mut cache, &source, index),
                Face::Image { .. }
            ));
        }
        assert_eq!(cache.blur.passes, expected);
        if expected == 0 {
            second.bounds.origin.x += px(0.25);
        }
        batch.close(&mut cache);
    }
    let mut batch = Batch::default();
    let first = batch.register(Some(second)).expect("first");
    batch.face(&mut cache, &source, first);
    assert!(batch.register(Some(second)).is_none());
    batch.close(&mut cache);
    assert!(cache.reuse[0].is_empty());
}

#[test]
fn invalid_inputs_and_incomplete_paints_cannot_vouch_for_reuse() {
    let source = source();
    let mut cache = cache();
    let good = request(16., 16.);
    for bad in [
        Request { scale: 1., ..good },
        Request {
            bounds: area(f32::NAN, 0.),
            ..good
        },
        Request {
            bounds: Bounds::new(point(px(0.), px(0.)), size(px(8192.), px(8192.))),
            ..good
        },
        Request {
            limits: Limits {
                gain: f32::NAN,
                ..good.limits
            },
            ..good
        },
    ] {
        cache.blur.begin_frame();
        assert!(matches!(
            render(&mut cache, 0, &source, &[bad])[0],
            Face::Opaque
        ));
        assert!(cache.reuse[0].is_empty());
    }
    let mut batch = Batch::default();
    let first = batch.register(Some(good)).expect("first");
    batch.register(Some(good)).expect("second");
    batch.face(&mut cache, &source, first);
    batch.close(&mut cache);
    assert!(cache.reuse[0].is_empty());
}

#[test]
fn distinct_kernels_share_the_frame_budget_and_saturation_needs_no_extra_pass() {
    let mut cache = cache();
    let source = source();
    let first = request(16., 16.);
    let mut second = first;
    second.backdrop.saturation = 0.;
    let mut third = first;
    third.backdrop.blur = 10.;
    let faces = render(&mut cache, 0, &source, &[first, third, second]);
    assert!(faces.iter().all(|face| matches!(face, Face::Image { .. })));
    assert_eq!(cache.blur.passes, 2);
}

#[test]
fn the_next_stack_samples_the_clipped_document_scrim_and_resolved_panel_in_order() {
    use super::super::Resolved;
    let mut cache = cache();
    let client = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    let inside = request(320., 240.);
    let outside = request(96., 240.);
    let clip = Bounds::from_corners(point(px(280.), px(0.)), client.bottom_right());
    let black = Color { rgb: 0, alpha: 1. };
    let bytes = |face: &Face| {
        let Face::Image { image, .. } = face else {
            panic!("missing filtered face")
        };
        image.as_bytes(0).expect("image").to_vec()
    };

    let mut source = Source::new(clip, 2.);
    source.rect(client, 0xff0000, 1.);
    let document = render(&mut cache, 0, &source, &[inside, outside]);
    assert!(matches!(document[1], Face::Clear));
    source.begin_clip(client, client);
    source.rect(client, 0, 0.3);
    let dialog = render(&mut cache, 1, &source, &[inside, outside]);
    assert_ne!(bytes(&dialog[0]), bytes(&document[0]));
    assert_ne!(bytes(&dialog[0]), bytes(&dialog[1]));
    let Face::Image { image, .. } = &dialog[0] else {
        panic!("dialog")
    };

    // The local tile, including its tint, is the next painter's input.
    // A clipped solid mark covers the left half of that layer only.
    let popup = |opacity: f32, mark: Bounds<Pixels>| {
        let mut source = Source::new(clip, 2.);
        source.rect(client, 0xff0000, 1.);
        source.begin_clip(client, client);
        source.rect(client, 0, 0.3);
        source.panel(
            client,
            opacity,
            Resolved {
                radius: 20.,
                color: black,
                image: Some(image.clone()),
            },
        );
        source.begin_clip(client, mark);
        source.rect(client, 0x0000ff, 1.);
        source
    };
    let left = Bounds::from_corners(client.origin, point(px(240.), px(600.)));
    let composite = popup(0.5, left);
    let faces = render(&mut cache, 2, &composite, &[inside, outside]);
    assert_eq!(cache.blur.passes, 3);
    assert_ne!(bytes(&faces[0]), bytes(&faces[1]));
    assert!(
        bytes(&faces[1])
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[0] > pixel[2])
    );

    cache.blur.begin_frame();
    cache.images.used = 0;
    let repeated = render(&mut cache, 2, &composite, &[inside, outside]);
    assert_eq!(cache.blur.passes, 0);
    assert_eq!(bytes(&faces[0]), bytes(&repeated[0]));
    let changed = render(&mut cache, 2, &popup(0., left), &[inside, outside]);
    assert_eq!(cache.blur.passes, 1);
    assert_eq!(bytes(&changed[0]), bytes(&dialog[0]));
    assert_ne!(bytes(&changed[0]), bytes(&faces[0]));
    let covered = render(&mut cache, 2, &popup(0., client), &[inside, outside]);
    assert_eq!(cache.blur.passes, 2);
    assert_eq!(bytes(&covered[0]), bytes(&covered[1]));
}

#[test]
fn settings_blank_paper_matches_ink_hidden_entirely_by_files() {
    use pell_design::appearance::{ColorScheme, Theme};
    let client = Bounds::new(point(px(0.), px(0.)), size(px(876.), px(700.)));
    let files = Bounds::new(point(px(8.), px(50.)), size(px(252.), px(642.)));
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let local = theme.settings_surface().expect("settings");
        let p = theme.palette();
        let mut settings = request(48., 115.);
        settings.bounds.size = size(px(780.), px(470.));
        settings.missing = MissingPolicy::Settings;
        settings.paper = p.paper;
        settings.fill = local.recipe.fill;
        settings.backdrop = local.recipe.backdrop.expect("blur");
        settings.limits = Limits {
            low: local.min_rgb,
            high: local.max_rgb,
            gain: local.ink_gain,
        };
        let mut cache = cache();
        let mut frame = |missing: Option<Bounds<Pixels>>, hidden: bool| {
            let mut source = Source::new(client, 2.);
            if let Some(bounds) = missing {
                source.missing(bounds);
            }
            if hidden {
                source.rect(files, p.ink, 1.);
            }
            cache.blur.begin_frame();
            cache.images.used = 0;
            render(&mut cache, 1, &source, &[settings]).remove(0)
        };
        assert!(matches!(frame(None, false), Face::Clear));
        assert!(matches!(frame(Some(client), false), Face::Opaque));
        let Face::Image { image: blank, .. } = frame(Some(files), false) else {
            panic!("missing guarded paper")
        };
        let Face::Image { image: hidden, .. } = frame(Some(files), true) else {
            panic!("missing filtered paper")
        };
        let pixels = blank.as_bytes(0).expect("blank tile");
        assert_eq!(
            pixels,
            hidden.as_bytes(0).expect("filtered tile"),
            "{scheme:?}"
        );
        assert_eq!(pixels[1], (settings.fill.rgb & 255) as u8);
        assert_eq!(pixels[pixels.len() - 3], (local.clear.rgb & 255) as u8);
    }
}

#[test]
fn settings_masks_files_and_its_kernel_but_keeps_distant_ink_at_both_widths() {
    use pell_design::placement::ModalPanel;
    for width in [740., 876.] {
        let fit = ModalPanel::fit(width, 700.);
        let client = Bounds::new(point(px(0.), px(0.)), size(px(width), px(700.)));
        let card = Bounds::new(
            point(px(fit.left), px(fit.top)),
            size(px(fit.width), px(fit.height)),
        );
        let files = Bounds::new(point(px(8.), px(50.)), size(px(252.), px(642.)));
        let mut settings = request(0., 0.);
        settings.bounds = card;
        settings.missing = MissingPolicy::Settings;
        settings.fill = Color {
            rgb: 0xfafafa,
            alpha: 0.74,
        };
        settings.limits.low = [192; 3];
        let mut cache = cache();
        let mut frame =
            |request: Request, missing: Option<Bounds<Pixels>>, hidden, distant, passes| {
                let mut source = Source::new(client, 2.);
                source.rect(client, 0, 0.10);
                source.rect(files, hidden, 1.);
                source.rect(area(512., 300.), distant, 1.);
                source.rect(client, 0, 0.30);
                if let Some(bounds) = missing {
                    source.missing(bounds);
                }
                cache.blur.begin_frame();
                cache.images.used = 0;
                let faces = render(&mut cache, 1, &source, &[request]);
                assert_eq!(cache.blur.passes, passes);
                match &faces[0] {
                    Face::Opaque => None,
                    Face::Clear => panic!("missing ink"),
                    Face::Image { image, .. } => Some(image.as_bytes(0).expect("pixels").to_vec()),
                }
            };
        let first = frame(settings, Some(files), 0, 0, 1).expect("partial blur");
        let repeated = frame(settings, Some(files), 0, 0, 0).expect("reuse");
        assert_eq!(first, repeated);
        let covered = frame(settings, Some(files), 0xffffff, 0, 1).expect("covered");
        assert_eq!(covered, first, "ink under Files escaped");
        let changed = frame(settings, Some(files), 0xffffff, 0xffffff, 1).expect("distant ink");
        assert_ne!(changed, first);
        let count = (fit.width / 8.).ceil() as usize;
        let row: Vec<_> = first
            .chunks_exact((count + 2) * 4)
            .nth(20)
            .expect("row")
            .as_chunks::<4>()
            .0
            .iter()
            .skip(1)
            .take(count)
            .map(|p| p[1])
            .collect();
        let guard = row.iter().take_while(|&&v| v == 250).count();
        assert!(fit.left + guard as f32 * fit.width / count as f32 >= 260. + 72. + 8.);
        let ramp = &row[guard - 1..=guard + 3];
        assert!(
            ramp.windows(2)
                .all(|pair| pair[0] > pair[1] && pair[0] - pair[1] <= 4)
        );
        let uncovered = frame(settings, None, 0xffffff, 0xffffff, 1).expect("no overlap");
        assert_ne!(uncovered, changed);
        let strict = Request {
            missing: MissingPolicy::Reject,
            ..settings
        };
        assert_eq!(frame(strict, None, 0xffffff, 0xffffff, 1), Some(uncovered));
        assert!(frame(strict, Some(files), 0, 0, 0).is_none());
        assert!(frame(settings, Some(client), 0, 0, 1).is_none());
    }
}

#[test]
fn unrecorded_foreground_rejects_the_intersecting_halo_even_after_a_cache_hit() {
    let mut cache = cache();
    let mut source = source();
    let requests = [request(16., 16.), request(704., 16.)];
    source.rect(requests[1].bounds, 0, 1.);
    for _ in 0..2 {
        let faces = render(&mut cache, 1, &source, &requests);
        assert!(faces.iter().all(|face| matches!(face, Face::Image { .. })));
    }
    assert_eq!(cache.blur.passes, 1);
    source.missing(area(106., 16.));
    let faces = render(&mut cache, 1, &source, &requests);
    assert!(matches!(
        faces.as_slice(),
        [Face::Opaque, Face::Image { .. }]
    ));
    assert!(cache.reuse[1].is_empty());
}

#[test]
fn pinned_and_fading_bands_share_a_pass_and_invalidate_on_scroll_or_opacity() {
    let mut cache = cache();
    let requests = [request(100., 100.), request(100., 156.)];
    let viewport = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    let paint = |split, alpha| {
        let mut source = Source::new(viewport, 2.);
        source.regions = Some(requests.iter().map(Request::reach).collect());
        let pinned = Bounds::from_corners(viewport.origin, point(px(split), px(600.)));
        let scrolling = Bounds::from_corners(point(px(split), px(0.)), viewport.bottom_right());
        source.capture(pinned, viewport, |s| s.rect(viewport, 0x0044ff, 1.));
        source.capture(scrolling, viewport, |s| s.rect(viewport, 0xff0000, alpha));
        source
    };
    for (split, alpha, passes) in [
        (140., 0.25, 1),
        (140., 0.25, 0),
        (144., 0.25, 1),
        (144., 0.75, 1),
    ] {
        cache.blur.begin_frame();
        cache.images.used = 0;
        let faces = render(&mut cache, 0, &paint(split, alpha), &requests);
        assert!(faces.iter().all(|face| matches!(face, Face::Image { .. })));
        assert_eq!(cache.blur.passes, passes);
    }
    let mut source = paint(144., 0.75);
    let halo = area(110., 265.);
    source.capture(viewport, halo, |s| s.missing(halo));
    let faces = render(&mut cache, 0, &source, &requests);
    assert!(matches!(
        faces.as_slice(),
        [Face::Image { .. }, Face::Opaque]
    ));
}

#[test]
fn device_coverage_precedes_culling_and_replay_but_paths_keep_the_raw_clip() {
    use crate::surfaces::Layer;
    let viewport = area(16., 16.);
    let raw = Bounds::from_corners(point(px(32.4), px(22.4)), point(px(48.1), px(44.1)));
    let covered = Layer::cover(raw, 2.);
    assert_eq!(
        covered,
        Bounds::from_corners(point(px(32.), px(22.)), point(px(48.5), px(44.5)))
    );
    assert_eq!(Layer::cover(covered, 2.), covered);
    for extent in [size(px(0.), px(1.)), size(px(1.), px(-0.1))] {
        assert!(Layer::cover(Bounds::new(raw.origin, extent), 2.).is_empty());
    }
    let mut cache = cache();
    let mut face = request(16., 16.);
    face.backdrop.blur = 2.;
    for x in [32., 48.25] {
        let fringe = Bounds::new(point(px(x), px(24.)), size(px(0.25), px(16.)));
        let mut source = Source::new(viewport, 2.);
        source.regions = Some(vec![fringe]);
        source.capture(raw, viewport, |_| panic!("path outside the sample"));
        source.capture(covered, viewport, |s| s.rect(viewport, 0, 1.));
        assert!(
            matches!(source.ink.as_slice(), [Ink::Clip(c), Ink::Rect(..)] if c.bounds == covered)
        );
        let faces = render(&mut cache, 0, &source, &[face]);
        assert!(matches!(faces[0], Face::Image { .. }));
    }
}

#[test]
fn only_sampled_device_fringes_reject_a_face_and_break_reuse() {
    use crate::surfaces::Layer;
    let mut first = request(96., 96.);
    first.scale = 1.3;
    let mut second = request(400., 96.);
    second.scale = first.scale;
    let requests = [first, second];
    let viewport = Bounds::new(point(px(0.), px(0.)), size(px(640.), px(320.)));
    let mut cache = cache();
    // At step 8 and nine padding cells the first tile reads x in [24, 248).
    // Both raw masks miss it. Only their outward device edges cross into it.
    for (left, right) in [(16., 23.95), (248.1, 260.)] {
        let raw = Bounds::from_corners(point(px(left), px(100.)), point(px(right), px(120.)));
        let covered = Layer::cover(raw, first.scale);
        let mut source = Source::new(viewport, first.scale);
        source.regions = Some(requests.iter().map(Request::reach).collect());
        source.capture(raw, viewport, |s| s.rect(viewport, 0, 1.));
        let faces = render(&mut cache, 0, &source, &requests);
        assert!(matches!(faces.as_slice(), [Face::Clear, Face::Clear]));

        source.capture(raw, viewport, |s| s.missing(viewport));
        source.capture(covered, viewport, |s| s.rect(viewport, 0, 1.));
        for passes in [1, 0] {
            cache.blur.begin_frame();
            cache.images.used = 0;
            let faces = render(&mut cache, 0, &source, &requests);
            assert!(matches!(
                faces.as_slice(),
                [Face::Image { .. }, Face::Clear]
            ));
            assert_eq!(cache.blur.passes, passes);
        }
        // Keep exactly the same ordered ink. Only the missing area changes.
        source.capture(covered, viewport, |s| s.missing(viewport));
        assert_eq!(source.missing, [raw, covered]);
        let faces = render(&mut cache, 0, &source, &requests);
        assert!(matches!(faces.as_slice(), [Face::Opaque, Face::Clear]));
        assert!(cache.reuse[0].is_empty());
    }
}

#[test]
fn glyph_admission_can_change_inside_one_device_clip() {
    use crate::surfaces::blur::tests::{Blocks, dense_row};
    use crate::surfaces::local::Clip;
    let mut cache = cache();
    cache.blur = Blur::new(Arc::new(Blocks::default()));
    let face = request(16., 16.);
    let row = Arc::new(dense_row(0, 1));
    // At 2x this rounds to variant zero for the unpadded Blocks raster.
    let origin = point(px(32.05), px(24.));
    // Both masks replay to 32.5, but only the second admits the first glyph.
    for (right, visible, passes) in [(32.01, false, 0), (32.4, true, 1), (32.4, true, 0)] {
        cache.blur.begin_frame();
        cache.images.used = 0;
        let mut source = Source::new(face.bounds, 2.);
        source.regions = Some(vec![face.reach()]);
        let raw = Bounds::from_corners(face.bounds.origin, point(px(right), px(56.)));
        let clip = Clip::text(raw, 2.);
        assert_eq!(clip.bounds.right(), px(32.5));
        source.capture(clip, clip.bounds, |s| s.line(origin, px(24.), &row, 0));
        let faces = render(&mut cache, 0, &source, &[face]);
        assert_eq!(matches!(faces[0], Face::Image { .. }), visible);
        assert_eq!(cache.blur.passes, passes);
    }
}

#[test]
fn offscreen_growth_cannot_skip_primitive_admission_across_groups() {
    let mut cache = cache();
    let mut source = source();
    let requests = [0xffffff, 0xeeeeee, 0xdddddd].map(|paper| Request {
        paper,
        ..request(16., 16.)
    });
    for _ in 0..340 {
        source.rect(area(700., 700.), 0, 1.);
    }
    for passes in [3, 0] {
        cache.blur.begin_frame();
        cache.images.used = 0;
        let faces = render(&mut cache, 0, &source, &requests);
        assert!(faces.iter().all(|face| matches!(face, Face::Image { .. })));
        assert_eq!(cache.blur.passes, passes);
    }
    source.rect(area(700., 700.), 0, 1.);
    cache.blur.begin_frame();
    cache.images.used = 0;
    let faces = render(&mut cache, 0, &source, &requests);
    assert!(matches!(faces[2], Face::Opaque));
    assert_eq!(cache.blur.passes, 2);
    assert!(cache.reuse[0].is_empty());
}
