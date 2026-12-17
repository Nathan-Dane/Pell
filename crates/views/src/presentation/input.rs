use super::{
    Affinity, Anchor, CommandError, Direction, EditIntent, Model, Presenter, Rejection, Sample,
    Selection, en, sample::Mark,
};
use crate::{SAMPLE_LIMIT, source::Target};
use std::{ops::Range, sync::Arc};

/// Capture when queuing input. Read again for every event, even before repaint.
/// All byte offsets refer to the displayed text including any transient mark.
#[derive(Clone)]
pub struct SourceInput {
    pub label: &'static str,
    pub text: String,
    pub selection: Selection,
    pub marked: Option<Range<usize>>,
    target: Arc<Target>,
}

pub enum SourceCommand {
    SelectAll,
    Move(Direction, bool),
    Delete(Direction),
    Newline,
    Undo,
    Redo,
}

fn anchor(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Affinity::After,
    }
}

fn bytes(text: &str, range: Range<usize>) -> Result<Range<usize>, Rejection> {
    let offset = |mut units: usize| {
        for (i, ch) in text.char_indices() {
            if units == 0 {
                return Some(i);
            }
            units = units.checked_sub(ch.len_utf16())?;
        }
        (units == 0).then_some(text.len())
    };
    if range.start > range.end {
        return Err(Rejection::InvalidRange);
    }
    Ok(offset(range.start).ok_or(Rejection::InvalidRange)?
        ..offset(range.end).ok_or(Rejection::InvalidRange)?)
}

impl SourceInput {
    pub fn byte_range(&self, utf16: Range<usize>) -> Option<Range<usize>> {
        bytes(&self.text, utf16).ok()
    }

    pub fn utf16_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        let start = self.text.get(..range.start)?.encode_utf16().count();
        Some(start..start + self.text.get(range)?.encode_utf16().count())
    }

    pub fn selected(&self) -> Range<usize> {
        let a = self.selection.anchor.byte;
        let b = self.selection.head.byte;
        a.min(b)..a.max(b)
    }
}

impl Sample {
    pub(super) fn input(&self) -> Option<SourceInput> {
        let target = self.active.clone()?;
        let mut text = self.text();
        let mut selection = self.pane.selection();
        let marked = self.pane.preedit(&self.session).map(|mark| {
            let a = selection.anchor.byte;
            let b = selection.head.byte;
            let start = a.min(b);
            text.replace_range(start..a.max(b), mark.text());
            selection = mark.selection();
            selection.anchor.byte += start;
            selection.head.byte += start;
            start..start + mark.text().len()
        });
        Some(SourceInput {
            label: en::EDITOR,
            target,
            text,
            selection,
            marked,
        })
    }

    fn finish_input(&mut self) {
        self.refresh_target();
        self.message = None;
    }

    // Validate before moving the selection or starting a composition. A native
    // update may replace the whole mark, never retarget an existing composition.
    fn replacement(
        &mut self,
        utf16: Option<Range<usize>>,
        value: &str,
    ) -> Result<Selection, Rejection> {
        let mut selection = self.pane.selection();
        if let Some(utf16) = utf16 {
            let current = self.input().ok_or(Rejection::Stale)?;
            let range = bytes(&current.text, utf16)?;
            if let Some(mark) = current.marked {
                if range != mark {
                    return Err(Rejection::InvalidRange);
                }
            } else if range != current.selected() {
                selection = Selection {
                    anchor: anchor(range.start),
                    head: anchor(range.end),
                };
            }
        }
        let removed = selection.anchor.byte.abs_diff(selection.head.byte);
        let retained = self.session.document().content().len_bytes() - removed;
        if value.len() > SAMPLE_LIMIT - retained {
            self.message = Some(en::TOO_LONG);
            return Err(Rejection::InvalidRange);
        }
        Ok(selection)
    }
}

impl Presenter {
    pub fn source_input(&self) -> Option<SourceInput> {
        let Model::Sample(sample) = &self.0 else {
            return None;
        };
        sample.input()
    }

    pub(super) fn checked_sample(&mut self, input: &SourceInput) -> Result<&mut Sample, Rejection> {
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
        if let Some(composition) = &sample.composition {
            let current = sample.input().ok_or(Rejection::Stale)?;
            let mark = current.marked.ok_or(Rejection::Stale)?;
            let relative = |mut a: Anchor| {
                a.byte = a
                    .byte
                    .checked_sub(mark.start)
                    .ok_or(Rejection::InvalidRange)?;
                Ok::<_, Rejection>(a)
            };
            let relative = Selection {
                anchor: relative(selection.anchor)?,
                head: relative(selection.head)?,
            };
            sample.pane.update_composition(
                &sample.session,
                &composition.handle,
                &current.text[mark],
                relative,
            )?;
        } else {
            sample.pane.select(&sample.session, selection)?;
        }
        sample.finish_input();
        Ok(())
    }

    pub fn source_command(
        &mut self,
        input: &SourceInput,
        command: SourceCommand,
    ) -> Result<(), CommandError> {
        let sample = self.checked_sample(input)?;
        if sample.composition.is_some() {
            return Err(CommandError::Composing);
        }
        match command {
            SourceCommand::SelectAll => {
                let selection = Selection {
                    anchor: anchor(0),
                    head: anchor(sample.session.document().content().len_bytes()),
                };
                sample.pane.select(&sample.session, selection)?;
            }
            SourceCommand::Move(direction, extend) => sample.pane.move_grapheme(
                &sample.session,
                &input.target,
                direction,
                extend,
                SAMPLE_LIMIT,
            )?,
            SourceCommand::Delete(direction) => {
                sample.pane.delete_grapheme(
                    &mut sample.session,
                    &input.target,
                    direction,
                    SAMPLE_LIMIT,
                )?;
            }
            SourceCommand::Newline => return self.replace_source(input, "\n").map_err(Into::into),
            SourceCommand::Undo => {
                return sample
                    .edit(sample.session.snapshot(), EditIntent::Undo)
                    .map_err(Into::into);
            }
            SourceCommand::Redo => {
                return sample
                    .edit(sample.session.snapshot(), EditIntent::Redo)
                    .map_err(Into::into);
            }
        }
        sample.finish_input();
        Ok(())
    }

    /// Retire callbacks even if focus changed without a mark or a document edit.
    pub fn cancel_source(&mut self, input: &SourceInput) -> Result<(), Rejection> {
        let sample = self.checked_sample(input)?;
        sample.cancel_mark();
        sample.refresh_target();
        Ok(())
    }

    /// Replacement coordinates are UTF-16 in the projection. Selection is
    /// relative to the incoming mark, including on subsequent updates.
    pub fn mark_source(
        &mut self,
        input: &SourceInput,
        range: Option<Range<usize>>,
        value: &str,
        selected: Option<Range<usize>>,
    ) -> Result<(), Rejection> {
        let sample = self.checked_sample(input)?;
        let selection = sample.replacement(range, value)?;
        let local = match selected {
            Some(range) => bytes(value, range)?,
            None => value.len()..value.len(),
        };
        if value.is_empty() {
            return self.cancel_source(input);
        }
        if sample.composition.is_none() {
            let original = sample.pane.selection();
            sample.pane.select(&sample.session, selection)?;
            let handle = sample
                .pane
                .begin_composition(&sample.session, &sample.pane.target())?;
            sample.composition = Some(Mark { handle, original });
        }
        sample.pane.update_composition(
            &sample.session,
            &sample.composition.as_ref().ok_or(Rejection::Stale)?.handle,
            value,
            Selection {
                anchor: anchor(local.start),
                head: anchor(local.end),
            },
        )?;
        sample.finish_input();
        Ok(())
    }

    /// Unmark accepts the live preedit. A previous explicit result has already
    /// retired it, so a following unmark cannot submit the text twice.
    pub fn unmark_source(&mut self, input: &SourceInput) -> Result<(), Rejection> {
        let sample = self.checked_sample(input)?;
        let Some(mark) = sample.pane.preedit(&sample.session) else {
            return Ok(());
        };
        let value = mark.text().to_owned();
        self.commit_source(input, None, &value)
    }

    /// Native empty results can mean IME cancellation even without a mark.
    /// Deletion uses an explicit command.
    pub fn insert_source(
        &mut self,
        input: &SourceInput,
        range: Option<Range<usize>>,
        value: &str,
    ) -> Result<(), Rejection> {
        if value.is_empty() {
            let sample = self.checked_sample(input)?;
            let result = sample.replacement(range, value);
            sample.cancel_mark();
            sample.refresh_target();
            return result.map(|_| ());
        }
        self.commit_source(input, range, value)
    }

    pub fn replace_source(&mut self, input: &SourceInput, value: &str) -> Result<(), Rejection> {
        self.commit_source(input, None, value)
    }

    fn commit_source(
        &mut self,
        input: &SourceInput,
        range: Option<Range<usize>>,
        value: &str,
    ) -> Result<(), Rejection> {
        let sample = self.checked_sample(input)?;
        // Unlike a malformed preedit update, a refused terminal result ends
        // the composition. Never leave rejected text available to unmark.
        let selection = match sample.replacement(range, value) {
            Ok(selection) => selection,
            Err(error) => {
                if sample.composition.is_some() {
                    sample.cancel_mark();
                    sample.refresh_target();
                }
                return Err(error);
            }
        };
        let original = sample
            .composition
            .as_ref()
            .map_or(sample.pane.selection(), |mark| mark.original);
        let result = if let Some(mark) = &sample.composition {
            sample
                .pane
                .commit_composition(&mut sample.session, &mark.handle, value)
        } else {
            sample.pane.select(&sample.session, selection)?;
            sample
                .pane
                .replace(&mut sample.session, &sample.pane.target(), value)
        };
        if result.is_err() {
            sample.cancel_mark();
        } else {
            sample.composition = None;
        }
        if !result
            .as_ref()
            .is_ok_and(|outcome| outcome.delta().is_some())
        {
            sample.pane.select(&sample.session, original)?;
        }
        sample.finish_input();
        result.map(|_| ())
    }
}
