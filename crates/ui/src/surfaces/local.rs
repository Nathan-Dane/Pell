//! One window owns the raster cache. Every live editor paint gets a distinct
//! layer shared only with that render's shells. No source survives its closing canvas.
use super::{
    Palette,
    blur::{Blur, Limits, Output, Primitive},
    color, docked_face, layers, paint_glass, paint_outside, recipe,
};
use gpui::{
    App, BorderStyle, Bounds, Canvas, Corners, Div, LineLayout, ParentElement, Pixels, Point,
    RenderImage, Styled, Window, canvas, div, px, quad, transparent_black,
};
use pell_design::appearance::{Color, LocalSurface, SurfaceRecipe, SurfaceRole};
use std::{cell::RefCell, rc::Rc, sync::Arc};

mod batch;
mod reuse;
use batch::Batch;
use reuse::{Face, Request, Reuse};

#[derive(Default)]
pub(crate) struct Local {
    cache: Option<Rc<RefCell<Cache>>>,
    pub(crate) layer: Layer,
}

struct Cache {
    blur: Blur,
    images: Images,
    reuse: Reuse,
}

impl Local {
    pub(crate) fn reset(&mut self) {
        self.layer.close();
        self.layer = Layer::default();
    }

    pub(crate) fn finish(&self, root: Div) -> Div {
        if self.layer.0.is_none() {
            if let Some(cache) = &self.cache {
                let mut cache = cache.borrow_mut();
                cache.images = Images::default();
                cache.reuse = Reuse::default();
            }
            return root;
        }
        // Deferred hints still need this frame’s ink after ordinary root paint.
        let layer = self.layer.clone();
        root.child(
            gpui::deferred(
                canvas(|_, _, _| (), move |_, (), _, _| layer.close())
                    .absolute()
                    .inset_0(),
            )
            .priority(usize::MAX),
        )
    }

    pub(crate) fn enable(&mut self, materials: &pell_platform::WindowMaterials, cx: &App) {
        if !materials.capabilities().local_blur {
            self.cache = None;
            return;
        }
        if self.cache.is_none() {
            let Some(text) = materials.text_system(cx) else {
                return;
            };
            self.cache = Some(Rc::new(RefCell::new(Cache {
                blur: Blur::new(text),
                images: Images::default(),
                reuse: Reuse::default(),
            })));
        }
        self.layer = Layer(self.cache.as_ref().map(|cache| {
            Rc::new(Frame {
                cache: cache.clone(),
                source: RefCell::new(Coverage::Pending),
                batch: RefCell::default(),
            })
        }));
    }
}

#[derive(Default, Clone)]
pub(crate) struct Layer(Option<Rc<Frame>>);

struct Frame {
    cache: Rc<RefCell<Cache>>,
    source: RefCell<Coverage>,
    batch: RefCell<Batch>,
}

impl Frame {
    fn register(
        &self,
        bounds: Bounds<Pixels>,
        local: Option<LocalSurface>,
        p: Palette,
        scale: f32,
    ) -> Option<usize> {
        let request = local
            .and_then(|local| {
                Some(Request {
                    bounds,
                    scale,
                    paper: p.paper,
                    fill: local.recipe.fill,
                    backdrop: local.recipe.backdrop?,
                    limits: Limits {
                        low: local.min_rgb,
                        high: local.max_rgb,
                        gain: local.ink_gain,
                    },
                })
            })
            .filter(|_| scale == p.scale_factor);
        self.batch.borrow_mut().register(request)
    }

    fn face(&self, index: Option<usize>) -> Face {
        let mut batch = self.batch.borrow_mut();
        match (&*self.source.borrow(), index) {
            (Coverage::Complete(source), Some(index)) => {
                batch.face(&mut self.cache.borrow_mut(), source, index)
            }
            _ => Face::Opaque,
        }
    }
}

enum Coverage {
    Pending,
    Complete(Source),
    Closed,
}

impl Coverage {
    fn publish(&mut self, source: Source) {
        *self = if matches!(self, Self::Pending) && source.complete {
            Self::Complete(source)
        } else {
            Self::Closed
        };
    }
}

pub(crate) struct Source {
    clip: Bounds<Pixels>,
    scale: f32,
    complete: bool,
    ink: Vec<Ink>,
}

enum Ink {
    Rect(Bounds<Pixels>, Color),
    Line(Point<Pixels>, Pixels, Arc<LineLayout>, Color),
}

impl Ink {
    fn primitive(&self) -> Primitive<'_> {
        match self {
            Self::Rect(bounds, color) => Primitive::Rect(*bounds, *color),
            Self::Line(origin, height, layout, ink) => Primitive::Line {
                origin: *origin,
                height: *height,
                layout,
                ink: *ink,
            },
        }
    }
}

impl Source {
    fn new(clip: Bounds<Pixels>, scale: f32) -> Self {
        Self {
            clip,
            scale,
            complete: !clip.is_empty(),
            ink: Vec::new(),
        }
    }

    fn push(&mut self, ink: impl FnOnce() -> Ink) {
        if self.ink.len() >= 512 {
            self.complete = false;
        }
        if self.complete {
            self.ink.push(ink());
        }
    }

    pub(crate) fn rect(&mut self, bounds: Bounds<Pixels>, rgb: u32, alpha: f32) {
        self.push(|| Ink::Rect(bounds, Color { rgb, alpha }));
    }

    pub(crate) fn line(
        &mut self,
        origin: Point<Pixels>,
        height: Pixels,
        layout: &Arc<LineLayout>,
        rgb: u32,
    ) {
        self.push(|| Ink::Line(origin, height, layout.clone(), Color { rgb, alpha: 1. }));
    }
}

impl Layer {
    pub(crate) fn record(&self, clip: Bounds<Pixels>, scale: f32) -> Option<Source> {
        self.0.as_ref().map(|_| Source::new(clip, scale))
    }

    pub(crate) fn publish(&self, source: Source) {
        if let Some(frame) = &self.0 {
            let mut coverage = frame.source.borrow_mut();
            coverage.publish(source);
            let mut cache = frame.cache.borrow_mut();
            if matches!(*coverage, Coverage::Complete(_)) {
                cache.blur.begin_frame();
                cache.images.used = 0;
            } else {
                cache.reuse = Reuse::default();
            }
        }
    }

    fn close(&self) {
        if let Some(frame) = &self.0 {
            let mut coverage = frame.source.borrow_mut();
            if !matches!(*coverage, Coverage::Closed) {
                let mut cache = frame.cache.borrow_mut();
                if matches!(*coverage, Coverage::Complete(_)) {
                    frame.batch.borrow_mut().close(&mut cache);
                } else {
                    // Nothing was published, so nothing vouches for the last frame.
                    cache.reuse = Reuse::default();
                }
                *coverage = Coverage::Closed;
                let used = cache.images.used;
                cache.images.tiles.truncate(used);
            }
        }
    }

    pub(crate) fn detail(&self, p: Palette) -> u32 {
        if self.0.is_some() {
            p.theme.blurred_island_detail().rgb
        } else {
            p.quiet
        }
    }

    pub(crate) fn selected(&self, p: Palette) -> SurfaceRecipe {
        if self.0.is_some() {
            p.theme.blurred_surface(SurfaceRole::SelectedTab)
        } else {
            recipe(p, SurfaceRole::SelectedTab)
        }
    }

    pub(crate) fn island(&self, p: Palette) -> Div {
        let inset = recipe(p, SurfaceRole::Island).geometry.inset;
        self.shell(p)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(crate::BUTTON_GAP))
            .p(px(inset))
    }

    pub(crate) fn shell(&self, p: Palette) -> Div {
        match self.backdrop(p, SurfaceRole::Island, p.theme.shape.surface_radius) {
            Some(face) => div().rounded(px(p.theme.shape.surface_radius)).child(face),
            None => super::paint(div(), recipe(p, SurfaceRole::Island)),
        }
    }

    /// The face of a surface over the live editor, filling its parent. Mount it
    /// outside any clip of the surface's own content, which would cut off its
    /// shadow. Without a live layer, paint the opaque recipe instead.
    /// The radius applies to every face the filter can choose.
    pub(crate) fn backdrop(
        &self,
        p: Palette,
        role: SurfaceRole,
        radius: f32,
    ) -> Option<Canvas<Option<usize>>> {
        let frame = self.0.clone()?;
        let (opaque, local) = faces(p, role, radius);
        let prepaint = frame.clone();
        Some(
            canvas(
                move |bounds, window, _| prepaint.register(bounds, local, p, window.scale_factor()),
                move |bounds, index, window, _| {
                    let face = frame.face(index);
                    paint(opaque, local, bounds, face, window);
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    /// The image and shadow primitives are axis-aligned. Sample a shallow
    /// rotation in device-pixel steps, sharing one blur across all the strips.
    pub(crate) fn floating(&self, p: Palette, radius: f32, drop: f32) -> Canvas<Option<usize>> {
        let frame = self.0.clone();
        let (opaque, local) = faces(p, SurfaceRole::Island, radius);
        let prepaint = frame.clone();
        canvas(
            move |bounds, window, _| {
                prepaint
                    .as_ref()
                    .and_then(|frame| frame.register(bounds, local, p, window.scale_factor()))
            },
            move |bounds, index, window, _| {
                let scale = window.scale_factor();
                let face = frame
                    .as_ref()
                    .map_or(Face::Opaque, |frame| frame.face(index));
                let steps = (drop.abs() * scale).round() as usize;
                if steps == 0 {
                    paint(opaque, local, bounds, face, window);
                    return;
                }
                let clip = window.content_mask().bounds;
                let mut start = clip.left();
                for i in 0..=steps {
                    let mut strip = clip;
                    let end = if i == steps {
                        clip.right()
                    } else {
                        let x =
                            bounds.left() + bounds.size.width * ((i as f32 + 0.5) / steps as f32);
                        px((f32::from(x) * scale).round() / scale).clamp(start, clip.right())
                    };
                    strip.origin.x = start;
                    strip.size.width = end - start;
                    if end > start {
                        let mut shifted = bounds;
                        shifted.origin.y += px(drop.signum() * i as f32 / scale);
                        window.with_content_mask(
                            Some(gpui::ContentMask { bounds: strip }),
                            |window| {
                                paint(opaque, local, shifted, face.clone(), window);
                            },
                        );
                    }
                    start = end;
                }
            },
        )
        .absolute()
        .inset_0()
    }

    /// The face of a docked sidebar, mounted like [`Self::backdrop`]. It shows
    /// the window's own blur until text scrolls beneath it, then the filtered
    /// text. `covered` says whether text can be there when the filter cannot, and
    /// is asked while painting. None means that the ordinary recipe applies.
    pub(crate) fn dock(
        &self,
        p: Palette,
        capabilities: pell_platform::MaterialCapabilities,
        radius: f32,
        covered: impl Fn(&App) -> bool + 'static,
    ) -> Option<Canvas<Option<usize>>> {
        let glass = docked_face(p, capabilities, radius);
        let frame = self.0.clone();
        if glass.is_none() && frame.is_none() {
            return None;
        }
        let (opaque, local) = faces(p, SurfaceRole::Space, radius);
        let prepaint = frame.clone();
        Some(
            canvas(
                move |bounds, window, _| {
                    prepaint
                        .as_ref()
                        .and_then(|frame| frame.register(bounds, local, p, window.scale_factor()))
                },
                move |bounds, index, window, cx| {
                    let face = frame
                        .as_ref()
                        .map_or(Face::Opaque, |frame| frame.face(index));
                    match glass.filter(|_| shows_window(&face, || covered(cx))) {
                        Some(glass) => paint_glass(glass, bounds, window),
                        None => paint(opaque, local, bounds, face, window),
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

/// Whether a dock can show the window's own blur. Sharp text must never show
/// through it, so without a filtered face it needs to know that none is there.
fn shows_window(face: &Face, covered: impl FnOnce() -> bool) -> bool {
    match face {
        Face::Clear => true,
        Face::Opaque => !covered(),
        Face::Image { .. } => false,
    }
}

fn faces(p: Palette, role: SurfaceRole, radius: f32) -> (SurfaceRecipe, Option<LocalSurface>) {
    let mut opaque = recipe(p, role);
    opaque.geometry.radius = radius;
    let mut local = p.theme.local_surface(role);
    if let Some(local) = &mut local {
        local.recipe.geometry.radius = radius;
    }
    (opaque, local)
}

#[derive(Default)]
struct Images {
    tiles: Vec<Arc<RenderImage>>,
    used: usize,
}

// Metal samples across the edge of a stretched atlas tile. Surround the
// interior with a copy of its boundary, including the four corner texels.
fn guarded_pixels(width: u32, height: u32, bgra: &[u8]) -> Option<image::RgbaImage> {
    let stride = width as usize * 4;
    let mut pixels = Vec::with_capacity((stride + 8) * (height as usize + 2));
    let rows = bgra.chunks_exact(stride);
    for row in std::iter::once(&bgra[..stride])
        .chain(rows)
        .chain(std::iter::once(&bgra[bgra.len() - stride..]))
    {
        pixels.extend_from_slice(&row[..4]);
        pixels.extend_from_slice(row);
        pixels.extend_from_slice(&row[stride - 4..]);
    }
    image::RgbaImage::from_raw(width + 2, height + 2, pixels)
}

// GPUI crops by rounding the visible fraction of the full tile to texels,
// before device snapping. Keep the face and its rounded clip unchanged.
fn image_bounds(face: Bounds<Pixels>, width: u32, height: u32) -> Bounds<Pixels> {
    let sample = gpui::point(
        face.size.width / width as f32,
        face.size.height / height as f32,
    );
    Bounds::from_corners(face.origin - sample, face.bottom_right() + sample)
}

impl Images {
    // At most eight accepted tiles per paint. GPUI reaps atlas entries when
    // the last Arc drops and neither its current nor previous frame uses them.
    fn image(&mut self, width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
        if !(1..=510).contains(&width)
            || !(1..=510).contains(&height)
            || bgra.len() != width as usize * height as usize * 4
        {
            return None;
        }
        let matches = |image: &Arc<RenderImage>| {
            let stride = width as usize * 4;
            image.size(0).width.0 == width as i32 + 2
                && image.size(0).height.0 == height as i32 + 2
                && image.as_bytes(0).is_some_and(|bytes| {
                    bytes
                        .chunks_exact(stride + 8)
                        .skip(1)
                        .take(height as usize)
                        .map(|row| &row[4..4 + stride])
                        .eq(bgra.chunks_exact(stride))
                })
        };
        if let Some(image) = self.tiles[..self.used].iter().find(|image| matches(image)) {
            return Some(image.clone());
        }
        if self.used >= 8 {
            return None;
        }
        let slot = self.used;

        if let Some(index) = self.tiles[slot..].iter().position(matches) {
            self.tiles.swap(slot, slot + index);
        } else {
            let pixels = guarded_pixels(width, height, &bgra)?;
            let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
            if slot == self.tiles.len() {
                self.tiles.push(image);
            } else {
                self.tiles[slot] = image;
            }
        }
        self.used += 1;
        Some(self.tiles[slot].clone())
    }

    /// Carry a tile that this frame repeats, without comparing its pixels.
    fn keep(&mut self, image: &Arc<RenderImage>) {
        let at = self.tiles.iter().position(|tile| Arc::ptr_eq(tile, image));
        if let Some(at) = at.filter(|at| *at >= self.used) {
            self.tiles.swap(self.used, at);
            self.used += 1;
        }
    }
}

fn paint(
    opaque: SurfaceRecipe,
    local: Option<LocalSurface>,
    bounds: Bounds<Pixels>,
    output: Face,
    window: &mut Window,
) {
    let (face, image) = match (output, local) {
        (Face::Opaque, _) | (_, None) => (opaque, None),
        (Face::Clear, Some(local)) => (
            SurfaceRecipe {
                fill: local.clear,
                ..local.recipe
            },
            None,
        ),
        (
            Face::Image {
                width,
                height,
                image,
            },
            Some(local),
        ) => (
            local.recipe,
            Some((image, image_bounds(bounds, width, height))),
        ),
    };
    let corners = Corners::from(px(face.geometry.radius));
    let shadows = layers(face, face.backdrop.is_none());
    // Blank paper leaves an island translucent. A filtered image is opaque.
    if image.is_none() && face.fill.alpha < 1. {
        paint_outside(bounds, face.geometry.radius, &shadows, window);
    } else {
        window.paint_drop_shadows(bounds, corners, &shadows);
    }
    let fallback = if image.is_some() {
        opaque.fill
    } else {
        face.fill
    };
    let painted = image.is_some_and(|(image, full)| {
        window
            .paint_image(bounds, full, corners, image, 0, false)
            .is_ok()
    });
    if !painted {
        window.paint_quad(quad(
            bounds,
            corners,
            color(fallback),
            px(0.),
            transparent_black(),
            BorderStyle::default(),
        ));
    }
    window.paint_inset_shadows(bounds, corners, &shadows);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn source() -> Source {
        Source::new(
            Bounds::new(point(px(10.), px(12.)), size(px(100.), px(80.))),
            2.,
        )
    }

    #[test]
    fn every_face_keeps_the_radius_of_the_content_it_backs() {
        use pell_design::{appearance::ColorScheme, placement::browser::PANEL_RADIUS};
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let (opaque, local) = faces(p, SurfaceRole::SpaceSheet, PANEL_RADIUS);
            let local = local.expect("filtered sheet");
            assert_eq!(opaque.geometry.radius, PANEL_RADIUS);
            assert_eq!(local.recipe.geometry.radius, PANEL_RADIUS);
            // Only the radius differs from the shared recipes.
            let (island, filtered) = faces(p, SurfaceRole::Island, p.theme.shape.surface_radius);
            assert_eq!(island, recipe(p, SurfaceRole::Island));
            assert_eq!(filtered, p.theme.local_surface(SurfaceRole::Island));
        }
    }

    #[test]
    fn sharp_text_never_shows_through_a_dock() {
        let filtered = || Face::Image {
            width: 1,
            height: 1,
            image: Arc::new(RenderImage::new(Vec::<image::Frame>::new())),
        };
        for covered in [false, true] {
            // A complete frame with no ink in reach needs no other answer.
            assert!(shows_window(&Face::Clear, || panic!("asked")));
            assert!(!shows_window(&filtered(), || covered));
            assert_eq!(shows_window(&Face::Opaque, || covered), !covered);
        }
        let layer = Layer::default();
        let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
        let blurred = pell_platform::MaterialCapabilities {
            window_blur: true,
            local_blur: false,
        };
        assert!(layer.dock(p, blurred, 16., |_| false).is_some());
        assert!(layer.dock(p, Default::default(), 16., |_| false).is_none());
    }

    #[test]
    fn only_a_single_complete_publication_can_mean_blank_paper() {
        let mut coverage = Coverage::Pending;
        coverage.publish(source());
        assert!(matches!(&coverage, Coverage::Complete(source) if source.ink.is_empty()));
        coverage.publish(source());
        assert!(matches!(coverage, Coverage::Closed));
        coverage.publish(source());
        assert!(matches!(coverage, Coverage::Closed));

        let mut partial = source();
        for _ in 0..513 {
            partial.rect(partial.clip, 0, 1.);
        }
        assert_eq!(partial.ink.len(), 512);
        let mut coverage = Coverage::Pending;
        coverage.publish(partial);
        assert!(matches!(coverage, Coverage::Closed));
    }

    #[test]
    fn only_a_completely_published_frame_can_vouch_for_the_next() {
        let cache = Rc::new(RefCell::new(Cache {
            blur: Blur::new(Arc::new(gpui::NoopTextSystem)),
            images: Images::default(),
            reuse: Reuse::default(),
        }));
        let p = Palette {
            scale_factor: 2.,
            ..Palette::for_scheme(pell_design::appearance::ColorScheme::Dark)
        };
        let ink = |source: &mut Source| source.rect(source.clip, 0xffffff, 1.);
        let paint = |sources: Vec<Source>| {
            let layer = Layer(Some(Rc::new(Frame {
                cache: cache.clone(),
                source: RefCell::new(Coverage::Pending),
                batch: RefCell::default(),
            })));
            for source in sources {
                layer.publish(source);
            }
            let bounds = Bounds::new(point(px(20.), px(20.)), size(px(60.), px(40.)));
            let frame = layer.0.as_ref().expect("frame");
            let index = frame.register(bounds, p.theme.local_surface(SurfaceRole::Island), p, 2.);
            let face = frame.face(index);
            layer.close();
            (face, cache.borrow().reuse.is_empty())
        };
        let full = || {
            let mut source = source();
            ink(&mut source);
            source
        };
        let partial = || {
            let mut source = source();
            for _ in 0..513 {
                ink(&mut source);
            }
            source
        };
        for broken in [vec![], vec![partial()], vec![full(), full()]] {
            let (face, empty) = paint(vec![full()]);
            assert!(matches!(face, Face::Image { .. }) && !empty);
            // Missing, partial and repeated coverage show and keep nothing.
            let (face, empty) = paint(broken);
            assert!(matches!(face, Face::Opaque) && empty);
        }
    }

    #[test]
    fn source_keeps_paint_order_and_shares_an_existing_row() {
        let mut source = source();
        let row = Arc::new(LineLayout::default());
        let origin = source.clip.origin;
        source.rect(source.clip, 0xff0000, 1.);
        source.line(origin, px(24.), &row, 0);
        source.rect(source.clip, 0x112233, 0.7);
        let [
            Ink::Rect(_, selection),
            Ink::Line(start, height, line, _),
            Ink::Rect(_, thumb),
        ] = source.ink.as_slice()
        else {
            panic!("paint order")
        };
        assert_eq!(selection.rgb, 0xff0000);
        assert_eq!((*start, *height), (origin, px(24.)));
        assert!(Arc::ptr_eq(&row, line));
        assert_eq!(thumb.alpha, 0.7);
    }

    #[test]
    fn guarded_tile_repeats_every_edge_and_stays_within_atlas_limit() {
        let mut images = Images::default();
        let pixels = [1, 2, 3, 4].map(|v| [v, v + 1, v + 2, 255]);
        let tile = images.image(2, 2, pixels.concat()).expect("guarded");
        let expected = [0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 3, 3]
            .map(|i| pixels[i])
            .concat();
        assert_eq!(tile.as_bytes(0), Some(expected.as_slice()));
        let edge = images
            .image(510, 1, vec![0; 510 * 4])
            .expect("maximum interior");
        assert_eq!(edge.size(0).width.0, 512);
        assert!(images.image(511, 1, vec![0; 511 * 4]).is_none());
        assert!(images.image(1, 511, vec![0; 511 * 4]).is_none());
    }

    #[test]
    fn fractional_faces_crop_exactly_one_texel_on_each_side() {
        let face = Bounds::new(point(px(93.5), px(12.25)), size(px(227.75), px(39.5)));
        for (width, height) in [(1, 1), (41, 8), (510, 37)] {
            let full = image_bounds(face, width, height);
            let visible = face.intersect(&full);
            // Mirror Window::paint_image before the visible quad snaps at 2x.
            for (offset, span, extent, count) in [
                (
                    visible.left() - full.left(),
                    visible.size.width,
                    full.size.width,
                    width,
                ),
                (
                    visible.top() - full.top(),
                    visible.size.height,
                    full.size.height,
                    height,
                ),
            ] {
                let texels = (count + 2) as f32;
                assert_eq!((offset / extent * texels).round(), 1.);
                assert_eq!((span / extent * texels).round(), count as f32);
            }
        }
    }

    #[test]
    fn uploads_reuse_exact_bgra_and_dimensions_only() {
        let mut images = Images::default();
        let data = vec![0, 12, 34, 255, 1, 2, 3, 255];
        let first = images.image(2, 1, data.clone()).expect("first");
        let row = [&data[..4], &data[..], &data[4..]].concat();
        assert_eq!(first.as_bytes(0), Some(row.repeat(3).as_slice()));
        images.used = 0;
        let same = images.image(2, 1, data.clone()).expect("same");
        assert!(Arc::ptr_eq(&first, &same));
        let rotated = images.image(1, 2, data).expect("other dimensions");
        assert!(!Arc::ptr_eq(&first, &rotated));
        assert!(images.image(513, 1, vec![0; 513 * 4]).is_none());
        assert!(images.image(1, 1, vec![]).is_none());
        for v in 0..6 {
            assert!(images.image(1, 1, vec![v, 0, 0, 255]).is_some());
        }
        assert!(images.image(1, 1, vec![8, 0, 0, 255]).is_none());
    }
}
