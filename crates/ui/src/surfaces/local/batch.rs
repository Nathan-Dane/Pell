//! All consumers of one recorded backdrop. Registration ends at first paint.
//! Each later batch sees a longer prefix of the same ordered paint list.
use super::{Cache, Face, Ink, MissingPolicy, Output, Request, Reuse, Source};
use crate::surfaces::blur::Sampling;

impl Request {
    // Include kernel padding and both fractional sampling neighbours.
    fn reach(&self) -> gpui::Bounds<gpui::Pixels> {
        self.bounds
            .dilate(gpui::px(5. * self.backdrop.blur.max(2.)))
    }
}

#[derive(Default)]
pub(super) struct Batch {
    stack: usize,
    requests: Vec<Request>,
    faces: Option<Vec<Face>>,
    painted: u8,
    failed: bool,
}

impl Batch {
    pub(super) fn new(stack: usize) -> Self {
        Self {
            stack,
            ..Self::default()
        }
    }
    pub(super) fn regions(&self) -> impl Iterator<Item = gpui::Bounds<gpui::Pixels>> + '_ {
        self.requests.iter().map(Request::reach)
    }

    pub(super) fn len(&self) -> usize {
        self.requests.len()
    }
    pub(super) fn started(&self) -> bool {
        self.faces.is_some()
    }

    pub(super) fn finished(&self) -> bool {
        !self.failed && self.painted.count_ones() as usize == self.requests.len()
    }

    pub(super) fn reusable(&self) -> bool {
        self.finished()
            && self
                .faces
                .as_ref()
                .is_none_or(|faces| !faces.iter().any(|face| matches!(face, Face::Opaque)))
    }

    pub(super) fn register(&mut self, request: Option<Request>) -> Option<usize> {
        let index = self.requests.len();
        if self.faces.is_some() || index >= 8 || request.is_none() {
            self.failed = true;
            return None;
        }
        self.requests.push(request?);
        Some(index)
    }

    pub(super) fn face(&mut self, cache: &mut Cache, source: &Source, index: usize) -> Face {
        // Overflow and unsupported faces make the request list incomplete.
        if self.failed && self.faces.is_none() {
            cache.reuse[self.stack] = Reuse::default();
        }
        let faces = self
            .faces
            .get_or_insert_with(|| render(cache, self.stack, source, &self.requests));
        self.painted |= 1 << index;
        faces[index].clone()
    }

    pub(super) fn close(&mut self, cache: &mut Cache) {
        if !self.finished() || self.faces.is_none() {
            cache.reuse[self.stack] = Reuse::default();
        }
        self.faces = None;
    }
}

fn render(cache: &mut Cache, stack: usize, source: &Source, requests: &[Request]) -> Vec<Face> {
    let Cache {
        blur,
        images,
        reuse,
    } = cache;
    let reuse = &mut reuse[stack];
    if let Some(faces) = reuse.repeat(blur, images, source, requests) {
        return faces;
    }
    let mut faces = vec![Face::Opaque; requests.len()];
    let mut sampling = Sampling::start(blur);
    let viewport = source.viewport.unwrap_or(source.clip);
    // Skip faces already known to contain unsupported foreground. A mark
    // outside the face may still reach its kernel at the selected resolution.
    let mut pending: Vec<_> = requests
        .iter()
        .map(|r| {
            let visible = r.bounds.intersect(&viewport);
            r.missing == MissingPolicy::Settings
                || !source
                    .missing
                    .iter()
                    .any(|area| !area.intersect(&visible).is_empty())
        })
        .collect();
    for (i, key) in requests.iter().enumerate() {
        if !pending[i] || key.scale != source.scale {
            continue;
        }
        // Paper is part of rasterization. Saturation, limits and fill are
        // evaluated after sampling and can differ even on coincident faces.
        let mut group = Vec::new();
        let mut areas = Vec::new();
        for (j, r) in requests.iter().enumerate() {
            if pending[j]
                && r.scale == source.scale
                && r.paper == key.paper
                && r.backdrop.blur == key.backdrop.blur
            {
                pending[j] = false;
                group.push(j);
                areas.push(r.bounds);
            }
        }
        let Some(filtered) = blur.filter(
            &areas,
            viewport,
            source.scale,
            key.paper,
            key.backdrop.blur,
            source.ink.iter().map(Ink::primitive),
        ) else {
            continue;
        };
        sampling.include(&filtered);
        for (tile, j) in group.into_iter().enumerate() {
            // Registration reach is conservative. Only the chosen grid knows
            // which padded cells actually contribute to this particular face.
            let r = requests[j];
            let overlap = source
                .missing
                .iter()
                .any(|area| filtered.samples(tile, *area));
            let output = match (overlap, r.missing) {
                (true, MissingPolicy::Reject) => continue,
                (true, MissingPolicy::Settings) => {
                    filtered.settings_face(tile, r.fill, r.backdrop, r.limits, &source.missing)
                }
                (false, _) => filtered.face(tile, r.fill, r.backdrop, r.limits),
            };
            faces[j] = match output {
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
        }
    }
    sampling.finish(blur);
    reuse.remember(source, requests, &faces, sampling);
    faces
}

#[cfg(test)]
mod tests;
