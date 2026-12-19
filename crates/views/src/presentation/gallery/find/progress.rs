//! Portable large-content example. Give the shared Find field the target from
//! `Example::view` and send committed query changes to `Example::set_query`.
//! While `Example::work` is available, scan one batch per scheduled tick and
//! deliver it before requesting the next. Apply the shared focus and reveal
//! effects and use source byte offsets in every presentation. Show the progress
//! label while searching or cancelled, even before any hits are available.
//! Search for `tide` to exercise partial results and the cap, or `station closed`
//! to exercise a match near the end of the fixture.

use super::{Document, Effect, Finder, Intent, MATCH_LIMIT, Surface, Target, View};
use std::{ops::Range, sync::Arc};

const CHUNK_BYTES: usize = 4 * 1024;
const TEXT_BYTES: usize = 12 * CHUNK_BYTES;
const RAW_BYTES: usize = 64;

const fn write(text: &mut [u8], offset: usize, value: &[u8]) {
    let mut index = 0;
    while index < value.len() {
        text[offset + index] = value[index];
        index += 1;
    }
}

const fn fixture() -> [u8; TEXT_BYTES] {
    let mut text = [b' '; TEXT_BYTES];
    let header = b"Station 07\r\n06:15\ttide rising\r\n06:20\tSensor trace ";
    write(&mut text, 0, header);
    let trace = b"1.24 1.28 1.25 1.23 1.26 ";
    let mut offset = header.len();
    while offset + trace.len() < 9 * CHUNK_BYTES {
        write(&mut text, offset, trace);
        offset += trace.len();
    }
    write(&mut text, CHUNK_BYTES - 3, b" tide ");
    let mut offset = 9 * CHUNK_BYTES;
    while offset < 10 * CHUNK_BYTES {
        write(&mut text, offset, b"\r\n07:00\ttide within range");
        offset += 32;
    }
    let footer = b"\r\nStation closed\r\n";
    let final_trace = b"\r\n07:15\tFinal trace ";
    write(&mut text, offset, final_trace);
    offset += final_trace.len();
    while offset + trace.len() < TEXT_BYTES - footer.len() {
        write(&mut text, offset, trace);
        offset += trace.len();
    }
    write(&mut text, TEXT_BYTES - footer.len(), footer);
    text
}

static BYTES: [u8; TEXT_BYTES] = fixture();
static DOCUMENT: Document = Document {
    text: match std::str::from_utf8(&BYTES) {
        Ok(text) => text,
        Err(_) => panic!("search progress fixture must be UTF-8"),
    },
    outline: &[],
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Searching,
    Complete,
    Limited,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    /// Byte offset up to which candidate match starts were searched.
    pub scanned: usize,
    pub total: usize,
}

impl Progress {
    pub fn label(self) -> String {
        en::progress(self)
    }

    pub fn lines(self) -> Option<(&'static str, Option<String>)> {
        en::progress_lines(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presentation {
    #[default]
    Wrapped,
    Unwrapped,
    Raw,
}

impl Presentation {
    pub fn label(self) -> &'static str {
        en::presentation(self)
    }
}

pub use super::super::en::large::{CANCEL, RESTART, RETURN_TO_TEXT, SAMPLE, raw_position};

/// One bounded batch. The token binds it to the originating search and example.
pub struct Work {
    request: Arc<()>,
    cursor: usize,
    start: usize,
    query: String,
    remaining: usize,
}

pub struct Batch {
    request: Arc<()>,
    cursor: usize,
    scanned: usize,
    matches: Vec<Range<usize>>,
    capped: bool,
}

impl Work {
    pub fn scan(self) -> Batch {
        let text = DOCUMENT.text;
        let end = text.floor_char_boundary((self.cursor + CHUNK_BYTES).min(text.len()));
        let query = super::fold(&self.query);
        // Each source scalar occupies at most four bytes and folds to at least
        // one. Include enough lookahead for a match starting before the cut.
        let lookahead = text.ceil_char_boundary((end + 4 * query.len()).min(text.len()));
        let mut matches = Vec::new();
        let capped = super::scan(
            &text[self.start..lookahead],
            self.start,
            end,
            &query,
            self.remaining,
            &mut matches,
        );
        Batch {
            request: self.request,
            cursor: self.cursor,
            scanned: capped.unwrap_or(end),
            matches,
            capped: capped.is_some(),
        }
    }
}

pub struct Example {
    finder: Finder,
    request: Option<Arc<()>>,
    phase: Phase,
    scanned: usize,
    presentation: Presentation,
}

impl Default for Example {
    fn default() -> Self {
        Self {
            finder: Finder::new(DOCUMENT),
            request: None,
            phase: Phase::Idle,
            scanned: 0,
            presentation: Presentation::Wrapped,
        }
    }
}

impl Example {
    pub fn view(&self) -> View<'_> {
        self.finder.view()
    }

    pub fn set_query(&mut self, target: &Target, input: &str) -> bool {
        let Some(changed) = self.finder.update_query(target, input) else {
            return false;
        };
        if changed || self.phase == Phase::Cancelled {
            self.scanned = 0;
            self.finder.matches.clear();
            self.finder.current = None;
            self.finder.refresh();
            let active = !self.finder.query.trim().is_empty();
            self.request = active.then(|| Arc::new(()));
            self.finder.partial = active;
            self.phase = if active {
                Phase::Searching
            } else {
                Phase::Idle
            };
        }
        true
    }

    pub fn activate(&mut self, intent: Intent) -> Option<Effect> {
        let effect = self.finder.activate(intent)?;
        if self.finder.surface == Surface::Closed {
            self.cancel();
        }
        Some(effect)
    }

    pub fn restore_reading_origin(&mut self, effect: &mut Effect) {
        self.finder.restore_reading_origin(effect);
    }

    pub fn restart(&mut self) -> bool {
        if self.phase != Phase::Cancelled {
            return false;
        }
        let target = self.view().target();
        let query = self.view().query().to_owned();
        self.set_query(&target, &query)
    }

    pub fn progress(&self) -> Progress {
        Progress {
            phase: self.phase,
            scanned: self.scanned,
            total: DOCUMENT.text.len(),
        }
    }

    pub fn work(&self) -> Option<Work> {
        Some(Work {
            request: self.request.as_ref()?.clone(),
            cursor: self.scanned,
            // An accepted match can end beyond the preceding chunk boundary.
            start: self
                .finder
                .matches
                .last()
                .map_or(self.scanned, |range| range.end.max(self.scanned)),
            query: self.finder.query.trim().to_owned(),
            remaining: MATCH_LIMIT - self.finder.matches.len(),
        })
    }

    pub fn deliver(&mut self, batch: Batch) -> bool {
        let Some(request) = &self.request else {
            return false;
        };
        if !Arc::ptr_eq(request, &batch.request) || batch.cursor != self.scanned {
            return false;
        }
        self.scanned = batch.scanned;
        self.finder.matches.extend(batch.matches);
        self.finder.refresh();
        if batch.capped || self.scanned == DOCUMENT.text.len() {
            self.request = None;
            self.finder.partial = batch.capped;
            self.phase = if batch.capped {
                Phase::Limited
            } else {
                Phase::Complete
            };
        }
        true
    }

    /// Keep available matches and retire scheduled work. Re-entering the same
    /// committed query through `set_query` starts a fresh search.
    pub fn cancel(&mut self) -> bool {
        if self.request.take().is_none() {
            return false;
        }
        self.phase = Phase::Cancelled;
        true
    }

    pub fn presentation(&self) -> Presentation {
        self.presentation
    }

    /// Keep the source anchor and match selection through a representation switch.
    pub fn set_presentation(&mut self, presentation: Presentation) -> usize {
        self.presentation = presentation;
        self.finder.viewport = None;
        self.finder.anchor
    }

    pub fn begin_viewport_report(&mut self) -> super::ViewportTarget {
        self.finder.begin_viewport_report()
    }

    pub fn record_anchor(&mut self, target: &super::ViewportTarget, offset: usize) -> bool {
        self.finder.record_anchor(target, offset)
    }

    /// Borrow the bounded raw inspection page containing the current anchor.
    pub fn raw_page(&self) -> (usize, &'static [u8]) {
        let bytes = DOCUMENT.text.as_bytes();
        let start = self.finder.anchor.min(bytes.len() - 1) / RAW_BYTES * RAW_BYTES;
        (start, &bytes[start..(start + RAW_BYTES).min(bytes.len())])
    }
}

mod en {
    use super::{Phase, Presentation, Progress};

    pub fn progress_lines(progress: Progress) -> Option<(&'static str, Option<String>)> {
        let state = match progress.phase {
            Phase::Idle => return None,
            Phase::Searching => "Searching…",
            Phase::Complete => return Some(("Search complete", None)),
            Phase::Limited => "Result limit reached",
            Phase::Cancelled => "Search cancelled",
        };
        Some((
            state,
            Some(format!("{} of {} bytes", progress.scanned, progress.total)),
        ))
    }

    pub fn progress(progress: Progress) -> String {
        let Progress {
            phase,
            scanned,
            total,
        } = progress;
        match phase {
            Phase::Idle => String::new(),
            Phase::Searching => format!("Searching… {scanned} of {total} bytes"),
            Phase::Complete => "Search complete".into(),
            Phase::Limited => format!("Result limit reached after {scanned} of {total} bytes"),
            Phase::Cancelled => format!("Search cancelled after {scanned} of {total} bytes"),
        }
    }

    pub fn presentation(presentation: Presentation) -> &'static str {
        match presentation {
            Presentation::Wrapped => "Wrap long lines",
            Presentation::Unwrapped => "Unwrapped text",
            Presentation::Raw => "Inspect raw bytes",
        }
    }
}
