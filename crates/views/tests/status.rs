use pell_views::presentation::{Affinity, Anchor, Presenter, Selection, TextMetrics};

fn selection(anchor: usize, head: usize) -> Selection {
    let at = |byte| Anchor {
        byte,
        affinity: Affinity::After,
    };
    Selection {
        anchor: at(anchor),
        head: at(head),
    }
}

#[test]
fn committed_counts_use_utf8_ranges_and_stay_stable_during_preedit() {
    let mut presenter = Presenter::untitled();
    let empty = presenter.status_metrics().expect("editor metrics");
    assert_eq!(empty.document, TextMetrics::default());
    assert_eq!(
        empty.document_accessible_label(),
        "Document: 0 words, 0 characters"
    );
    assert_eq!(empty.selection_accessible_label(), None);

    presenter
        .replace_source(
            &presenter.source_input().expect("active Source"),
            "a é🌱\r\nz",
        )
        .expect("insert fixture");
    let document = TextMetrics {
        words: 3,
        characters: 7,
    };
    assert_eq!(
        presenter.status_metrics().expect("editor metrics").document,
        document
    );
    assert_eq!(
        presenter
            .status_metrics()
            .expect("editor metrics")
            .selection,
        None
    );

    for selected in [selection(2, 10), selection(10, 2)] {
        presenter
            .select_source(&presenter.source_input().expect("active Source"), selected)
            .expect("valid selection");
        let metrics = presenter.status_metrics().expect("editor metrics");
        assert_eq!(metrics.document, document);
        assert_eq!(
            metrics.selection,
            Some(TextMetrics {
                words: 1,
                characters: 4,
            })
        );
        assert_eq!(
            metrics.selection_accessible_label().as_deref(),
            Some("Selection: 1 word, 4 characters")
        );
        assert_eq!(
            presenter.source_input().expect("active Source").selection,
            selected
        );
    }

    let committed = presenter.status_metrics().expect("editor metrics");
    presenter
        .mark_source(
            &presenter.source_input().expect("active Source"),
            Some(0..1),
            "new words",
            Some(0..3),
        )
        .expect("start preedit");
    let marked = presenter.source_input().expect("active Source");
    assert_eq!(marked.text, "new words é🌱\r\nz");
    assert_eq!(
        presenter.status_metrics().expect("editor metrics"),
        committed
    );
    presenter.unmark_source(&marked).expect("commit preedit");
    assert_eq!(
        presenter.status_metrics().expect("editor metrics").document,
        TextMetrics {
            words: 4,
            characters: 15,
        }
    );
}

#[test]
fn a_word_can_span_document_chunks() {
    let mut presenter = Presenter::untitled();
    let word = "é".repeat(3000);
    presenter
        .replace_source(&presenter.source_input().expect("active Source"), &word)
        .expect("insert fixture");
    let document = presenter.status_metrics().expect("editor metrics").document;
    assert_eq!(document.word_label(), "1 word");
    assert_eq!(document.character_label(), "3000 characters");
}

#[test]
fn changing_representation_preserves_document_counts_and_hides_inactive_selection() {
    let mut presenter = Presenter::source_fixture();
    presenter
        .select_source(
            &presenter.source_input().expect("active Source"),
            selection(0, 1),
        )
        .expect("valid selection");
    let source = presenter.status_metrics().expect("editor metrics");
    assert_eq!(
        source.selection_accessible_label().as_deref(),
        Some("Selection: 1 word, 1 character")
    );
    presenter.activate(
        presenter.present().modes[0]
            .activation
            .expect("available view"),
    );
    let note = presenter.status_metrics().expect("editor metrics");
    assert_eq!(note.document, source.document);
    assert_eq!(note.selection, None);
    assert!(presenter.present().undo.activation.is_none());
    presenter.activate(
        presenter.present().modes[1]
            .activation
            .expect("available view"),
    );
    assert_eq!(presenter.status_metrics().expect("editor metrics"), source);
    assert_eq!(
        presenter.source_input().expect("active Source").text,
        pell_views::SAMPLE
    );
}
