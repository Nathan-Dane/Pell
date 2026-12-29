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
