use super::{Model, Presenter};
use crate::en::status as labels;

/// Counts in committed editor text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextMetrics {
    /// Runs of non-whitespace Unicode scalars.
    pub words: usize,
    /// Unicode scalar values, including whitespace. CRLF counts as two.
    pub characters: usize,
}

impl TextMetrics {
    fn count<'a>(chunks: impl Iterator<Item = &'a str>) -> Self {
        let mut metrics = Self::default();
        let mut in_word = false;
        for character in chunks.flat_map(str::chars) {
            metrics.characters += 1;
            let word_character = !character.is_whitespace();
            if word_character && !in_word {
                metrics.words += 1;
            }
            in_word = word_character;
        }
        metrics
    }

    pub fn word_label(self) -> String {
        labels::words(self.words)
    }

    pub fn character_label(self) -> String {
        labels::characters(self.characters)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusMetrics {
    pub document: TextMetrics,
    /// Counts for a nonempty committed Source selection.
    pub selection: Option<TextMetrics>,
}

impl StatusMetrics {
    pub fn document_accessible_label(self) -> String {
        labels::document(self.document.words, self.document.characters)
    }

    pub fn selection_accessible_label(self) -> Option<String> {
        let selection = self.selection?;
        Some(labels::selection(selection.words, selection.characters))
    }
}

impl Presenter {
    /// Read the bounded editor session directly, including while Source displays preedit.
    pub fn status_metrics(&self) -> Option<StatusMetrics> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        let content = editor.session.actions.document().content();
        let document = TextMetrics::count(
            content
                .chunks(0..content.len_bytes())
                .expect("full document range"),
        );
        let range = editor.pane.original_selection().range();
        let selection = if editor.pane.in_source() && !range.is_empty() {
            Some(TextMetrics::count(
                content.chunks(range).expect("committed pane selection"),
            ))
        } else {
            None
        };
        Some(StatusMetrics {
            document,
            selection,
        })
    }
}
