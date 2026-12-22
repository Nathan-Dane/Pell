//! Repeat the last frame's faces while everything that shaped them is the same.
//!
//! The filter is a pure function of the recorded ink, the ordered requests and
//! the work left in the frame. A frame therefore repeats a prefix of the last
//! one. At the first difference the earlier requests run again, so the shared
//! limits admit exactly what they would have admitted without reuse.
use super::{Blur, Images, Ink, Output, Source};
use crate::{surfaces::blur::Limits, viewport::PaintArea};
use gpui::{Bounds, LineLayout, Pixels, Point, RenderImage};
use pell_design::appearance::{Backdrop, Color};
use std::sync::{Arc, Weak};

/// Everything besides the source that one filtered face depends on.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Request {
    pub bounds: Bounds<Pixels>,
    pub scale: f32,
    pub paper: u32,
    pub fill: Color,
    pub backdrop: Backdrop,
    pub limits: Limits,
}

impl Request {
    fn render(self, blur: &mut Blur, source: &Source) -> Output {
        blur.render(
            self.bounds,
            source.clip,
            self.scale,
            self.paper,
            self.fill,
            self.backdrop,
            self.limits,
            source.ink.iter().map(Ink::primitive),
        )
    }
}

#[derive(Clone)]
pub(super) enum Face {
    Clear,
    Opaque,
    Image {
        width: u32,
        height: u32,
        image: Arc<RenderImage>,
    },
}

// A shaped row never changes while shared. The weak reference reserves its
// address, so an equal pointer is the same row, but lets its text go.
enum Mark {
    Rect(Bounds<Pixels>, Color),
    Line(Point<Pixels>, Pixels, Weak<LineLayout>, Color),
}

impl Mark {
    fn new(ink: &Ink) -> Self {
        match ink {
            Ink::Rect(bounds, color) => Self::Rect(*bounds, *color),
            Ink::Line(origin, height, layout, color) => {
                Self::Line(*origin, *height, Arc::downgrade(layout), *color)
            }
        }
    }

    fn matches(&self, ink: &Ink) -> bool {
        match (self, ink) {
            (Self::Rect(bounds, color), Ink::Rect(b, c)) => bounds == b && color == c,
            (Self::Line(origin, height, layout, color), Ink::Line(o, h, l, c)) => {
                origin == o
                    && height == h
                    && color == c
                    && std::ptr::eq(layout.as_ptr(), Arc::as_ptr(l))
            }
            _ => false,
        }
    }
}

struct Identity {
    clip: PaintArea,
    scale: f32,
    marks: Vec<Mark>,
}

impl Identity {
    fn new(source: &Source) -> Self {
        Self {
            clip: source.clip,
            scale: source.scale,
            marks: source.ink.iter().map(Mark::new).collect(),
        }
    }

    fn matches(&self, source: &Source) -> bool {
        self.clip.bounds == source.clip.bounds
            && self.clip.regions == source.clip.regions
            && self.scale == source.scale
            && self.marks.len() == source.ink.len()
            && self
                .marks
                .iter()
                .zip(&source.ink)
                .all(|(m, i)| m.matches(i))
    }
}

/// At most one frame: 512 marks and the eight faces that one frame may filter.
#[derive(Default)]
pub(super) struct Reuse {
    source: Option<Identity>,
    faces: Vec<(Request, Face)>,
    used: usize,
    // Set once this frame filters for itself.
    diverged: bool,
}

impl Reuse {
    /// Start a frame whose complete source was just published.
    pub(super) fn begin(&mut self, source: &Source) {
        if !self.source.as_ref().is_some_and(|s| s.matches(source)) {
            self.faces.clear();
            self.source = Some(Identity::new(source));
        }
        self.used = 0;
        self.diverged = false;
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.source.is_none() && self.faces.is_empty()
    }

    /// Drop faces that the finished frame did not paint.
    pub(super) fn end(&mut self) {
        self.faces.truncate(self.used);
    }

    pub(super) fn face(
        &mut self,
        blur: &mut Blur,
        images: &mut Images,
        source: &Source,
        request: Request,
    ) -> Face {
        if !self.diverged {
            if let Some((last, face)) = self.faces.get(self.used)
                && *last == request
            {
                self.used += 1;
                if let Face::Image { image, .. } = face {
                    images.keep(image);
                }
                return face.clone();
            }
            self.diverged = true;
            self.faces.truncate(self.used);
            // Charge the frame for what it reused, including resident glyphs.
            for (earlier, _) in &self.faces {
                earlier.render(blur, source);
            }
        }
        let face = match request.render(blur, source) {
            Output::Clear => Face::Clear,
            Output::Opaque => Face::Opaque,
            Output::Image {
                width,
                height,
                bgra,
            } => images
                .image(width, height, bgra)
                .map_or(Face::Opaque, |image| Face::Image {
                    width,
                    height,
                    image,
                }),
        };
        if matches!(face, Face::Opaque) {
            // The next frame may have room or warm glyphs. Try all of it again.
            self.source = None;
        } else if self.source.is_some() {
            self.faces.push((request, face.clone()));
            self.used += 1;
        }
        face
    }
}

#[cfg(test)]
mod tests;
