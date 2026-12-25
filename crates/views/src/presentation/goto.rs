use super::{Affinity, Anchor, Presenter, Rejection, Selection, SourceCapture, source_rows};
use crate::bounded_text;
use pell_navigation::grapheme;

#[cfg(test)]
mod tests;

impl Presenter {
    /// Move the active editable Source caret to a one-based logical line and
    /// grapheme insertion column in committed text. Leave reveal to the host.
    pub fn goto_source_position(
        &mut self,
        source: &SourceCapture,
        line: usize,
        column: usize,
    ) -> Result<(), Rejection> {
        let editor = self.checked_editor(source)?;
        if editor.pane.composition.is_some() {
            return Err(Rejection::Stale);
        }
        let row_index = line.checked_sub(1).ok_or(Rejection::InvalidRange)?;
        let grapheme_count = column.checked_sub(1).ok_or(Rejection::InvalidRange)?;
        let session = &editor.session.actions;
        let text = bounded_text(session, editor.session.limit())?;
        let row = source_rows(&text)
            .nth(row_index)
            .ok_or(Rejection::InvalidRange)?;
        let boundaries = grapheme::indices(&text[row.start..row.end])
            .map(|(start, cluster)| start + cluster.len());
        let offset = std::iter::once(0)
            .chain(boundaries)
            .nth(grapheme_count)
            .ok_or(Rejection::InvalidRange)?;
        editor.pane.source.select(
            session,
            Selection::caret(Anchor {
                byte: row.start + offset,
                affinity: Affinity::After,
            }),
        )?;
        // Even a jump to the current caret retires input captured before it.
        editor.pane.refresh_target();
        Ok(())
    }
}
