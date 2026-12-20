use super::{Model, Presenter, Snapshot};
use crate::en::status as labels;
use std::ops::Range;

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
        #[cfg(test)]
        tests::SCANS.set(tests::SCANS.get() + 1);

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

pub(super) struct CachedMetrics {
    snapshot: Snapshot,
    document: TextMetrics,
    selection: Option<(Range<usize>, TextMetrics)>,
}

impl Presenter {
    /// Read the bounded editor session directly, including while Source displays preedit.
    pub fn status_metrics(&self) -> Option<StatusMetrics> {
        let Model::Editor(editor) = &self.0 else {
            return None;
        };
        let actions = &editor.session.actions;
        let snapshot = actions.snapshot();
        let content = actions.document().content();
        let full = 0..content.len_bytes();
        let count = |range| TextMetrics::count(content.chunks(range).expect("committed range"));

        // A busy or poisoned cache must never delay or suppress exact counts.
        let mut guard = editor.status.try_lock().ok();
        let mut fallback = None;
        let cache = guard.as_deref_mut().unwrap_or(&mut fallback);
        if cache
            .as_ref()
            .is_some_and(|entry| entry.snapshot != snapshot)
        {
            *cache = None;
        }
        let cached = cache.get_or_insert_with(|| CachedMetrics {
            snapshot,
            document: count(full.clone()),
            selection: None,
        });
        let range = editor.pane.original_selection().range();
        let selection = if !editor.pane.in_source() || range.is_empty() {
            None
        } else if range == full {
            Some(cached.document)
        } else if let Some((key, metrics)) = &cached.selection
            && *key == range
        {
            Some(*metrics)
        } else {
            let metrics = count(range.clone());
            cached.selection = Some((range, metrics));
            Some(metrics)
        };
        Some(StatusMetrics {
            document: cached.document,
            selection,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{Affinity, Anchor, Selection};
    use std::cell::Cell;

    thread_local! {
        pub(super) static SCANS: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn status_reuses_document_and_directed_selection_counts() {
        let mut presenter = Presenter::source_fixture();
        let at = |byte| Anchor {
            byte,
            affinity: Affinity::After,
        };
        let select = |presenter: &mut Presenter, anchor, head| {
            presenter
                .select_source(
                    &presenter.source_capture().expect("active Source"),
                    Selection {
                        anchor: at(anchor),
                        head: at(head),
                    },
                )
                .expect("valid selection");
            presenter.status_metrics().expect("editor metrics")
        };
        SCANS.set(0);
        let first = select(&mut presenter, 0, 1);
        assert_eq!(SCANS.get(), 2);
        assert_eq!(presenter.status_metrics(), Some(first));
        assert_eq!(select(&mut presenter, 1, 0), first);
        let all = select(&mut presenter, 0, crate::SAMPLE.len());
        assert_eq!(all.selection, Some(first.document));
        assert_eq!(SCANS.get(), 2);
        assert_ne!(select(&mut presenter, 0, 2).selection, first.selection);
        assert_eq!(SCANS.get(), 3);
    }

    #[test]
    fn busy_status_cache_still_returns_exact_counts() {
        let presenter = Presenter::source_fixture();
        let expected = presenter.status_metrics().expect("editor metrics");
        let Model::Editor(editor) = &presenter.0 else {
            panic!("expected editor");
        };
        let _guard = editor.status.try_lock().expect("uncontended cache");
        assert_eq!(presenter.status_metrics(), Some(expected));
    }
}
