use super::{CommandError, Presenter, Rejection, SourceCapture, en};
use crate::source::Target;
use pell_navigation::grapheme;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCommand {
    Copy,
    Cut,
    Paste,
}

/// A single-use capability tied to the exact pane, revision and selection.
pub struct ClipboardRequest {
    target: Arc<Target>,
    write: Option<String>,
    command: ClipboardCommand,
    limit: usize,
}

impl ClipboardRequest {
    pub fn write(&self) -> Option<&str> {
        self.write.as_deref()
    }

    pub fn byte_limit(&self) -> usize {
        self.limit
    }
}

pub enum ClipboardReply {
    Read(String),
    /// The platform confirmed publication and read back this text under the same ownership.
    Written(String),
    TooLarge,
    Failed,
    Unavailable,
    Busy,
}

fn ambiguous(text: &str) -> bool {
    text.is_empty() || text.contains(char::REPLACEMENT_CHARACTER)
}

impl Presenter {
    pub fn begin_clipboard(
        &mut self,
        input: &SourceCapture,
        command: ClipboardCommand,
    ) -> Result<Option<ClipboardRequest>, CommandError> {
        let editor = self.checked_editor(input)?;
        if editor.pane.composition.is_some() {
            return Err(CommandError::Composing);
        }
        let selection = editor.pane.source.selection();
        let start = selection.anchor.byte;
        let end = selection.head.byte;
        if start == end && command != ClipboardCommand::Paste {
            return Ok(None);
        }
        let text = editor.session.actions.document().content();
        let limit = editor.session.limit();
        if !grapheme::is_boundary(text, start, limit)?
            || (start != end && !grapheme::is_boundary(text, end, limit)?)
        {
            editor.pane.message = Some(en::PARTIAL_CHARACTER);
            return Err(CommandError::PartialGrapheme);
        }
        // Never trust the caller's public display fields as clipboard data.
        let range = selection.range();
        let retained = text.len_bytes() - range.len();
        let write = if command == ClipboardCommand::Paste {
            None
        } else {
            let mut value = String::with_capacity(range.len());
            value.extend(text.chunks(range)?);
            if ambiguous(&value) || value.contains('\0') {
                editor.pane.message = Some(en::COPY_FAILED);
                return Err(Rejection::InvalidRange.into());
            }
            Some(value)
        };
        Ok(Some(ClipboardRequest {
            target: input.target.clone(),
            write,
            command,
            limit: limit - retained,
        }))
    }

    pub fn finish_clipboard(
        &mut self,
        request: ClipboardRequest,
        reply: ClipboardReply,
    ) -> Result<(), CommandError> {
        use ClipboardReply::*;
        let editor = self.checked_target(&request.target)?;
        if editor.pane.composition.is_some() {
            return Err(CommandError::Composing);
        }
        let error = match (request.command, reply) {
            (_, Busy) => en::CLIPBOARD_BUSY,
            (_, Unavailable) => en::CLIPBOARD_UNAVAILABLE,
            // Oversized replies go through admission even if the transfer is ambiguous.
            (ClipboardCommand::Paste, Read(value))
                if value.len() > request.limit || !ambiguous(&value) =>
            {
                return self
                    .commit_source(&request.target, None, &value)
                    .map_err(Into::into);
            }
            (ClipboardCommand::Paste, TooLarge) => {
                editor.pane.message = Some(editor.session.limit_message());
                return Err(Rejection::TooLarge.into());
            }
            (ClipboardCommand::Paste, _) => en::PASTE_FAILED,
            (command, Written(value)) if request.write() == Some(value.as_str()) => {
                editor.pane.message = None;
                if command == ClipboardCommand::Cut {
                    self.commit_source(&request.target, None, "")?;
                }
                return Ok(());
            }
            _ => en::COPY_FAILED,
        };
        editor.pane.message = Some(error);
        Err(Rejection::InvalidRange.into())
    }
}
