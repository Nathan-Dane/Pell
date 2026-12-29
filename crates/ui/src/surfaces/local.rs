//! One window owns the raster cache. Each live or passive editor paint gets a distinct
//! layer shared only with that render's shells. No source survives its closing canvas.
use super::{
    Palette,
    blur::{Blur, Limits, Output, Primitive},
    color, layers, paint_outside, recipe,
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
use reuse::{Face, MissingPolicy, Request, Reuse};

#[derive(Default)]
pub(crate) struct Local {
    cache: Option<Rc<RefCell<Cache>>>,
    pub(crate) layer: Layer,
}

struct Cache {
    blur: Blur,
    images: Images,
    reuse: [Reuse; STACKS],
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
                cache.reuse = Default::default();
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
                reuse: Default::default(),
            })));
        }
        self.layer = self.cache.clone().map(Layer::new).unwrap_or_default();
    }
}

// Document shells, a modal over them, and a popup over that modal.
const STACKS: usize = 3;

#[derive(Default, Clone)]
pub(crate) struct Layer(Option<Rc<Frame>>, usize);

#[derive(Clone, Copy)]
pub(crate) enum DialogBackdrop {
    Question(Color),
    Settings(Color),
}

impl DialogBackdrop {
    fn local(self, p: Palette) -> Option<LocalSurface> {
        match self {
            Self::Question(_) => p.theme.local_surface(SurfaceRole::Dialog),
            Self::Settings(_) => p.theme.settings_surface(),
        }
    }

    fn policy(self) -> MissingPolicy {
        match self {
            Self::Question(_) => MissingPolicy::Reject,
            Self::Settings(_) => MissingPolicy::Settings,
        }
    }

    fn prepare(self, layer: &Layer, client: Bounds<Pixels>, scale: f32, alpha: f32) {
        // Record the dimming before filtering. Menus inherit this same scrim.
        let (Self::Question(scrim) | Self::Settings(scrim)) = self;
        layer.append_to(client, client, scale, |source| {
            source.rect(client, scrim.rgb, scrim.alpha * alpha);
        });
    }
}

struct Frame {
    cache: Rc<RefCell<Cache>>,
    source: RefCell<Coverage>,
    batches: RefCell<[Batch; STACKS]>,
}

impl Layer {
    fn new(cache: Rc<RefCell<Cache>>) -> Self {
        Self(
            Some(Rc::new(Frame {
                cache,
                source: RefCell::new(Coverage::Pending),
                batches: RefCell::new(std::array::from_fn(Batch::new)),
            })),
            0,
        )
    }

    /// Share the document and frame budgets. Clone the returned handle for
    /// every consumer above the same intervening paint.
    pub(crate) fn above(&self) -> Self {
        if self.1 + 1 >= STACKS {
            return Self::default();
        }
        Self(self.0.clone(), self.1 + 1)
    }

    /// Append in paint order, before the first consumer of this stack.
    /// The caller supplies the actual content mask and effective opacity.
    pub(crate) fn append(&self, window: &Window, draw: impl FnOnce(&mut Source)) {
        self.append_clipped(window, window.content_mask().bounds, draw);
    }

    pub(crate) fn append_clipped(
        &self,
        window: &Window,
        clip: Bounds<Pixels>,
        draw: impl FnOnce(&mut Source),
    ) {
        self.append_to(
            Bounds::new(Default::default(), window.viewport_size()),
            clip,
            window.scale_factor(),
            draw,
        );
    }

    fn append_to(
        &self,
        viewport: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        scale: f32,
        draw: impl FnOnce(&mut Source),
    ) {
        let Some(frame) = &self.0 else { return };
        let mut coverage = frame.source.borrow_mut();
        let Coverage::Complete(source) = &mut *coverage else {
            *coverage = Coverage::Closed;
            frame.cache.borrow_mut().reuse = Default::default();
            return;
        };
        if !source.complete
            || self.1 == 0
            || self.1 < source.stack
            || self.1 > source.stack + 1
            || frame.batches.borrow()[self.1].started()
            || scale != source.scale
        {
            source.complete = false;
            return;
        }
        source.stack = self.1;
        source.mask = None;
        source.begin_clip(viewport, clip);
        if source.complete {
            draw(source);
        }
    }

    pub(crate) fn has_requests(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|frame| frame.batches.borrow()[self.1].len() != 0)
    }

    // Only a painter recording its foreground can opt in to compositing
    // the resolved face. Otherwise reject that region on the next stack.
    fn finish_panel(
        &self,
        bounds: Bounds<Pixels>,
        window: &Window,
        fill: Resolved,
        alpha: Option<f32>,
    ) {
        let next = self.above();
        if next.has_requests() {
            next.append(window, |source| {
                if let Some(alpha) = alpha {
                    source.panel(bounds, alpha, fill);
                } else {
                    source.missing(bounds);
                }
            });
        }
    }

    /// The card keeps its existing shadow, shape, clipping and layout. Its
    /// absolute first child only supplies the fill, inside that clip.
    pub(crate) fn dialog(
        card: gpui::Stateful<Div>,
        p: Palette,
        backdrop: DialogBackdrop,
        alpha: f32,
        layer: impl FnOnce(&Window, &App) -> Layer + 'static,
    ) -> gpui::Stateful<Div> {
        let role = SurfaceRole::Dialog;
        let opaque = recipe(p, role);
        let Some(local) = backdrop.local(p) else {
            return super::paint(card, opaque);
        };
        let face = canvas(
            move |bounds, window, cx| {
                let layer = layer(window, cx);
                let index = layer.register_with_policy(
                    bounds,
                    Some(local),
                    p,
                    window.scale_factor(),
                    backdrop.policy(),
                );
                (layer, index)
            },
            move |bounds, (layer, index), window, _| {
                let client = Bounds::new(Default::default(), window.viewport_size());
                backdrop.prepare(&layer, client, window.scale_factor(), alpha);
                let output = layer.face(index);
                let fill = paint_face(opaque, Some(local), bounds, output, false, window);
                // The card supplies its face. A higher consumer also needs
                // the foreground controls, which are not recorded here.
                let next = layer.above();
                if next.has_requests() {
                    next.append(window, |source| {
                        source.panel(bounds, alpha, fill);
                        source.missing(bounds);
                    });
                }
            },
        )
        .absolute()
        .inset_0();
        card.rounded(px(opaque.geometry.radius))
            .shadow(layers(opaque, true))
            .child(face)
    }

    fn register(
        &self,
        bounds: Bounds<Pixels>,
        local: Option<LocalSurface>,
        p: Palette,
        scale: f32,
    ) -> Option<usize> {
        self.register_with_policy(bounds, local, p, scale, MissingPolicy::Reject)
    }

    fn register_with_policy(
        &self,
        bounds: Bounds<Pixels>,
        local: Option<LocalSurface>,
        p: Palette,
        scale: f32,
        missing: MissingPolicy,
    ) -> Option<usize> {
        let request = local
            .and_then(|local| {
                Some(Request {
                    missing,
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
        let frame = self.0.as_ref()?;
        let mut batches = frame.batches.borrow_mut();
        // A culled source only vouches for requests known at first paint.
        if matches!(
            &*frame.source.borrow(),
            Coverage::Recording(_)
                | Coverage::Complete(Source {
                    regions: Some(_),
                    ..
                })
        ) || batches.iter().map(Batch::len).sum::<usize>() >= 8
        {
            return batches[self.1].register(None);
        }
        batches[self.1].register(request)
    }

    fn face(&self, index: Option<usize>) -> Face {
        let Some(frame) = &self.0 else {
            return Face::Opaque;
        };
        let mut batches = frame.batches.borrow_mut();
        match (&*frame.source.borrow(), index) {
            (Coverage::Complete(source), Some(index))
                if source.complete
                    && (source.stack == self.1 || batches[self.1].started())
                    && batches[..self.1].iter().all(Batch::finished) =>
            {
                batches[self.1].face(&mut frame.cache.borrow_mut(), source, index)
            }
            _ => Face::Opaque,
        }
    }
}

enum Coverage {
    Pending,
    Recording(Source),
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
    stack: usize,
    ink: Vec<Ink>,
    regions: Option<Vec<Bounds<Pixels>>>,
    mask: Option<Clip>,
    viewport: Option<Bounds<Pixels>>,
    missing: Vec<Bounds<Pixels>>,
}

// GPUI admits glyphs against the raw mask, then clips their sprites to
// whole device pixels. Paths and internal quadrant cuts stay fractional.
#[derive(Clone, Copy, PartialEq)]
struct Clip {
    bounds: Bounds<Pixels>,
    glyph_mask: Option<Bounds<Pixels>>,
}

impl From<Bounds<Pixels>> for Clip {
    fn from(bounds: Bounds<Pixels>) -> Self {
        Self {
            bounds,
            glyph_mask: None,
        }
    }
}

impl Clip {
    fn text(mask: Bounds<Pixels>, scale: f32) -> Self {
        Self {
            bounds: Layer::cover(mask, scale),
            glyph_mask: Some(mask),
        }
    }
}

enum Ink {
    Clip(Clip),
    Panel(Bounds<Pixels>, f32, Color, Option<Arc<RenderImage>>),
    Rect(Bounds<Pixels>, Color),
    Line(Point<Pixels>, Pixels, Arc<LineLayout>, Color),
}

impl Ink {
    fn primitive(&self) -> Primitive<'_> {
        match self {
            Self::Clip(clip) => Primitive::Clip(clip.bounds, clip.glyph_mask),
            Self::Panel(bounds, radius, color, image) => {
                Primitive::Panel(*bounds, *radius, *color, image.as_deref())
            }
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
            stack: 0,
            ink: Vec::new(),
            regions: None,
            mask: None,
            viewport: None,
            missing: Vec::new(),
        }
    }

    fn capture(
        &mut self,
        mask: impl Into<Clip>,
        bounds: Bounds<Pixels>,
        draw: impl FnOnce(&mut Self),
    ) {
        let mask = mask.into();
        let visible = bounds.intersect(&mask.bounds).intersect(&self.clip);
        if !self.complete
            || visible.is_empty()
            || !self.regions.as_ref().is_some_and(|regions| {
                regions
                    .iter()
                    .any(|area| !area.intersect(&visible).is_empty())
            })
        {
            return;
        }
        if self.mask != Some(mask) {
            self.push(|| Ink::Clip(mask));
            self.mask = Some(mask);
        }
        draw(self);
    }

    // A clipped quadrant of the same rounded face preserves each individual
    // corner without overdrawing translucent fills along the inner edges.
    pub(crate) fn corners(&mut self, bounds: Bounds<Pixels>, radii: Corners<Pixels>, color: Color) {
        if radii == Corners::from(radii.top_left) {
            self.rounded(bounds, radii.top_left.as_f32(), color);
            return;
        }
        let Some(mask) = self.mask else {
            self.complete = false;
            return;
        };
        let center = bounds.center();
        for (corner, radius) in [
            (bounds.origin, radii.top_left),
            (bounds.top_right(), radii.top_right),
            (bounds.bottom_left(), radii.bottom_left),
            (bounds.bottom_right(), radii.bottom_right),
        ] {
            let part = Bounds::from_corners(corner.min(&center), corner.max(&center))
                .intersect(&mask.bounds);
            self.capture(part, bounds, |source| {
                source.rounded(bounds, radius.as_f32(), color)
            });
        }
    }

    pub(crate) fn rounded(&mut self, bounds: Bounds<Pixels>, radius: f32, color: Color) {
        if radius == 0. {
            self.rect(bounds, color.rgb, color.alpha);
        } else {
            self.push(|| Ink::Panel(bounds, radius, color, None));
        }
    }

    fn begin_clip(&mut self, viewport: Bounds<Pixels>, clip: Bounds<Pixels>) {
        if self.ink.len() >= 512 || self.viewport.is_some_and(|previous| previous != viewport) {
            self.complete = false;
            return;
        }
        if self.viewport.replace(viewport).is_none() {
            let initial = self.clip;
            self.ink.insert(0, Ink::Clip(initial.into()));
        }
        self.push(|| Ink::Clip(clip.into()));
    }

    fn panel(
        &mut self,
        bounds: Bounds<Pixels>,
        alpha: f32,
        Resolved {
            radius,
            mut color,
            image,
        }: Resolved,
    ) {
        color.alpha *= alpha;
        self.push(|| Ink::Panel(bounds, radius, color, image));
    }

    pub(crate) fn missing_clip(&mut self) {
        if let Some(mask) = self.mask {
            self.missing(mask.bounds);
        } else {
            self.complete = false;
        }
    }

    pub(crate) fn missing(&mut self, bounds: Bounds<Pixels>) {
        let bounds = self
            .mask
            .map_or(bounds, |mask| bounds.intersect(&mask.bounds));
        if bounds.is_empty() || self.missing.last() == Some(&bounds) {
            return;
        }
        if self.missing.len() >= 32 {
            self.complete = false;
        } else {
            self.missing.push(bounds);
        }
    }

    fn push(&mut self, ink: impl FnOnce() -> Ink) {
        if self.ink.len() >= 512 {
            self.complete = false;
        }
        if self.complete {
            let ink = ink();
            let valid = match &ink {
                Ink::Clip(_) => true,
                Ink::Panel(_, _, color, _) | Ink::Rect(_, color) | Ink::Line(_, _, _, color) => {
                    (0.0..=1.).contains(&color.alpha)
                }
            };
            if valid {
                self.ink.push(ink);
            } else {
                self.complete = false;
            }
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
        self.line_color(origin, height, layout, Color { rgb, alpha: 1. });
    }

    pub(crate) fn line_color(
        &mut self,
        origin: Point<Pixels>,
        height: Pixels,
        layout: &Arc<LineLayout>,
        color: Color,
    ) {
        self.push(|| Ink::Line(origin, height, layout.clone(), color));
    }
}

impl Layer {
    /// Bracket a distributed base paint. Prepaint has registered all stacks
    /// before the first child paints. An interrupted paint stays unreadable.
    pub(crate) fn begin_base(&self) -> Canvas<()> {
        let layer = self.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                layer.start_base(
                    Bounds::new(Default::default(), window.viewport_size()),
                    window.scale_factor(),
                );
            },
        )
        .absolute()
        .inset_0()
    }

    fn start_base(&self, viewport: Bounds<Pixels>, scale: f32) {
        let Some(frame) = &self.0 else { return };
        let mut coverage = frame.source.borrow_mut();
        if self.1 != 0 || !matches!(*coverage, Coverage::Pending) {
            *coverage = Coverage::Closed;
            frame.cache.borrow_mut().reuse = Default::default();
            return;
        }
        let mut source = Source::new(viewport, scale);
        source.viewport = Some(viewport);
        source.regions = Some(
            frame
                .batches
                .borrow()
                .iter()
                .flat_map(Batch::regions)
                .collect(),
        );
        *coverage = Coverage::Recording(source);
    }

    // Mirror Window::cover_bounds on the final, already intersected mask.
    // Quad geometry itself uses nearest-pixel snapping instead.
    pub(crate) fn cover(bounds: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
        if bounds.is_empty() {
            return Bounds::default();
        }
        Bounds::from_corners(
            bounds
                .origin
                .map(|v| px((v.as_f32() * scale).floor() / scale)),
            bounds
                .bottom_right()
                .map(|v| px((v.as_f32() * scale).ceil() / scale)),
        )
    }

    pub(crate) fn mark_device(
        &self,
        window: &Window,
        bounds: Bounds<Pixels>,
        draw: impl FnOnce(&mut Source),
    ) {
        let mask = Self::cover(window.content_mask().bounds, window.scale_factor());
        self.mark_base(window, mask.into(), bounds, draw);
    }

    pub(crate) fn mark_text(&self, window: &Window, draw: impl FnOnce(&mut Source)) {
        let clip = Clip::text(window.content_mask().bounds, window.scale_factor());
        self.mark_base(window, clip, clip.bounds, draw);
    }

    pub(crate) fn mark_path(
        &self,
        window: &Window,
        bounds: Bounds<Pixels>,
        draw: impl FnOnce(&mut Source),
    ) {
        self.mark_base(window, window.content_mask().bounds.into(), bounds, draw);
    }

    fn mark_base(
        &self,
        window: &Window,
        mask: Clip,
        bounds: Bounds<Pixels>,
        draw: impl FnOnce(&mut Source),
    ) {
        let Some(frame) = &self.0 else { return };
        let mut coverage = frame.source.borrow_mut();
        if let Coverage::Recording(source) = &mut *coverage {
            if self.1 != 0
                || source.scale != window.scale_factor()
                || source.clip.size != window.viewport_size()
            {
                source.complete = false;
                return;
            }
            source.capture(mask, bounds, draw);
        } else {
            *coverage = Coverage::Closed;
            frame.cache.borrow_mut().reuse = Default::default();
        }
    }

    pub(crate) fn end_base(&self) -> Canvas<()> {
        let layer = self.clone();
        canvas(|_, _, _| (), move |_, (), _, _| layer.seal_base())
            .absolute()
            .inset_0()
    }

    fn seal_base(&self) {
        let Some(frame) = &self.0 else { return };
        let mut coverage = frame.source.borrow_mut();
        let Coverage::Recording(source) = std::mem::replace(&mut *coverage, Coverage::Pending)
        else {
            *coverage = Coverage::Closed;
            frame.cache.borrow_mut().reuse = Default::default();
            return;
        };
        drop(coverage);
        self.publish(source);
    }

    pub(crate) fn record(&self, clip: Bounds<Pixels>, scale: f32) -> Option<Source> {
        (self.1 == 0 && self.enabled()).then(|| Source::new(clip, scale))
    }

    pub(crate) fn publish(&self, source: Source) {
        if let Some(frame) = &self.0 {
            let mut coverage = frame.source.borrow_mut();
            if self.1 == 0 {
                coverage.publish(source);
            } else {
                *coverage = Coverage::Closed;
            }
            let mut cache = frame.cache.borrow_mut();
            if matches!(*coverage, Coverage::Complete(_)) {
                cache.blur.begin_frame();
                cache.images.used = 0;
            } else {
                cache.reuse = Default::default();
            }
        }
    }

    fn close(&self) {
        if let Some(frame) = &self.0 {
            let mut coverage = frame.source.borrow_mut();
            if !matches!(*coverage, Coverage::Closed) {
                let mut cache = frame.cache.borrow_mut();
                let mut batches = frame.batches.borrow_mut();
                if !matches!(&*coverage, Coverage::Complete(source) if source.complete)
                    || !batches.iter().all(Batch::reusable)
                {
                    // Nothing from a partial paint vouches for the next frame.
                    cache.reuse = Default::default();
                }
                for batch in batches.iter_mut() {
                    batch.close(&mut cache);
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
        self.floating_shell(p, SurfaceRole::Island, p.theme.shape.surface_radius)
    }

    /// Keep the shadow outside the scrolling content and paint exactly one face.
    pub(crate) fn floating_shell(&self, p: Palette, role: SurfaceRole, radius: f32) -> Div {
        match self.backdrop(p, role, radius) {
            Some(face) => div().rounded(px(radius)).child(face),
            None => {
                let mut opaque = recipe(p, role);
                opaque.geometry.radius = radius;
                super::paint(div(), opaque)
            }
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
        self.panel_backdrop(p, role, radius, None)
    }

    /// Supply the effective alpha only when the panel painter will append
    /// its foreground to `above()` before any higher face is painted.
    pub(crate) fn panel_backdrop(
        &self,
        p: Palette,
        role: SurfaceRole,
        radius: f32,
        alpha: Option<f32>,
    ) -> Option<Canvas<Option<usize>>> {
        self.0.as_ref()?;
        let frame = self.clone();
        let (opaque, local) = faces(p, role, radius);
        let prepaint = frame.clone();
        Some(
            canvas(
                move |bounds, window, _| prepaint.register(bounds, local, p, window.scale_factor()),
                move |bounds, index, window, _| {
                    let face = frame.face(index);
                    let fill = paint_face(opaque, local, bounds, face, true, window);
                    frame.finish_panel(bounds, window, fill, alpha);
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
    pub(crate) fn floating(
        &self,
        p: Palette,
        radius: f32,
        drop: f32,
        base: &Layer,
    ) -> Canvas<Option<usize>> {
        let base = base.clone();
        let frame = self.enabled().then(|| self.clone());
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
                if let Some(frame) = &frame {
                    let next = frame.above();
                    if next.has_requests() {
                        next.append(window, |source| {
                            source.missing(bounds.dilate(px(drop.abs())))
                        });
                    }
                }
                // The independent lift band cannot supply the foreground
                // of a moving slab to the document. Reject only its swept
                // area, including both possible sets of drop shadows.
                if base.enabled() {
                    let swept = bounds.dilate(px(drop.abs() + 1. / scale));
                    let area = layers(opaque, true)
                        .into_iter()
                        .chain(
                            local
                                .into_iter()
                                .flat_map(|local| layers(local.recipe, false)),
                        )
                        .filter(|shadow| !shadow.inset)
                        .fold(swept, |area, shadow| {
                            area.union(
                                &(swept + shadow.offset)
                                    .dilate(shadow.spread_radius + shadow.blur_radius * 3.),
                            )
                        });
                    base.mark_device(window, area, |source| source.missing(area));
                }
                let steps = (drop.abs() * scale).round() as usize;
                if steps == 0 {
                    paint_face(opaque, local, bounds, face, true, window);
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
                                paint_face(opaque, local, shifted, face.clone(), true, window);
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

    /// A dock and a sheet share the same local backdrop. Without a local
    /// source both use opaque paint, independent of the desktop behind them.
    pub(crate) fn dock(
        &self,
        p: Palette,
        capabilities: pell_platform::MaterialCapabilities,
        radius: f32,
        covered: impl Fn(&App) -> bool + 'static,
    ) -> Option<Canvas<Option<usize>>> {
        self.panel_dock(p, capabilities, radius, None, covered)
    }

    pub(crate) fn panel_dock(
        &self,
        p: Palette,
        _capabilities: pell_platform::MaterialCapabilities,
        radius: f32,
        alpha: Option<f32>,
        _covered: impl Fn(&App) -> bool + 'static,
    ) -> Option<Canvas<Option<usize>>> {
        self.panel_backdrop(p, SurfaceRole::Space, radius, alpha)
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
        if let Some(at) = at {
            if at < self.used {
                return;
            }
            self.tiles.swap(self.used, at);
        } else if self.used < self.tiles.len() {
            // An earlier changed stack may already have replaced this slot.
            self.tiles[self.used] = image.clone();
        } else {
            self.tiles.push(image.clone());
        }
        self.used += 1;
    }
}

struct Resolved {
    radius: f32,
    color: Color,
    image: Option<Arc<RenderImage>>,
}

fn paint_face(
    opaque: SurfaceRecipe,
    local: Option<LocalSurface>,
    bounds: Bounds<Pixels>,
    output: Face,
    shadows: bool,
    window: &mut Window,
) -> Resolved {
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
    let shadows = if shadows {
        layers(face, face.backdrop.is_none())
    } else {
        Vec::new()
    };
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
    let painted = image.as_ref().is_some_and(|(image, full)| {
        window
            .paint_image(bounds, *full, corners, image.clone(), 0, false)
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
    Resolved {
        radius: face.geometry.radius,
        color: fallback,
        image: image.filter(|_| painted).map(|(tile, _)| tile),
    }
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
    fn popup_and_toolbar_share_one_live_backdrop_without_a_solid_parent() {
        let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
        let cache = Rc::new(RefCell::new(Cache {
            blur: Blur::new(Arc::new(gpui::NoopTextSystem)),
            images: Images::default(),
            reuse: Default::default(),
        }));
        let layer = Layer::new(cache.clone());
        let bounds = source().clip;
        let mut ink = Source::new(bounds, 1.);
        ink.rect(bounds, p.ink, 1.);
        layer.publish(ink);
        let indices = [SurfaceRole::Island, SurfaceRole::Popup].map(|role| {
            let mut live = layer.floating_shell(p, role, 10.);
            assert!(live.style().background.is_none());
            let mut fallback = Layer::default().floating_shell(p, role, 10.);
            assert!(fallback.style().background.is_some());
            layer.register(bounds, p.theme.local_surface(role), p, 1.)
        });
        for index in indices {
            assert!(matches!(layer.face(index), Face::Image { .. }));
        }
        assert_eq!(cache.borrow().blur.passes, 1);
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
        let layer = Layer::default();
        let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
        let blurred = pell_platform::MaterialCapabilities {
            window_blur: true,
            local_blur: false,
        };
        assert!(layer.dock(p, blurred, 16., |_| false).is_none());
        assert!(layer.dock(p, blurred, 16., |_| true).is_none());
        assert!(layer.dock(p, Default::default(), 16., |_| false).is_none());
    }

    #[test]
    fn settings_and_questions_filter_one_scrim_with_distinct_opacities() {
        use pell_design::appearance::ColorScheme;
        for (scheme, dim, settings_alpha, question_alpha, settings_green, question_green) in [
            (ColorScheme::Light, 0.30, 0.74, 0.78, 236, 245),
            (ColorScheme::Dark, 0.36, 0.72, 0.76, 34, 36),
        ] {
            let p = Palette::for_scheme(scheme);
            let scrim = Color { rgb: 0, alpha: dim };
            let question = p.theme.decision_scrim();
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(480.), px(240.)));
            for (backdrop, expected_scrim, alpha, green) in [
                (
                    DialogBackdrop::Settings(scrim),
                    scrim,
                    settings_alpha,
                    settings_green,
                ),
                (
                    DialogBackdrop::Question(question),
                    question,
                    question_alpha,
                    question_green,
                ),
            ] {
                let local = backdrop.local(p).expect("dialog");
                assert_eq!(local.recipe.fill.alpha, alpha);
                assert_eq!(local.ink_gain, 1.);
                let cache = Rc::new(RefCell::new(Cache {
                    blur: Blur::new(Arc::new(gpui::NoopTextSystem)),
                    images: Images::default(),
                    reuse: Default::default(),
                }));
                let base = Layer::new(cache.clone());
                let layer = base.above();
                let index =
                    layer.register_with_policy(bounds, Some(local), p, 1., backdrop.policy());
                let mut source = Source::new(bounds, 1.);
                source.rect(
                    Bounds::new(bounds.origin, size(px(240.), px(240.))),
                    p.ink,
                    0.10,
                );
                base.publish(source);
                backdrop.prepare(&layer, bounds, 1., 1.);
                let Face::Image {
                    image,
                    width,
                    height,
                } = layer.face(index)
                else {
                    panic!("missing dialog tile")
                };
                assert_eq!(cache.borrow().blur.passes, 1);
                // Sample dimmed paper away from the ink and the tile boundary.
                let bytes = image.as_bytes(0).expect("pixels");
                let pixel = (height / 2 + 1) * (width + 2) + width * 3 / 4 + 1;
                assert_eq!(bytes[pixel as usize * 4 + 1], green, "{scheme:?}");
                let Coverage::Complete(source) = &*base.0.as_ref().expect("layer").source.borrow()
                else {
                    panic!("missing source")
                };
                let mut scrims = source.ink.iter().filter_map(|ink| match ink {
                    Ink::Rect(rect, color) if *rect == bounds => Some(*color),
                    _ => None,
                });
                assert_eq!(scrims.next(), Some(expected_scrim));
                assert_eq!(scrims.next(), None);
            }
        }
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
            reuse: Default::default(),
        }));
        let p = Palette {
            scale_factor: 2.,
            ..Palette::for_scheme(pell_design::appearance::ColorScheme::Dark)
        };
        let ink = |source: &mut Source| source.rect(source.clip, 0xffffff, 1.);
        let paint = |sources: Vec<Source>| {
            let layer = Layer::new(cache.clone());
            for source in sources {
                layer.publish(source);
            }
            let bounds = Bounds::new(point(px(20.), px(20.)), size(px(60.), px(40.)));
            let index = layer.register(bounds, p.theme.local_surface(SurfaceRole::Island), p, 2.);
            let face = layer.face(index);
            layer.close();
            (face, cache.borrow().reuse[0].is_empty())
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
    fn stacks_share_publication_and_limits_and_cannot_replay_an_unfinished_stack() {
        let cache = Rc::new(RefCell::new(Cache {
            blur: Blur::new(Arc::new(gpui::NoopTextSystem)),
            images: Images::default(),
            reuse: Default::default(),
        }));
        let p = Palette {
            scale_factor: 2.,
            ..Palette::for_scheme(pell_design::appearance::ColorScheme::Light)
        };
        let base = Layer::new(cache.clone());
        let dialog = base.above();
        let popup = dialog.above();
        let bounds = source().clip;
        let register = |layer: &Layer| {
            layer.register(bounds, p.theme.local_surface(SurfaceRole::Dialog), p, 2.)
        };
        let first = register(&base);
        let second = register(&dialog);
        for _ in 0..6 {
            assert!(register(&popup).is_some());
        }
        assert!(register(&popup).is_none());
        assert!(!popup.above().enabled());
        assert!(dialog.record(bounds, 2.).is_none());
        base.publish(source());
        assert!(matches!(base.face(first), Face::Clear));
        assert!(matches!(dialog.face(second), Face::Opaque));
        dialog.append_to(bounds, bounds, 2., |source| source.rect(bounds, 0, 0.3));
        assert!(matches!(dialog.face(second), Face::Image { .. }));
        dialog.append_to(bounds, bounds, 2., |_| panic!("late ink"));
        assert!(matches!(dialog.face(second), Face::Opaque));
        base.close();
        assert!(cache.borrow().reuse.iter().all(Reuse::is_empty));
    }

    #[test]
    fn distributed_paint_freezes_all_stacks_and_only_publishes_once() {
        let cache = Rc::new(RefCell::new(Cache {
            blur: Blur::new(Arc::new(gpui::NoopTextSystem)),
            images: Images::default(),
            reuse: Default::default(),
        }));
        let p = Palette {
            scale_factor: 2.,
            ..Palette::for_scheme(pell_design::appearance::ColorScheme::Light)
        };
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(960.), px(600.)));
        let base = Layer::new(cache.clone());
        let dialog = base.above();
        let near = source().clip;
        let far = near + point(px(700.), px(400.));
        let first = base.register(near, p.theme.local_surface(SurfaceRole::Island), p, 2.);
        let second = dialog.register(far, p.theme.local_surface(SurfaceRole::Dialog), p, 2.);
        base.start_base(viewport, 2.);
        assert!(matches!(base.face(first), Face::Opaque));
        {
            let frame = base.0.as_ref().expect("base layer should have a frame");
            let mut coverage = frame.source.borrow_mut();
            let Coverage::Recording(source) = &mut *coverage else {
                panic!("no base")
            };
            for _ in 0..1024 {
                source.capture(viewport, near + point(px(350.), px(0.)), |_| {
                    panic!("outside both halos")
                });
                source.capture(far, near, |_| panic!("clipped out"));
            }
            source.capture(near, near, |s| s.rect(near, 0, 1.));
            source.capture(far, far, |s| s.rect(far, 0, 1.));
            assert_eq!(source.ink.len(), 4);
        }
        base.seal_base();
        assert!(matches!(base.face(first), Face::Image { .. }));
        dialog.append_to(viewport, viewport, 2., |_| {});
        assert!(matches!(dialog.face(second), Face::Image { .. }));
        assert!(
            dialog
                .above()
                .register(near, p.theme.local_surface(SurfaceRole::Dialog), p, 2.)
                .is_none()
        );
        base.seal_base();
        assert!(matches!(base.face(first), Face::Opaque));
        assert!(cache.borrow().reuse.iter().all(Reuse::is_empty));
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
