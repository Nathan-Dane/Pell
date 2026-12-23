//! Portable reading state for the synthetic gallery workspace.

use super::super::documents::{DocumentId, RecoveredId, Row};
use super::{Document, Effect, Finder, Surface, Target, View, ViewportTarget};
use crate::source::{Selection, Zoom};
use std::sync::Arc;

/// Save this state under the active tab's identity. Drop it when that tab closes.
#[derive(Clone, Copy, Debug)]
pub struct State {
    base: &'static str,
    sample: Option<EditSample>,
    edited: bool,
    anchor: usize,
    /// When present, the edit spans from this byte to the saved anchor.
    edit_start: Option<usize>,
    selection: Option<Selection>,
    zoom: Zoom,
}

impl State {
    /// Text of this saved synthetic revision, including when its tab is inactive.
    pub fn text(self) -> &'static str {
        match (self.sample, self.edited) {
            (Some(EditSample::Harbor), true) => HARBOR_EDITED,
            (Some(EditSample::Recovered(id)), true) => id.text(true),
            _ => self.base,
        }
    }

    pub fn anchor(self) -> usize {
        self.anchor
    }

    pub fn selection(self) -> Option<Selection> {
        self.selection
    }

    pub fn zoom(self) -> Zoom {
        self.zoom
    }
}

/// Captured from the displayed synthetic revision.
#[derive(Clone, Debug)]
pub struct RevisionTarget(Arc<()>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditSample {
    Harbor,
    Recovered(RecoveredId),
}

pub(super) struct Reading {
    base: &'static str,
    sample: Option<EditSample>,
    edited: bool,
    selection: Option<Selection>,
    zoom: Zoom,
    revision: Option<RevisionTarget>,
}

impl Finder {
    /// Bind a workspace tab and restore its reading state in a fresh display.
    pub fn bind_reading(&mut self, document: Document, saved: Option<State>) -> Effect {
        let sample = (document.text == harbor_body()).then_some(EditSample::Harbor);
        self.bind_sample(document, saved, sample)
    }

    /// Bind an open row, including the independent history of a restored copy.
    pub fn bind_row_reading(&mut self, row: Row, saved: Option<State>) -> Effect {
        let document = row.find_document();
        if let DocumentId::Recovered(id) = row.id {
            self.bind_sample(document, saved, Some(EditSample::Recovered(id)))
        } else {
            self.bind_reading(document, saved)
        }
    }

    fn bind_sample(
        &mut self,
        document: Document,
        saved: Option<State>,
        sample: Option<EditSample>,
    ) -> Effect {
        self.bind(document);
        let saved = saved.filter(|state| {
            state.base == document.text
                && match (state.sample, sample) {
                    (Some(EditSample::Recovered(_)), _) | (_, Some(EditSample::Recovered(_))) => {
                        state.sample == sample
                    }
                    _ => true,
                }
        });
        if let Some(state) = saved {
            self.document.text = state.text();
        }
        self.reading = Some(Reading {
            base: document.text,
            sample,
            edited: saved.is_some_and(|state| state.edited),
            selection: saved.and_then(State::selection),
            zoom: saved.map_or_else(Zoom::default, State::zoom),
            revision: sample.map(|_| RevisionTarget(Arc::new(()))),
        });
        let mut effect = Effect::default();
        self.reveal(saved.map_or(0, State::anchor), &mut effect);
        self.edit_span = saved.and_then(|state| state.edit_start.map(|start| start..state.anchor));
        effect
    }

    /// Record the viewport and an independent directed text selection together.
    pub fn record_reading(
        &mut self,
        target: &ViewportTarget,
        anchor: usize,
        selection: Option<Selection>,
        zoom: Zoom,
    ) -> bool {
        if !self.take_viewport_report(target) {
            return false;
        }
        let Some(reading) = &mut self.reading else {
            return false;
        };
        let text = self.document.text;
        if !text.is_char_boundary(anchor)
            || selection.is_some_and(|selection| {
                !text.is_char_boundary(selection.anchor.byte)
                    || !text.is_char_boundary(selection.head.byte)
            })
        {
            return false;
        }
        reading.selection = selection;
        reading.zoom = zoom;
        self.record_position(anchor);
        true
    }

    /// Apply the sample edit and rerun the query. Harbor retains its toggle.
    pub fn simulate_edit(&mut self, target: &RevisionTarget) -> Option<Effect> {
        self.change_revision(target, false)
    }

    /// Undo the restored copy's edit back to its original unsaved draft text.
    pub fn undo_edit(&mut self, target: &RevisionTarget) -> Option<Effect> {
        self.change_revision(target, true)
    }

    fn change_revision(&mut self, target: &RevisionTarget, undo: bool) -> Option<Effect> {
        let reading = self.reading.as_mut()?;
        if !Arc::ptr_eq(&reading.revision.as_ref()?.0, &target.0) {
            return None;
        }
        let sample = reading.sample?;
        let (text, boundary) = match sample {
            EditSample::Harbor if !undo => {
                let text = if reading.edited {
                    reading.base
                } else {
                    HARBOR_EDITED
                };
                // Only complete unchanged paragraphs retain their source positions.
                let boundary = reading
                    .base
                    .split_inclusive("\n\n")
                    .zip(HARBOR_EDITED.split_inclusive("\n\n"))
                    .take_while(|(base, edited)| base == edited)
                    .map(|(paragraph, _)| paragraph.len())
                    .sum();
                (text, boundary)
            }
            EditSample::Recovered(id) if reading.edited == undo => {
                (id.text(!undo), reading.base.len())
            }
            _ => return None,
        };
        reading.revision = Some(RevisionTarget(Arc::new(())));
        reading.edited = !reading.edited;
        // A Find edit remains the reveal target when the panels reflow.
        let (anchor, span) = match sample {
            EditSample::Harbor if self.surface != Surface::Closed => {
                let word = if reading.edited { "gauge" } else { "marker" };
                let start = text.rfind(word).expect("changed Harbor word");
                let end = start + word.len();
                (end, Some(start..end))
            }
            EditSample::Recovered(_) if !undo && self.surface != Surface::Closed => {
                // The appended paragraph starts after the blank line.
                (boundary + "\n\n".len(), None)
            }
            _ => (self.anchor.min(boundary), None),
        };
        self.document.text = text;
        reading.selection = reading.selection.filter(|selection| {
            selection.anchor.byte <= boundary && selection.head.byte <= boundary
        });
        self.back = self.back.filter(|offset| *offset <= boundary);
        self.target = Target(Arc::new(()));
        self.requery();

        let mut effect = Effect::default();
        self.reveal(anchor, &mut effect);
        self.edit_span = span;
        Some(effect)
    }
}

impl View<'_> {
    /// The word to keep visible at the current edit anchor, without highlighting it.
    pub fn edit_span(&self) -> Option<std::ops::Range<usize>> {
        self.0.edit_span.clone()
    }

    pub fn reading_state(&self) -> State {
        let reading = self.0.reading.as_ref();
        State {
            base: reading.map_or(self.text(), |reading| reading.base),
            sample: reading.and_then(|reading| reading.sample),
            edited: reading.is_some_and(|reading| reading.edited),
            anchor: self.anchor(),
            edit_start: self.0.edit_span.as_ref().map(|span| span.start),
            selection: reading.and_then(|reading| reading.selection),
            zoom: reading.map_or_else(Zoom::default, |reading| reading.zoom),
        }
    }

    pub fn revision_target(&self) -> Option<RevisionTarget> {
        let reading = self.0.reading.as_ref()?;
        if reading.edited && matches!(reading.sample, Some(EditSample::Recovered(_))) {
            return None;
        }
        reading.revision.clone()
    }

    pub fn undo_target(&self) -> Option<RevisionTarget> {
        let reading = self.0.reading.as_ref()?;
        if reading.edited && matches!(reading.sample, Some(EditSample::Recovered(_))) {
            return reading.revision.clone();
        }
        None
    }
}

fn harbor_body() -> &'static str {
    use super::super::{documents::DocumentId, en::documents};
    documents::body(DocumentId::HarborNotes)
}

const HARBOR_EDITED: &str = concat!(
    "Harbor walk · December 12\n\n",
    "The wind eased before sunrise. Fifteen gulls gathered on the outer breakwater ",
    "and moved into the harbor as the tide turned.\n\n",
    "On the next walk, check the tide gauge beside the slipway before high tide."
);
