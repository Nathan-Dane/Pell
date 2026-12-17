use super::{Pane, Selection, Target};
use pell_actions::{EditOutcome, Rejection, Session};
use pell_navigation::grapheme;

/// Logical order in the source, independent of visual layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandError {
    Rejected(Rejection),
    Composing,
    PartialGrapheme,
    /// A boundary lookup needs more than the supplied byte span.
    Incomplete,
}

impl From<Rejection> for CommandError {
    fn from(error: Rejection) -> Self {
        Self::Rejected(error)
    }
}

impl From<grapheme::Error> for CommandError {
    fn from(error: grapheme::Error) -> Self {
        match error {
            grapheme::Error::Incomplete => Self::Incomplete,
            grapheme::Error::InvalidOffset => Self::Rejected(Rejection::InvalidRange),
        }
    }
}

impl Pane {
    fn check_command(&self, session: &Session, target: &Target) -> Result<(), CommandError> {
        self.check_target(session, target)?;
        if self.preedit.is_some() {
            return Err(CommandError::Composing);
        }
        Ok(())
    }

    /// Move the head one grapheme, keeping the anchor when extending.
    /// Plain movement collapses a selection to its corresponding endpoint.
    pub fn move_grapheme(
        &mut self,
        session: &Session,
        target: &Target,
        direction: Direction,
        extend: bool,
        max_bytes: usize,
    ) -> Result<(), CommandError> {
        self.check_command(session, target)?;
        let Selection { anchor, mut head } = self.selection;
        if !extend && anchor.byte != head.byte {
            let at_anchor = match direction {
                Direction::Previous => anchor.byte < head.byte,
                Direction::Next => anchor.byte > head.byte,
            };
            let edge = if at_anchor { anchor } else { head };
            self.select(session, Selection::caret(edge))?;
            return Ok(());
        }

        let text = session.document().content();
        let boundary = match direction {
            Direction::Previous => grapheme::previous(text, head.byte, max_bytes)?,
            Direction::Next => grapheme::next(text, head.byte, max_bytes)?,
        };
        let Some(byte) = boundary else {
            return Ok(());
        };
        head.byte = byte;
        let selection = if !extend {
            Selection::caret(head)
        } else if byte == anchor.byte {
            // Preserve anchor affinity when crossing back through a caret.
            Selection::caret(anchor)
        } else {
            Selection { anchor, head }
        };
        self.select(session, selection)?;
        Ok(())
    }

    /// Delete a whole selection or one grapheme. Each boundary lookup is
    /// limited to max_bytes. Deliver the returned outcome to passive panes.
    pub fn delete_grapheme(
        &mut self,
        session: &mut Session,
        target: &Target,
        direction: Direction,
        max_bytes: usize,
    ) -> Result<EditOutcome, CommandError> {
        self.check_command(session, target)?;
        let text = session.document().content();
        let mut range = self.selection.range();
        if range.is_empty() {
            let byte = range.start;
            let inside = !grapheme::is_boundary(text, byte, max_bytes)?;
            if inside || direction == Direction::Previous {
                range.start = grapheme::previous(text, byte, max_bytes)?.unwrap_or(byte);
            }
            if inside || direction == Direction::Next {
                range.end = grapheme::next(text, byte, max_bytes)?.unwrap_or(byte);
            }
        } else if !grapheme::is_boundary(text, range.start, max_bytes)?
            || !grapheme::is_boundary(text, range.end, max_bytes)?
        {
            return Err(CommandError::PartialGrapheme);
        }
        // At a document edge an empty replacement preserves redo history.
        Ok(self.replace_range(session, target, range, "")?)
    }
}
