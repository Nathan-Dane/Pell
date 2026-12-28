use super::{Model, PaneView, Presenter, Snapshot, table_tools};
use crate::en::status as labels;
use pell_actions::{Delta, Session, TextSnapshot};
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
        for chunk in chunks {
            for character in chunk.chars() {
                metrics.characters += 1;
                let word_character = !character.is_whitespace();
                metrics.words += usize::from(word_character && !in_word);
                in_word = word_character;
            }
        }
        #[cfg(test)]
        tests::SCALARS.set(tests::SCALARS.get() + metrics.characters);
        metrics
    }

    fn summary(self) -> String {
        labels::counts(self.words, self.characters)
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
        labels::named(labels::DOCUMENT, &self.document.summary())
    }

    /// Names the control that opens Document details, whatever the row shows.
    pub fn details_accessible_label(self) -> String {
        labels::details(&self.document.summary())
    }

    pub fn selection_accessible_label(self) -> Option<String> {
        let selection = self.selection?;
        Some(labels::named(labels::SELECTION, &selection.summary()))
    }
}

impl table_tools::Status {
    /// Keep the full position available even when the status row is constrained.
    pub fn summary(&self) -> String {
        labels::table(self.location.as_deref(), &self.size)
    }

    /// The visible summary and the name of the control beneath it.
    pub fn document_labels(&self, details: bool) -> (String, String) {
        let summary = self.summary();
        let name = if details {
            labels::details(&summary)
        } else {
            summary.clone()
        };
        (summary, name)
    }
}

pub(super) struct CachedMetrics {
    snapshot: Snapshot,
    document: TextMetrics,
    selection: Option<(Range<usize>, TextMetrics)>,
}

impl CachedMetrics {
    fn updated_selection(
        &self,
        content: &TextSnapshot,
        range: &Range<usize>,
    ) -> Option<TextMetrics> {
        // Estimate work in bytes, allowing at least one byte per shared neighbor.
        let full = (0..content.len_bytes(), self.document);
        let mut budget = range.len();
        let mut seed = None;
        for (key, metrics) in self.selection.iter().chain([&full]) {
            if key.end <= range.start || range.end <= key.start {
                continue;
            }
            let cost = key.start.abs_diff(range.start)
                + key.end.abs_diff(range.end)
                + usize::from(key.start != range.start)
                + usize::from(key.end != range.end);
            if cost < budget {
                seed = Some((key, *metrics));
                budget = cost;
            }
        }
        let (old, mut metrics) = seed?;
        let shared = old.start.max(range.start)..old.end.min(range.end);
        // Count each strip with one scalar inside the overlap, then remove
        // that scalar's standalone contribution. A joined run counts once.
        let mut adjust = |strip, neighbor: char, shrinking: bool| {
            let window = TextMetrics::count(content.chunks(strip).ok()?);
            let words = window
                .words
                .checked_sub(usize::from(!neighbor.is_whitespace()))?;
            let characters = window.characters.checked_sub(1)?;
            if shrinking {
                metrics.words = metrics.words.checked_sub(words)?;
                metrics.characters = metrics.characters.checked_sub(characters)?;
            } else {
                metrics.words = metrics.words.checked_add(words)?;
                metrics.characters = metrics.characters.checked_add(characters)?;
            }
            Some(())
        };
        if old.start != range.start {
            let first = content
                .chunks(shared.clone())
                .ok()?
                .find_map(|s| s.chars().next())?;
            let strip = old.start.min(range.start)..shared.start + first.len_utf8();
            adjust(strip, first, old.start < range.start)?;
        }
        if old.end != range.end {
            let last = content
                .reverse_chunks(shared.clone())
                .ok()?
                .find_map(|s| s.chars().next_back())?;
            let strip = shared.end - last.len_utf8()..old.end.max(range.end);
            adjust(strip, last, old.end > range.end)?;
        }
        Some(metrics)
    }

    fn updated_document(&self, actions: &Session, delta: &Delta) -> Option<TextMetrics> {
        let document = actions.document();
        let current = document.content();
        let old = document.last_removed_chunks(delta)?;
        let new = &delta.new;
        let inserted = current.chunks(new.clone()).ok()?;

        // The left scalar seeds the run state. The right scalar is the last
        // possible changed word start. Their own scalar counts cancel out.
        let left = current
            .reverse_chunks(0..new.start)
            .ok()?
            .find_map(|chunk| chunk.get(chunk.char_indices().next_back()?.0..));
        let right = current
            .chunks(new.end..current.len_bytes())
            .ok()?
            .find_map(|chunk| chunk.get(..chunk.chars().next()?.len_utf8()));
        let removed = TextMetrics::count(left.into_iter().chain(old).chain(right));
        let added = TextMetrics::count(left.into_iter().chain(inserted).chain(right));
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
        let count = |range| TextMetrics::count(content.chunks(range).expect("committed range"));

        // A busy or poisoned cache must never delay or suppress exact counts.
        let mut guard = editor.status.try_lock().ok();
        let mut fallback = None;
        let cache = guard.as_deref_mut().unwrap_or(&mut fallback);
        let previous = cache.take_if(|entry| entry.snapshot != snapshot);
        let cached = cache.get_or_insert_with(|| {
            let updated = previous.and_then(|entry| {
                let delta = editor.pane.source.delta_between(entry.snapshot, snapshot)?;
                entry.updated_document(actions, delta)
            });
            CachedMetrics {
                snapshot,
                document: updated.unwrap_or_else(|| count(full.clone())),
                selection: None,
            }
        });
        let range = editor.pane.original_selection().range();
        let selection = if editor.pane.view != PaneView::SOURCE || range.is_empty() {
            None
        } else if range == full {
            Some(cached.document)
        } else if let Some((key, metrics)) = &cached.selection
            && *key == range
        {
            Some(*metrics)
        } else {
            let metrics = cached
                .updated_selection(content, &range)
                .unwrap_or_else(|| count(range.clone()));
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
    use crate::presentation::{Affinity, Anchor, Content, Selection};
    use std::cell::Cell;

    thread_local! {
        pub(super) static SCANS: Cell<usize> = const { Cell::new(0) };
        pub(super) static SCALARS: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn table_status_names_only_the_displayed_position_and_size() {
        use crate::presentation::gallery_table::{COMMA, synthetic};
        use crate::surface::table::Order;
        let mut grid = synthetic(b"hide,1\nkeep,2", COMMA).expect("grid");
        grid.set_selected(Some((1, 1)));
        let status = table_tools::status(&grid);
        assert_eq!(
            status.document_labels(true),
            (
                "Row 2 · Col 2 · 2 × 2".into(),
                "Document details: Row 2 · Col 2 · 2 × 2".into()
            )
        );
        let order = grid
            .start_order(Order {
                filter: Some((0, "hide".into())),
                sort: None,
            })
            .expect("filter")
            .run(|| false)
            .expect("projection");
        grid.accept_order(order).expect("filtered");
        // Filtering moves the cursor to a visible record. Also exercise
        // an explicit selection outside the current projection.
        assert_eq!(
            table_tools::status(&grid).summary(),
            "Row 1 · Col 2 · 1 × 2"
        );
        grid.set_selected(Some((1, 1)));
        let hidden = table_tools::status(&grid);
        assert_eq!(
            hidden.document_labels(false),
            ("1 × 2".into(), "1 × 2".into())
        );
        assert_eq!(hidden.document_labels(true).1, "Document details: 1 × 2");
    }

    #[test]
    fn text_status_keeps_document_and_selection_counts_distinct() {
        let metrics = StatusMetrics {
            document: TextMetrics {
                words: 2,
                characters: 7,
            },
            selection: Some(TextMetrics {
                words: 1,
                characters: 1,
            }),
        };
        assert_eq!(
            metrics.document_accessible_label(),
            "Document: 2 words, 7 characters"
        );
        assert_eq!(
            metrics.details_accessible_label(),
            "Document details: 2 words, 7 characters"
        );
        assert_eq!(
            metrics.selection_accessible_label().as_deref(),
            Some("Selection: 1 word, 1 character")
        );
    }

    fn select(presenter: &mut Presenter, anchor: usize, head: usize) -> StatusMetrics {
        let at = |byte| Anchor {
            byte,
            affinity: Affinity::After,
        };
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
    }

    #[test]
    fn status_bounds_moving_selection_scans_by_changed_edges_and_neighbors() {
        let mut presenter = Presenter::untitled();
        presenter
            .replace_source(
                &presenter.source_capture().expect("Source"),
                &"x".repeat(8192),
            )
            .expect("long word");
        presenter.status_metrics().expect("warm document");
        SCALARS.set(0);
        for (anchor, head, scanned) in [
            (1000, 4000, 3000),
            (4001, 1000, 2),
            (999, 4002, 4),
            (1000, 4003, 4),
            (4002, 1001, 4),
            (1001, 4002, 0),
            (2000, 2003, 3),
            (5000, 5010, 10),
            (1, 8191, 4),
            (8192, 0, 0),
        ] {
            let metrics = select(&mut presenter, anchor, head);
            assert_eq!(SCALARS.replace(0), scanned, "{anchor} to {head}");
            assert_eq!(
                metrics.selection,
                Some(TextMetrics {
                    words: 1,
                    characters: anchor.abs_diff(head),
                })
            );
        }
    }

    #[test]
    fn status_reuses_document_and_directed_selection_counts() {
        let mut presenter = Presenter::source_fixture();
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
