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
        reuse: Reuse::default(),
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
    let faces = render(&mut cache, &source, &[first, other, request(7000., 7000.)]);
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
    assert!(cache.reuse.is_empty());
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
            render(&mut cache, &source, &[bad])[0],
            Face::Opaque
        ));
        assert!(cache.reuse.is_empty());
    }
    let mut batch = Batch::default();
    let first = batch.register(Some(good)).expect("first");
    batch.register(Some(good)).expect("second");
    batch.face(&mut cache, &source, first);
    batch.close(&mut cache);
    assert!(cache.reuse.is_empty());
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
    let faces = render(&mut cache, &source, &[first, third, second]);
    assert!(faces.iter().all(|face| matches!(face, Face::Image { .. })));
    assert_eq!(cache.blur.passes, 2);
}
