//! Reuse only a complete source and its entire ordered request list.
use super::{Clip, Images, Ink, Source};
use crate::surfaces::blur::Limits;
use gpui::{Bounds, LineLayout, Pixels, Point, RenderImage};
use pell_design::appearance::{Backdrop, Color};
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MissingPolicy {
    Reject,
    Settings,
}

/// Everything besides the source that one filtered face depends on.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Request {
    pub bounds: Bounds<Pixels>,
    pub scale: f32,
    pub paper: u32,
    pub fill: Color,
    pub backdrop: Backdrop,
    pub limits: Limits,
    pub missing: MissingPolicy,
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
    Clip(Clip),
    Panel(Bounds<Pixels>, f32, Color, Option<Weak<RenderImage>>),
    Rect(Bounds<Pixels>, Color),
    Line(Point<Pixels>, Pixels, Weak<LineLayout>, Color),
}

impl Mark {
    fn new(ink: &Ink) -> Self {
        match ink {
            Ink::Clip(bounds) => Self::Clip(*bounds),
            Ink::Panel(bounds, radius, color, image) => {
                Self::Panel(*bounds, *radius, *color, image.as_ref().map(Arc::downgrade))
            }
            Ink::Rect(bounds, color) => Self::Rect(*bounds, *color),
            Ink::Line(origin, height, layout, color) => {
                Self::Line(*origin, *height, Arc::downgrade(layout), *color)
            }
        }
    }

    fn matches(&self, ink: &Ink) -> bool {
        match (self, ink) {
            (Self::Clip(a), Ink::Clip(b)) => a == b,
            (Self::Panel(a, r, c, image), Ink::Panel(b, s, d, other)) => {
                a == b
                    && r == s
                    && c == d
                    && image.as_ref().map(Weak::as_ptr) == other.as_ref().map(Arc::as_ptr)
            }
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
    clip: Bounds<Pixels>,
    scale: f32,
    marks: Vec<Mark>,
    missing: Vec<Bounds<Pixels>>,
}

impl Identity {
    fn new(source: &Source) -> Self {
        Self {
            clip: source.viewport.unwrap_or(source.clip),
            missing: source.missing.clone(),
            scale: source.scale,
            marks: source.ink.iter().map(Mark::new).collect(),
        }
    }

    fn matches(&self, source: &Source) -> bool {
        self.clip == source.viewport.unwrap_or(source.clip)
            && self.missing == source.missing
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
}

impl Reuse {
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.source.is_none() && self.faces.is_empty()
    }

    pub(super) fn repeat(
        &self,
        images: &mut Images,
        source: &Source,
        requests: &[Request],
    ) -> Option<Vec<Face>> {
        if !self.source.as_ref()?.matches(source) || !self.faces.iter().map(|(r, _)| r).eq(requests)
        {
            return None;
        }
        Some(
            self.faces
                .iter()
                .map(|(_, face)| {
                    if let Face::Image { image, .. } = face {
                        images.keep(image);
                    }
                    face.clone()
                })
                .collect(),
        )
    }

    pub(super) fn remember(&mut self, source: &Source, requests: &[Request], faces: &[Face]) {
        if requests.is_empty() || faces.iter().any(|face| matches!(face, Face::Opaque)) {
            *self = Self::default();
            return;
        }
        self.source = Some(Identity::new(source));
        self.faces = requests
            .iter()
            .copied()
            .zip(faces.iter().cloned())
            .collect();
    }
}

#[cfg(test)]
mod tests;
