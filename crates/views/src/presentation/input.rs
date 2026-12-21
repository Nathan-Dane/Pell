use super::{
    Affinity, Anchor, CommandError, Direction, EditIntent, Editor, Model, Presenter, Rejection,
    Selection, editor::Mark, en,
};
use crate::source::Target;
use pell_actions::{Delta, HistoryCommand};
use pell_navigation::{lines, utf16::IndexedText};
use std::{ops::Range, sync::Arc};

mod window;
pub use window::SourceWindow;

/// Full text for layout and native queries. Use [Presenter::source_capture]
/// for commands. Read again for every event, even before repaint.
/// Selection and mark offsets include transient text. The viewport always
/// refers to committed UTF-8 bytes.
#[derive(Clone)]
pub struct SourceInput {
    pub label: &'static str,
    pub viewport: super::Viewport,
    pub binding: super::SourceBinding,
    pub text: String,
    pub selection: Selection,
    pub marked: Option<Range<usize>>,
    capture: SourceCapture,
}

// The full projection carries the same immutable command authority. Its public
// display fields may be modified by the caller without retargeting an edit.
impl std::ops::Deref for SourceInput {
    type Target = SourceCapture;

    fn deref(&self) -> &SourceCapture {
        &self.capture
    }
}

/// A single event's pane target and visible state, without committed text.
#[derive(Clone)]
pub struct SourceCapture {
    pub(super) target: Arc<Target>,
    binding: super::SourceBinding,
    label: &'static str,
    viewport: super::Viewport,
    selection: Selection,
    // Committed bytes covered by the mark, and their visible replacement.
    mark: Option<(Range<usize>, Arc<IndexedText>)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceChange {
    Unchanged,
    Selection,
    Text,
}

impl SourceCapture {
    pub fn binding(&self) -> super::SourceBinding {
        self.binding
    }

    pub fn label(&self) -> &'static str {
        self.label
    }

    /// Selected UTF-8 bytes in the visible text, including preedit.
    pub fn selected(&self) -> Range<usize> {
        self.selection.range()
    }

    /// Visible UTF-8 bytes of the mark, which may differ from the covered bytes.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.mark
            .as_ref()
            .map(|(range, value)| range.start..range.start + value.as_str().len())
    }

    pub fn viewport(&self) -> super::Viewport {
        self.viewport
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn is_marked(&self) -> bool {
        self.mark.is_some()
    }

    /// Target retirement and viewport changes alone do not change native text.
    pub fn change_from(&self, before: &Self) -> SourceChange {
        if self.binding.snapshot() != before.binding.snapshot() || self.mark != before.mark {
            SourceChange::Text
        } else if self.selection != before.selection {
            SourceChange::Selection
        } else {
            SourceChange::Unchanged
        }
    }
}

pub enum SourceCommand {
    SelectAll,
    LineEdge(Direction, bool),
    DocumentEdge(Direction, bool),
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
        self.selection.range()
    }
}

impl Editor {
    fn check_target(&self, target: &Arc<Target>) -> Result<(), Rejection> {
        let active = self.pane.active.as_ref().ok_or(Rejection::Stale)?;
        if !Arc::ptr_eq(active, target)
            || self.pane.source.selection_target().0 != self.session.actions.snapshot()
        {
            return Err(Rejection::Stale);
        }
        Ok(())
    }

    fn capture(&self) -> Option<SourceCapture> {
        let target = self.pane.active.clone()?;
        let actions = &self.session.actions;
        let viewport = self.pane.source.viewport(actions).ok()?;
        let mut selection = self.pane.source.selection();
        let mark = self.pane.source.preedit(actions).map(|mark| {
            let range = selection.range();
            selection = mark.selection();
            selection.anchor.byte += range.start;
            selection.head.byte += range.start;
            (range, mark.shared_text().clone())
        });
        Some(SourceCapture {
            target,
            binding: super::SourceBinding::new(self.view_target()),
            label: if self.session.saved.is_some() {
                en::SAVED_EDITOR
            } else if self.session.is_untitled() {
                en::DRAFT_EDITOR
            } else if self.session.source_only() {
                en::COPY_EDITOR
            } else {
                en::EDITOR
            },
            viewport,
            selection,
            mark,
        })
    }

    pub(super) fn input(&self) -> Option<SourceInput> {
        let capture = self.capture()?;
        let mut text = self.session.text();
        if let Some((range, value)) = &capture.mark {
            text.replace_range(range.clone(), value.as_str());
        }
        Some(SourceInput {
            viewport: capture.viewport,
            selection: capture.selection,
            binding: capture.binding,
            label: capture.label,
            marked: capture.marked(),
            capture,
            text,
        })
    }

    fn committed_range(&self, utf16: Range<usize>) -> Result<Range<usize>, Rejection> {
        if utf16.start > utf16.end {
            return Err(Rejection::InvalidRange);
        }
        let text = self.session.actions.document().content();
        let start = text.utf16_to_byte(utf16.start)?;
        let end = if utf16.start == utf16.end {
            start
        } else {
            text.utf16_to_byte(utf16.end)?
        };
        Ok(start..end)
    }

    // Validate before moving the selection or starting a composition. A native
    // update may replace the whole mark, never retarget an existing composition.
    fn replacement(
        &mut self,
        utf16: Option<Range<usize>>,
        value: &str,
    ) -> Result<Selection, Rejection> {
        let mut selection = self.pane.source.selection();
        if let Some(utf16) = utf16 {
            if let Some(mark) = self.pane.source.preedit(&self.session.actions) {
                // Only the prefix has the same offsets in both projections.
                let text = self.session.actions.document().content();
                let start = text.byte_to_utf16(selection.range().start)?;
                if utf16 != (start..start + mark.shared_text().len_utf16()) {
                    return Err(Rejection::InvalidRange);
                }
            } else {
                let range = self.committed_range(utf16)?;
                if range != selection.range() {
                    selection = Selection {
                        anchor: anchor(range.start),
                        head: anchor(range.end),
                    };
                }
            }
        }
        let (snapshot, _) = self.pane.source.selection_target();
        if let Err(error) = self
            .session
            .actions
            .check_replace(snapshot, selection.range(), value)
        {
            self.report_edit_failure(error);
            return Err(error);
        }
        Ok(selection)
    }
}

impl Presenter {
    /// Capture the current source for one command, even before the next paint.
    /// The target expires on selection, composition, focus or document changes.
    pub fn source_capture(&self) -> Option<SourceCapture> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        editor.capture()
    }

    pub fn source_input(&self) -> Option<SourceInput> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        editor.input()
    }

    /// One replacement in projected UTF-8 bytes, including transient marked text.
    /// Only `current` must be live. Return None if the captures cannot establish
    /// a single change on the same binding.
    pub fn source_splice(&self, before: &SourceCapture, current: &SourceCapture) -> Option<Delta> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        editor.check_target(&current.target).ok()?;
        if !current.binding.same_binding(before.binding) {
            return None;
        }

        let from = before.binding.snapshot();
        let to = current.binding.snapshot();
        if from == to {
            // Both projections must replace the same committed interval.
            // Selection-only changes reuse the mark's shared text.
            let covered = match (&before.mark, &current.mark) {
                (None, Some((range, _))) | (Some((range, _)), None) => range,
                (Some((a, old)), Some((b, new))) if a == b && !Arc::ptr_eq(old, new) => a,
                _ => return None,
            };
            return Some(Delta {
                old: before.marked().unwrap_or_else(|| covered.clone()),
                new: current.marked().unwrap_or_else(|| covered.clone()),
            });
        }

        // A commit replaces the visible mark only if the underlying edit
        // covers exactly its committed bytes. A new overlay is a second change.
        if current.is_marked() {
            return None;
        }
        let delta = editor.pane.source.delta_between(from, to)?;
        match &before.mark {
            None => Some(delta.clone()),
            Some((covered, _)) if *covered == delta.old => Some(Delta {
                old: before.marked()?,
                new: delta.new.clone(),
            }),
            _ => None,
        }
    }

    pub(super) fn checked_editor(
        &mut self,
        input: &SourceCapture,
    ) -> Result<&mut Editor, Rejection> {
        self.checked_target(&input.target)
    }

    pub(super) fn checked_target(
        &mut self,
        target: &Arc<Target>,
    ) -> Result<&mut Editor, Rejection> {
        let Model::Editor(editor) = &mut self.0 else {
            return Err(Rejection::Stale);
        };
        editor.check_target(target)?;
        Ok(editor)
    }

    /// Native selection coordinates include preedit. A live mark confines
    /// both endpoints to the mark itself.
    pub fn select_source_utf16(
        &mut self,
        input: &SourceCapture,
        utf16: Range<usize>,
    ) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        let range = if let Some((covered, mark)) = &input.mark {
            let prefix = editor
                .session
                .actions
                .document()
                .content()
                .byte_to_utf16(covered.start)?;
            let local = |offset: usize| offset.checked_sub(prefix).ok_or(Rejection::InvalidRange);
            let range = mark.byte_range(local(utf16.start)?..local(utf16.end)?)?;
            covered.start + range.start..covered.start + range.end
        } else {
            editor.committed_range(utf16)?
        };
        self.select_source(
            input,
            Selection {
                anchor: anchor(range.start),
                head: anchor(range.end),
            },
        )
    }

    pub fn select_source(
        &mut self,
        input: &SourceCapture,
        selection: Selection,
    ) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        if let Some(composition) = &editor.pane.composition {
            let (covered, text) = input.mark.as_ref().ok_or(Rejection::Stale)?;
            let relative = |mut a: Anchor| {
                a.byte = a
                    .byte
                    .checked_sub(covered.start)
                    .ok_or(Rejection::InvalidRange)?;
                Ok::<_, Rejection>(a)
            };
            let relative = Selection {
                anchor: relative(selection.anchor)?,
                head: relative(selection.head)?,
            };
            editor.pane.source.update_composition(
                &editor.session.actions,
                &composition.handle,
                text.as_str(),
                relative,
            )?;
        } else {
            editor
                .pane
                .source
                .select(&editor.session.actions, selection)?;
        }
        editor.pane.finish_input();
        Ok(())
    }

    pub fn source_command(
        &mut self,
        input: &SourceCapture,
        command: SourceCommand,
    ) -> Result<(), CommandError> {
        let editor = self.checked_editor(input)?;
        if editor.pane.composition.is_some() {
            return Err(CommandError::Composing);
        }
        let limit = editor.session.limit();
        match command {
            SourceCommand::SelectAll => {
                let selection = Selection {
                    anchor: anchor(0),
                    head: anchor(editor.session.actions.document().content().len_bytes()),
                };
                editor
                    .pane
                    .source
                    .select(&editor.session.actions, selection)?;
            }
            SourceCommand::LineEdge(direction, extend)
            | SourceCommand::DocumentEdge(direction, extend) => {
                let current = editor.pane.source.selection();
                let text = editor.session.actions.document().content();
                let line = matches!(command, SourceCommand::LineEdge(..));
                let head = anchor(match (line, direction) {
                    (true, Direction::Previous) => lines::start(text, current.head.byte)?,
                    (true, Direction::Next) => lines::end(text, current.head.byte)?,
                    (false, Direction::Previous) => 0,
                    (false, Direction::Next) => text.len_bytes(),
                });
                let anchor = if extend { current.anchor } else { head };
                editor
                    .pane
                    .source
                    .select(&editor.session.actions, Selection { anchor, head })?;
            }
            SourceCommand::Move(direction, extend) => editor.pane.source.move_grapheme(
                &editor.session.actions,
                &input.target,
                direction,
                extend,
                limit,
            )?,
            SourceCommand::Delete(direction) => {
                editor
                    .pane
                    .source
                    .delete_grapheme(&mut editor.session.actions, &input.target, direction, limit)
                    .inspect_err(|error| {
                        if let CommandError::Rejected(reason) = error {
                            editor.report_edit_failure(*reason);
                        }
                    })?;
            }
            SourceCommand::Newline => {
                let newline = editor.session.newline();
                return self.replace_source(input, newline).map_err(Into::into);
            }
            SourceCommand::Undo | SourceCommand::Redo => {
                if editor.close.is_some() {
                    return Err(Rejection::Stale.into());
                }
                let history = if matches!(command, SourceCommand::Undo) {
                    HistoryCommand::Undo
                } else {
                    HistoryCommand::Redo
                };
                editor
                    .edit(editor.edit_target(), EditIntent::History(history))
                    .inspect_err(|&error| editor.report_edit_failure(error))?;
                return Ok(());
            }
        }
        editor.pane.finish_input();
        Ok(())
    }

    /// Retire callbacks even if focus changed without a mark or a document edit.
    pub fn cancel_source(&mut self, input: &SourceCapture) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        editor.cancel_mark();
        editor.pane.refresh_target();
        Ok(())
    }

    /// Replacement coordinates are UTF-16 in the projection. Selection is
    /// relative to the incoming mark, including on subsequent updates.
    pub fn mark_source(
        &mut self,
        input: &SourceCapture,
        range: Option<Range<usize>>,
        value: &str,
        selected: Option<Range<usize>>,
    ) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        let selection = editor.replacement(range, value)?;
        let local = match selected {
            Some(range) => bytes(value, range)?,
            None => value.len()..value.len(),
        };
        if value.is_empty() {
            return self.cancel_source(input);
        }
        let pane = &mut editor.pane;
        let actions = &editor.session.actions;
        if pane.composition.is_none() {
            let original = pane.source.selection();
            pane.source.select(actions, selection)?;
            let handle = pane
                .source
                .begin_composition(actions, &pane.source.target())?;
            pane.composition = Some(Mark { handle, original });
        }
        pane.source.update_composition(
            actions,
            &pane.composition.as_ref().ok_or(Rejection::Stale)?.handle,
            value,
            Selection {
                anchor: anchor(local.start),
                head: anchor(local.end),
            },
        )?;
        pane.finish_input();
        Ok(())
    }

    /// Unmark accepts the live preedit. A previous explicit result has already
    /// retired it, so a following unmark cannot submit the text twice.
    pub fn unmark_source(&mut self, input: &SourceCapture) -> Result<(), Rejection> {
        let Some((_, value)) = &input.mark else {
            self.checked_editor(input)?;
            return Ok(());
        };
        self.commit_source(&input.target, None, value.as_str())
    }

    /// Native empty results can mean IME cancellation even without a mark.
    /// Deletion uses an explicit command.
    pub fn insert_source(
        &mut self,
        input: &SourceCapture,
        range: Option<Range<usize>>,
        value: &str,
    ) -> Result<(), Rejection> {
        if value.is_empty() {
            let editor = self.checked_editor(input)?;
            let result = editor.replacement(range, value);
            editor.cancel_mark();
            editor.pane.refresh_target();
            return result.map(|_| ());
        }
        self.commit_source(&input.target, range, value)
    }

    pub fn replace_source(&mut self, input: &SourceCapture, value: &str) -> Result<(), Rejection> {
        self.commit_source(&input.target, None, value)
    }

    pub(super) fn commit_source(
        &mut self,
        target: &Arc<Target>,
        range: Option<Range<usize>>,
        value: &str,
    ) -> Result<(), Rejection> {
        let editor = self.checked_target(target)?;
        // Unlike a malformed preedit update, a refused terminal result ends
        // the composition. Never leave rejected text available to unmark.
        let selection = match editor.replacement(range, value) {
            Ok(selection) => selection,
            Err(error) => {
                if editor.pane.composition.is_some() {
                    editor.cancel_mark();
                    editor.pane.refresh_target();
                }
                return Err(error);
            }
        };
        let pane = &mut editor.pane;
        let actions = &mut editor.session.actions;
        let original = pane.original_selection();
        let result = if let Some(mark) = &pane.composition {
            pane.source.commit_composition(actions, &mark.handle, value)
        } else {
            pane.source.select(actions, selection)?;
            pane.source.replace(actions, &pane.source.target(), value)
        };
        if result.is_err() {
            editor.cancel_mark();
        } else {
            editor.pane.composition = None;
        }
        if !result
            .as_ref()
            .is_ok_and(|outcome| outcome.delta().is_some())
        {
            editor
                .pane
                .source
                .select(&editor.session.actions, original)?;
        }
        editor.pane.finish_input();
        result
            .inspect_err(|&error| editor.report_edit_failure(error))
            .map(|_| ())
    }
}
