use super::{CommandError, Presenter, Rejection, SourceInput, en};
use crate::SAMPLE_LIMIT;
use pell_navigation::grapheme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCommand {
    Copy,
    Cut,
    Paste,
}

pub enum ClipboardEffect<'a> {
    WriteAndRead(&'a str),
    Read,
}

impl Presenter {
    /// The kit performs one synchronous exchange while the presenter holds
    /// exclusive access to the pane. Only exact readback authorizes a cut.
    pub fn source_clipboard(
        &mut self,
        input: &SourceInput,
        command: ClipboardCommand,
        exchange: impl FnOnce(ClipboardEffect<'_>) -> Option<String>,
    ) -> Result<(), CommandError> {
        let sample = self.checked_sample(input)?;
        if sample.composition.is_some() {
            return Err(CommandError::Composing);
        }
        // A scalar edit can join two characters across the caret. Validate
        // the live endpoints before reading or overwriting the clipboard.
        let selection = sample.pane.selection();
        let start = selection.anchor.byte;
        let end = selection.head.byte;
        if start == end && command != ClipboardCommand::Paste {
            return Ok(());
        }
        let text = sample.session.document().content();
        if !grapheme::is_boundary(text, start, SAMPLE_LIMIT)?
            || (start != end && !grapheme::is_boundary(text, end, SAMPLE_LIMIT)?)
        {
            sample.message = Some(en::PARTIAL_CHARACTER);
            return Err(CommandError::PartialGrapheme);
        }
        match command {
            ClipboardCommand::Copy | ClipboardCommand::Cut => {
                // Public projection fields are display data, never authority.
                let live = sample.input().ok_or(Rejection::Stale)?;
                let selected = &live.text[live.selected()];
                if selected.contains(['\0', char::REPLACEMENT_CHARACTER])
                    || exchange(ClipboardEffect::WriteAndRead(selected)).as_deref()
                        != Some(selected)
                {
                    sample.message = Some(en::COPY_FAILED);
                    return Err(Rejection::InvalidRange.into());
                }
                sample.message = None;
                if command == ClipboardCommand::Cut {
                    self.replace_source(input, "")?;
                }
            }
            ClipboardCommand::Paste => {
                let Some(text) = exchange(ClipboardEffect::Read) else {
                    sample.message = Some(en::PASTE_FAILED);
                    return Err(Rejection::InvalidRange.into());
                };
                // Check length before scanning external text. The replacement
                // path also accounts for bytes retained outside the selection.
                if text.len() > SAMPLE_LIMIT {
                    sample.message = Some(en::TOO_LONG);
                    return Err(Rejection::InvalidRange.into());
                }
                // GPUI may decode malformed native text with U+FFFD. It
                // cannot distinguish those substitutions from a literal one.
                if text.is_empty() || text.contains(['\0', char::REPLACEMENT_CHARACTER]) {
                    sample.message = Some(en::PASTE_FAILED);
                    return Err(Rejection::InvalidRange.into());
                }
                self.replace_source(input, &text)?;
            }
        }
        Ok(())
    }
}
