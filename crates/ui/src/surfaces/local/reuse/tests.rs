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
        let source = page.source();
        let before = self.text.runs.load(Ordering::Relaxed);
        self.cache.blur.begin_frame();
        self.cache.images.used = 0;
        let mut batch = Batch::default();
        let indices: Vec<_> = requests.iter().map(|r| batch.register(Some(*r))).collect();
        let faces = indices
            .into_iter()
            .map(|index| match batch.face(&mut self.cache, &source, index?) {
                Face::Opaque => None,
                Face::Clear => Some(Vec::new()),
                Face::Image { image, .. } => image.as_bytes(0).map(<[u8]>::to_vec),
            })
            .collect();
        batch.close(&mut self.cache);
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
        let live = self.0.frame(page, requests);
        self.1.cache.reuse = Default::default();
        let (faces, _) = self.1.frame(page, requests);
        assert!(live.0 == faces, "reuse changed a face");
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
