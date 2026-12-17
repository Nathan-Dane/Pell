use super::{Model, Presenter};
use crate::source::{Pane, Selection, Target};
use crate::{EditIntent, SAMPLE, SAMPLE_LIMIT, dispatch, en, sample_text};
use pell_actions::{Rejection, Session, Snapshot};
use std::sync::Arc;

pub(super) struct Sample {
    pub session: Session,
    pane: Pane,
    // A queued selection needs the same freshness check as a replacement.
    // Leaving Source retires the handle even if nothing else changed.
    active: Option<Arc<Target>>,
    message: Option<&'static str>,
}

/// Capture when queuing input. Read again after each edit or selection change,
/// independently of the last rendered presentation.
#[derive(Clone)]
pub struct SourceInput {
    pub text: String,
    pub selection: Selection,
    target: Arc<Target>,
}

impl Presenter {
    /// This projection is specific to the bundled fixture.
    pub fn sample(session: Session) -> Self {
        assert!(
            sample_text(&session).as_deref() == Ok(SAMPLE)
                && !session.document().can_undo()
                && !session.document().can_redo(),
            "expected a fresh sample session"
        );
        Self(Model::Sample(Box::new(Sample {
            pane: Pane::new(&session),
            session,
            active: None,
            message: None,
        })))
    }

    pub fn source_input(&self) -> Option<SourceInput> {
        let Model::Sample(sample) = &self.0 else {
            return None;
        };
        Some(SourceInput {
            target: sample.active.clone()?,
            text: sample.text(),
            selection: sample.pane.selection(),
        })
    }

    fn checked_sample(&mut self, input: &SourceInput) -> Result<&mut Sample, Rejection> {
        let Model::Sample(sample) = &mut self.0 else {
            return Err(Rejection::Stale);
        };
        let active = sample.active.as_ref().ok_or(Rejection::Stale)?;
        if !Arc::ptr_eq(active, &input.target) {
            return Err(Rejection::Stale);
        }
        Ok(sample)
    }

    pub fn select_source(
        &mut self,
        input: &SourceInput,
        selection: Selection,
    ) -> Result<(), Rejection> {
        let sample = self.checked_sample(input)?;
        let before = sample.pane.selection();
        sample.pane.select(&sample.session, selection)?;
        if sample.pane.selection() != before {
            sample.refresh_target();
        }
        sample.message = None;
        Ok(())
    }

    /// Insert at the caret or replace the directed selection as one edit.
    pub fn replace_source(&mut self, input: &SourceInput, value: &str) -> Result<(), Rejection> {
        let sample = self.checked_sample(input)?;
        let selection = sample.pane.selection();
        let removed = selection.anchor.byte.abs_diff(selection.head.byte);
        let retained = sample.session.document().content().len_bytes() - removed;
        if value.len() > SAMPLE_LIMIT - retained {
            sample.message = Some(en::TOO_LONG);
            return Err(Rejection::InvalidRange);
        }
        let outcome = sample
            .pane
            .replace(&mut sample.session, &input.target, value)?;
        if outcome.delta().is_some() {
            sample.refresh_target();
        }
        sample.message = None;
        Ok(())
    }
}

impl Sample {
    pub fn text(&self) -> String {
        sample_text(&self.session).expect("sample edits respect the size limit")
    }

    pub fn in_source(&self) -> bool {
        self.active.is_some()
    }

    fn refresh_target(&mut self) {
        self.active = Some(Arc::new(self.pane.target()));
    }

    pub fn switch(&mut self, source: bool) {
        if source == self.in_source() {
            return;
        }
        if source {
            self.refresh_target();
        } else if note_available(&self.text()) {
            self.active = None;
        }
        self.message = None;
    }

    pub fn edit(&mut self, snapshot: Snapshot, edit: EditIntent) {
        let Ok(outcome) = dispatch(&mut self.session, snapshot, edit) else {
            self.message = Some(en::CONFLICT);
            return;
        };
        self.pane
            .observe(&outcome)
            .expect("sample delivers each external edit in order");
        if self.in_source() {
            self.refresh_target();
        } else if !note_available(&self.text()) {
            self.switch(true);
        }
        self.message = None;
    }

    pub fn status(&self, available: bool) -> &'static str {
        self.message.unwrap_or(if available {
            en::SAMPLE
        } else {
            en::SOURCE_ONLY
        })
    }
}

// Keep every fixture byte, including line endings, except task markers.
pub(super) fn note_available(mut text: &str) -> bool {
    for line in SAMPLE.split_inclusive('\n') {
        if let Some(rest) = text.strip_prefix(line) {
            text = rest;
        } else if let Some(rest) = line
            .strip_prefix("- [ ] ")
            .and_then(|label| text.strip_prefix("- [x] ")?.strip_prefix(label))
        {
            text = rest;
        } else {
            return false;
        }
    }
    text.is_empty()
}
