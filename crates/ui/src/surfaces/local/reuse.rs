//! Reuse only a complete source and its entire ordered request list.
use super::{Clip, Images, Ink, Source};
use crate::surfaces::blur::{Blur, Limits, Sampling, Work};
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

// A row rejected before every glyph visit has no mask dependencies. Color
// only affects the sprite, so a fade can keep this proof without a new scan.
struct Skipped {
    origin: Point<Pixels>,
    height: Pixels,
    layout: Weak<LineLayout>,
    mask: Option<Bounds<Pixels>>,
    cost: Work,
}

struct Identity {
    clip: Bounds<Pixels>,
    scale: f32,
    sampling: Sampling,
    marks: Vec<Mark>,
    skipped: Vec<Skipped>,
    missing: Vec<Bounds<Pixels>>,
}

impl Identity {
    // Admission counts solid paint against the viewport before replay applies
    // individual masks. Keep clips, glyphs and validated image panels in order.
    fn relevant<'a>(source: &'a Source, sampling: &Sampling) -> impl Iterator<Item = &'a Ink> {
        let viewport = source.viewport.unwrap_or(source.clip).map(f32::from);
        let mut clip = viewport;
        source.ink.iter().filter(move |ink| {
            let bounds = match ink {
                Ink::Clip(mask) => {
                    clip = viewport.intersect(&mask.bounds.map(f32::from));
                    return true;
                }
                Ink::Rect(bounds, _) | Ink::Panel(bounds, _, _, None) => bounds.map(f32::from),
                _ => return true,
            };
            if ![bounds.left(), bounds.top(), bounds.right(), bounds.bottom()]
                .into_iter()
                .all(f32::is_finite)
            {
                return true;
            }
            // Replay intersects in a different order, which can round a
            // fractional edge into a neighbouring cell.
            sampling.overlaps(viewport.intersect(&bounds))
                || (clip != viewport && sampling.overlaps(clip.intersect(&bounds)))
        })
    }

    fn new(source: &Source, mut sampling: Sampling) -> Self {
        let mut lines = sampling.take_lines();
        let mut marks = Vec::new();
        let mut skipped = Vec::new();
        let mut mask = None;
        for ink in Self::relevant(source, &sampling) {
            if let Ink::Clip(clip) = ink {
                mask = clip.glyph_mask;
            }
            if let Ink::Line(origin, height, layout, _) = ink
                && let Some(cost) = lines.next().flatten()
            {
                skipped.push(Skipped {
                    origin: *origin,
                    height: *height,
                    layout: Arc::downgrade(layout),
                    mask,
                    cost,
                });
            } else {
                marks.push(Mark::new(ink));
            }
        }
        Self {
            clip: source.viewport.unwrap_or(source.clip),
            missing: source.missing.clone(),
            scale: source.scale,
            marks,
            skipped,
            sampling,
        }
    }

    fn reserve(&mut self, blur: &mut Blur, source: &Source) -> Option<()> {
        if self.clip != source.viewport.unwrap_or(source.clip)
            || self.missing != source.missing
            || self.scale != source.scale
        {
            return None;
        }
        let mut remaining = self.sampling.allowance(blur, source.ink.len())?;
        let mut marks = self.marks.iter().peekable();
        let mut skipped = Vec::with_capacity(self.skipped.len());
        let mut mask = None;
        // Only a proven no-visit line can be inserted between ordered marks.
        // Removing a formerly visited row leaves its mark unmatched.
        for ink in Self::relevant(source, &self.sampling) {
            if marks.next_if(|mark| mark.matches(ink)).is_some() {
                if let Ink::Clip(clip) = ink {
                    mask = clip.glyph_mask;
                }
                continue;
            }
            let Ink::Line(origin, height, layout, _) = ink else {
                return None;
            };
            let cost = if let Some(old) = self.skipped.get(skipped.len()).filter(|old| {
                old.origin == *origin
                    && old.height == *height
                    && old.mask == mask
                    && std::ptr::eq(old.layout.as_ptr(), Arc::as_ptr(layout))
            }) {
                remaining = remaining.checked_sub(old.cost)?;
                old.cost
            } else {
                self.sampling
                    .skipped(blur, &mut remaining, self.scale, ink.primitive(), mask)?
            };
            skipped.push(Skipped {
                origin: *origin,
                height: *height,
                layout: Arc::downgrade(layout),
                mask,
                cost,
            });
        }
        if marks.next().is_some() {
            return None;
        }
        self.sampling.reserve(blur, remaining)?;
        self.skipped = skipped;
        Some(())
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
        &mut self,
        blur: &mut Blur,
        images: &mut Images,
        source: &Source,
        requests: &[Request],
    ) -> Option<Vec<Face>> {
        if !source.complete || !self.faces.iter().map(|(r, _)| r).eq(requests) {
            return None;
        }
        self.source.as_mut()?.reserve(blur, source)?;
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

    pub(super) fn remember(
        &mut self,
        source: &Source,
        requests: &[Request],
        faces: &[Face],
        sampling: Sampling,
    ) {
        if !source.complete
            || requests.is_empty()
            || requests.len() != faces.len()
            || faces.iter().any(|face| matches!(face, Face::Opaque))
        {
            *self = Self::default();
            return;
        }
        self.source = Some(Identity::new(source, sampling));
        self.faces = requests
            .iter()
            .copied()
            .zip(faces.iter().cloned())
            .collect();
    }
}

#[cfg(test)]
mod tests;
