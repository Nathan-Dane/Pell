//! All consumers of one recorded backdrop. Registration ends at first paint.
//! A later layer with intervening ink needs its own source and batch.
use super::{Cache, Face, Ink, Output, Request, Reuse, Source};

#[derive(Default)]
pub(super) struct Batch {
    requests: Vec<Request>,
    faces: Option<Vec<Face>>,
    painted: u8,
    failed: bool,
}

impl Batch {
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
            cache.reuse = Reuse::default();
        }
        let faces = self
            .faces
            .get_or_insert_with(|| render(cache, source, &self.requests));
        self.painted |= 1 << index;
        faces[index].clone()
    }

    pub(super) fn close(&mut self, cache: &mut Cache) {
        if self.failed
            || self.faces.is_none()
            || self.painted.count_ones() as usize != self.requests.len()
        {
            cache.reuse = Reuse::default();
        }
        self.faces = None;
    }
}

fn render(cache: &mut Cache, source: &Source, requests: &[Request]) -> Vec<Face> {
    let Cache {
        blur,
        images,
        reuse,
    } = cache;
    if let Some(faces) = reuse.repeat(images, source, requests) {
        return faces;
    }
    let mut faces = vec![Face::Opaque; requests.len()];
    let mut pending = vec![true; requests.len()];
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
            source.clip,
            source.scale,
            key.paper,
            key.backdrop.blur,
            source.ink.iter().map(Ink::primitive),
        ) else {
            continue;
        };
        for (tile, j) in group.into_iter().enumerate() {
            let r = requests[j];
            faces[j] = match filtered.face(tile, r.fill, r.backdrop, r.limits) {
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
    reuse.remember(source, requests, &faces);
    faces
}

#[cfg(test)]
mod tests;
