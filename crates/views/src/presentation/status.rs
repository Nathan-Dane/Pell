use super::{Model, Presenter, Snapshot};
use crate::en::status as labels;
use pell_actions::{Delta, TextSnapshot};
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
    fn count(characters: impl Iterator<Item = char>) -> Self {
        #[cfg(test)]
        tests::SCANS.set(tests::SCANS.get() + 1);

        let mut metrics = Self::default();
        let mut in_word = false;
        for character in characters {
            metrics.characters += 1;
            let word_character = !character.is_whitespace();
            if word_character && !in_word {
                metrics.words += 1;
            }
            in_word = word_character;
        }
        #[cfg(test)]
        tests::SCALARS.set(tests::SCALARS.get() + metrics.characters);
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
    content: TextSnapshot,
    document: TextMetrics,
    selection: Option<(Range<usize>, TextMetrics)>,
}

impl CachedMetrics {
    fn updated_document(&self, current: &TextSnapshot, delta: &Delta) -> Option<TextMetrics> {
        let old = &delta.old;
        let new = &delta.new;
        if old.start != new.start
            || old.start > old.end
            || new.start > new.end
            || self.content.len_bytes().checked_sub(old.end)?
                != current.len_bytes().checked_sub(new.end)?
        {
            return None;
        }

        // The left scalar seeds the run state. The right scalar is the last
        // possible changed word start. Their own scalar counts cancel out.
        let left = current
            .reverse_chunks(0..new.start)
            .ok()?
            .find_map(|chunk| chunk.chars().next_back());
        let right = current
            .chunks(new.end..current.len_bytes())
            .ok()?
            .find_map(|chunk| chunk.chars().next());
        let window = |text: &TextSnapshot, range| {
            let changed = text.chunks(range).ok()?.flat_map(str::chars);
            Some(TextMetrics::count(
                left.into_iter().chain(changed).chain(right),
            ))
        };
        let removed = window(&self.content, old.clone())?;
        let added = window(current, new.clone())?;
        Some(TextMetrics {
            words: self
                .document
                .words
                .checked_sub(removed.words)?
                .checked_add(added.words)?,
            characters: self
                .document
                .characters
                .checked_sub(removed.characters)?
                .checked_add(added.characters)?,
        })
    }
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
        let count = |range| {
            TextMetrics::count(
                content
                    .chunks(range)
                    .expect("committed range")
                    .flat_map(str::chars),
            )
        };

        // A busy or poisoned cache must never delay or suppress exact counts.
        let mut guard = editor.status.try_lock().ok();
        let mut fallback_selection = None;
        let (document, selection_cache) = if let Some(cache) = guard.as_deref_mut() {
            let previous = cache.take_if(|entry| entry.snapshot != snapshot);
            let cached = cache.get_or_insert_with(|| {
                let updated = previous.and_then(|entry| {
                    let delta = editor.pane.source.delta_between(entry.snapshot, snapshot)?;
                    entry.updated_document(content, delta)
                });
                CachedMetrics {
                    snapshot,
                    content: content.clone(),
                    document: updated.unwrap_or_else(|| count(full.clone())),
                    selection: None,
                }
            });
            (cached.document, &mut cached.selection)
        } else {
            (count(full.clone()), &mut fallback_selection)
        };
        let range = editor.pane.original_selection().range();
        let selection = if !editor.pane.in_source() || range.is_empty() {
            None
        } else if range == full {
            Some(document)
        } else if let Some((key, metrics)) = selection_cache.as_ref()
            && *key == range
        {
            Some(*metrics)
        } else {
            let metrics = count(range.clone());
            *selection_cache = Some((range, metrics));
            Some(metrics)
        };
        Some(StatusMetrics {
            document,
            selection,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{Affinity, Anchor, Content, Selection};
    use std::cell::Cell;

    thread_local! {
        pub(super) static SCANS: Cell<usize> = const { Cell::new(0) };
        pub(super) static SCALARS: Cell<usize> = const { Cell::new(0) };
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
    fn status_scans_only_changed_scalars_and_neighbors_across_ime_and_history() {
        let mut presenter = Presenter::untitled();
        let capture = |p: &Presenter| p.source_capture().expect("active Source");
        presenter
            .replace_source(&capture(&presenter), &"🌱".repeat(8192))
            .expect("long word");
        let original = presenter.status_metrics().expect("metrics");
        SCALARS.set(0);
        presenter
            .mark_source(&capture(&presenter), Some(8192..8192), "\u{2003}", None)
            .expect("preedit");
        assert_eq!(presenter.status_metrics(), Some(original));
        assert_eq!(SCALARS.get(), 0);

        presenter
            .unmark_source(&capture(&presenter))
            .expect("commit");
        let split = presenter.status_metrics().expect("metrics");
        assert_eq!(
            split.document,
            TextMetrics {
                words: 2,
                characters: 8193
            }
        );
        // Two unchanged neighbors in each window and one inserted space.
        assert_eq!(SCALARS.replace(0), 5);
        assert_eq!(presenter.status_metrics(), Some(split));
        assert_eq!(SCALARS.get(), 0);

        presenter.activate(presenter.present().undo.activation.expect("undo"));
        assert_eq!(presenter.status_metrics(), Some(original));
        assert_eq!(SCALARS.replace(0), 5);
        let Content::Source { redo, .. } = presenter.present().content else {
            panic!("expected Source");
        };
        presenter.activate(redo.activation.expect("redo"));
        assert_eq!(presenter.status_metrics(), Some(split));
        assert_eq!(SCALARS.get(), 5);
    }

    #[test]
    fn status_recounts_after_skipped_edits_then_resumes_local_updates() {
        let mut presenter = Presenter::untitled();
        let append = |p: &mut Presenter, value| {
            p.replace_source(&p.source_capture().expect("Source"), value)
                .expect("append");
        };
        presenter.status_metrics().expect("initial metrics");
        append(&mut presenter, "one two");
        append(&mut presenter, "🌱");
        SCALARS.set(0);
        assert_eq!(
            presenter.status_metrics().expect("metrics").document,
            TextMetrics {
                words: 2,
                characters: 8
            }
        );
        assert_eq!(SCALARS.replace(0), 8);
        append(&mut presenter, "!");
        assert_eq!(
            presenter
                .status_metrics()
                .expect("metrics")
                .document
                .characters,
            9
        );
        assert_eq!(SCALARS.get(), 3);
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
