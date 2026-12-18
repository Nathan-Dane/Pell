use super::{CommandError, Presenter, Rejection, SourceInput, en};
use pell_navigation::grapheme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCommand {
    Copy,
    Cut,
    Paste,
}

/// A single-use capability tied to the exact pane, revision and selection.
pub struct ClipboardRequest {
    input: SourceInput,
    command: ClipboardCommand,
    limit: usize,
}

impl ClipboardRequest {
    pub fn write(&self) -> Option<&str> {
        (self.command != ClipboardCommand::Paste).then(|| &self.input.text[self.input.selected()])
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
        input: &SourceInput,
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
        let input = editor.input().ok_or(Rejection::Stale)?;
        let retained = text.len_bytes() - input.selected().len();
        let request = ClipboardRequest {
            input,
            command,
            limit: limit - retained,
        };
        if request
            .write()
            .is_some_and(|text| ambiguous(text) || text.contains('\0'))
        {
            editor.pane.message = Some(en::COPY_FAILED);
            return Err(Rejection::InvalidRange.into());
        }
        Ok(Some(request))
    }

    pub fn finish_clipboard(
        &mut self,
        request: ClipboardRequest,
        reply: ClipboardReply,
    ) -> Result<(), CommandError> {
        use ClipboardReply::*;
        let editor = self.checked_editor(&request.input)?;
        if editor.pane.composition.is_some() {
            return Err(CommandError::Composing);
        }
        let error = match (request.command, reply) {
            (_, Busy) => en::CLIPBOARD_BUSY,
            (_, Unavailable) => en::CLIPBOARD_UNAVAILABLE,
            (ClipboardCommand::Paste, Read(value)) if value.len() <= request.limit => {
                if !ambiguous(&value) {
                    return self
                        .replace_source(&request.input, &value)
                        .map_err(Into::into);
                }
                en::PASTE_FAILED
            }
            (ClipboardCommand::Paste, Read(_) | TooLarge) => {
                if editor.session.source_only() {
                    en::COPY_LIMIT
                } else {
                    en::TOO_LONG
                }
            }
            (ClipboardCommand::Paste, _) => en::PASTE_FAILED,
            (command, Written(value)) if request.write() == Some(value.as_str()) => {
                editor.pane.message = None;
                if command == ClipboardCommand::Cut {
                    self.replace_source(&request.input, "")?;
                }
                return Ok(());
            }
            _ => en::COPY_FAILED,
        };
        editor.pane.message = Some(error);
        Err(Rejection::InvalidRange.into())
    }
}
