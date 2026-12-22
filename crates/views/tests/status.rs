use pell_views::presentation::{Affinity, Anchor, Content, Presenter, Selection, TextMetrics};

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

fn metrics(text: &str) -> TextMetrics {
    TextMetrics {
        words: text.split_whitespace().count(),
        characters: text.chars().count(),
    }
}

#[test]
fn moving_selections_match_direct_counts_at_every_scalar_boundary() {
    let text = "a🌱b\u{2003}中\u{301}\r\nz";
    let boundaries: Vec<_> = text
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([text.len()])
        .collect();
    let mut presenter = Presenter::untitled();
    let capture = |p: &Presenter| p.source_capture().expect("Source");
    presenter
        .replace_source(&capture(&presenter), text)
        .expect("fixture");
    let mut check = |start, end| {
        presenter
            .select_source(&capture(&presenter), selection(start, end))
            .expect("selection");
        let range = start.min(end)..start.max(end);
        assert_eq!(
            presenter.status_metrics().expect("metrics").selection,
            (!range.is_empty()).then(|| metrics(&text[range])),
            "{start} to {end}"
        );
    };
    // Include a single shared emoji, disjoint ranges and both directions.
    let ranges: Vec<_> = boundaries
        .iter()
        .enumerate()
        .flat_map(|(i, &start)| boundaries[i..].iter().map(move |&end| (start, end)))
        .collect();
    for &(left, right) in &ranges {
        for &(head, anchor) in &ranges {
            check(left, right);
            check(anchor, head);
        }
    }
}

#[test]
fn moving_selection_discards_the_old_overlap_after_an_edit() {
    let mut presenter = Presenter::untitled();
    let capture = |p: &Presenter| p.source_capture().expect("Source");
    let mut text = "x".repeat(100);
    presenter
        .replace_source(&capture(&presenter), &text)
        .expect("fixture");
    presenter
        .select_source(&capture(&presenter), selection(10, 50))
        .expect("warm range");
    assert_eq!(
        presenter.status_metrics().expect("metrics").selection,
        Some(metrics(&text[10..50]))
    );
    presenter
        .select_source(&capture(&presenter), selection(20, 23))
        .expect("inside overlap");
    presenter
        .replace_source(&capture(&presenter), "\u{2003}")
        .expect("split word");
    text.replace_range(20..23, "\u{2003}");
    presenter
        .select_source(&capture(&presenter), selection(51, 11))
        .expect("move both edges");
    assert_eq!(
        presenter.status_metrics().expect("metrics").selection,
        Some(metrics(&text[11..51]))
    );
}

#[test]
fn adjacent_edits_match_full_counts_at_word_and_document_boundaries() {
    for (left, removed, added, right) in [
        ("abc🌱", "\u{2003}", "", "😀def"),
        ("abc🌱", "", "\u{a0}", "😀def"),
        ("a", "\r\n", "🌱", "b"),
        ("a\r", "", "中", "\nb"),
        ("a\r", "中", "", "\nb"),
        ("x ", "🌱", "\t", " z"),
        ("", "🌱 ", "", "first"),
        ("", "", "🌱 ", "first"),
        ("last", "\r\n🌱", "", ""),
        ("last", "", "\r\n🌱", ""),
        ("", "🌱", "", ""),
        ("a", "🌱", "🌱", "b"),
    ] {
        let mut presenter = Presenter::untitled();
        let capture = |p: &Presenter| p.source_capture().expect("active Source");
        let before = format!("{left}{removed}{right}");
        let after = format!("{left}{added}{right}");
        presenter
            .replace_source(&capture(&presenter), &before)
            .expect("fixture");
        assert_eq!(
            presenter.status_metrics().expect("metrics").document,
            metrics(&before)
        );
        presenter
            .select_source(
                &capture(&presenter),
                selection(left.len(), left.len() + removed.len()),
            )
            .expect("edit range");
        presenter
            .replace_source(&capture(&presenter), added)
            .expect("replace");
        assert_eq!(
            presenter.status_metrics().expect("metrics").document,
            metrics(&after),
            "{before:?} -> {after:?}"
        );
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
fn same_length_edit_history_and_ime_commit_refresh_both_counts() {
    let mut presenter = Presenter::untitled();
    let capture = |p: &Presenter| p.source_capture().expect("active Source");
    let selected = |p: &mut Presenter| {
        p.select_source(&capture(p), selection(0, 3))
            .expect("select prefix");
        p.status_metrics().expect("editor metrics")
    };
    presenter
        .replace_source(&capture(&presenter), "a b!")
        .expect("insert fixture");
    let original = selected(&mut presenter);
    assert_eq!(original.document.words, 2);
    assert_eq!(original.selection.expect("prefix").words, 2);

    presenter
        .replace_source(&capture(&presenter), "aé")
        .expect("replace prefix");
    let edited = selected(&mut presenter);
    assert_eq!(
        edited.document,
        TextMetrics {
            words: 1,
            characters: 3
        }
    );
    assert_eq!(
        edited.selection,
        Some(TextMetrics {
            words: 1,
            characters: 2
        })
    );

    presenter.activate(presenter.present().undo.activation.expect("undo"));
    // An identical replacement before the next status read preserves the Undo delta.
    presenter
        .select_source(&capture(&presenter), selection(0, 3))
        .expect("select restored prefix");
    presenter
        .replace_source(&capture(&presenter), "a b")
        .expect("identical prefix");
    assert_eq!(selected(&mut presenter), original);

    let Content::Source { redo, .. } = presenter.present().content else {
        panic!("expected Source");
    };
    presenter.activate(redo.activation.expect("redo"));
    assert_eq!(selected(&mut presenter), edited);
    presenter.activate(presenter.present().undo.activation.expect("undo"));
    assert_eq!(selected(&mut presenter), original);

    presenter
        .mark_source(&capture(&presenter), None, "aé", None)
        .expect("start preedit");
    assert_eq!(presenter.status_metrics(), Some(original));
    presenter
        .unmark_source(&capture(&presenter))
        .expect("commit preedit");
    assert_eq!(selected(&mut presenter), edited);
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

type Values = Vec<(&'static str, String)>;

/// Each group as its heading and its labelled values.
fn details(presenter: &Presenter) -> Vec<(&'static str, Values)> {
    presenter
        .document_facts()
        .expect("editable document")
        .into_iter()
        .map(|group| {
            let facts = group.facts.into_iter();
            (
                group.label,
                facts.map(|fact| (fact.label, fact.value)).collect(),
            )
        })
        .collect()
}

fn note(text: &str) -> Presenter {
    let mut presenter = Presenter::untitled();
    presenter
        .replace_source(&presenter.source_capture().expect("Source"), text)
        .expect("fixture");
    presenter
}

#[test]
fn reading_time_rounds_up_and_needs_a_word() {
    let reading = |presenter: &Presenter| {
        details(presenter)[0]
            .1
            .iter()
            .find(|(label, _)| *label == "Reading time")
            .map(|(_, value)| value.clone())
    };
    assert_eq!(reading(&Presenter::untitled()), None);
    assert_eq!(reading(&note(" \r\n\t")), None);
    for (words, minutes) in [(1, 1), (210, 1), (211, 2), (420, 2), (421, 3)] {
        assert_eq!(
            reading(&note(&"word ".repeat(words))),
            Some(format!("About {minutes} min at 210 words per minute")),
            "{words}"
        );
    }
}

#[test]
fn document_details_follow_the_selection_without_changing_the_document() {
    let mut presenter = note("one two three");
    let capture = |p: &Presenter| p.source_capture().expect("Source");
    let headings = |p: &Presenter| -> Vec<&'static str> {
        details(p).into_iter().map(|(label, _)| label).collect()
    };
    assert_eq!(headings(&presenter), ["Document", "File"]);

    let selected = selection(7, 4);
    presenter
        .select_source(&capture(&presenter), selected)
        .expect("backward selection");
    let before = presenter.source_input().expect("Source");
    let shown = details(&presenter);
    assert_eq!(
        shown[1],
        (
            "Selection",
            vec![("Words", "1".into()), ("Characters", "3".into())]
        )
    );
    assert_eq!(
        shown[2],
        (
            "File",
            vec![
                ("Format", "Plain text".into()),
                ("Encoding", "UTF-8".into()),
                ("Size", "13 bytes with unsaved edits".into()),
                ("Edit limit", "131,072 bytes including any BOM".into()),
            ]
        )
    );
    // Reading the details is a view change.
    let after = presenter.source_input().expect("Source");
    assert_eq!(after.text, before.text);
    assert_eq!(after.selection, selected);
    assert!(presenter.present().undo.activation.is_some());

    presenter
        .select_source(&capture(&presenter), selection(4, 4))
        .expect("clear selection");
    assert_eq!(headings(&presenter), ["Document", "File"]);
}

#[test]
fn document_details_count_committed_text_and_group_large_numbers() {
    let mut presenter = note(&"a".repeat(1234));
    let committed = details(&presenter);
    assert_eq!(committed[0].1[1], ("Characters", "1,234".into()));
    presenter
        .mark_source(
            &presenter.source_capture().expect("Source"),
            None,
            " 日本",
            None,
        )
        .expect("preedit");
    assert_eq!(details(&presenter), committed);
    let metrics = presenter.status_metrics().expect("metrics");
    assert_eq!(
        metrics.details_accessible_label(),
        "Document details: 1 word, 1234 characters"
    );
    // The sample is not a file, so it has nothing to show here.
    assert!(Presenter::source_fixture().document_facts().is_none());
}

#[test]
fn document_details_stay_available_near_the_limit_and_after_a_refusal() {
    use pell_actions::EDITABLE_LIMIT;

    let mut presenter = note(&"a".repeat(EDITABLE_LIMIT));
    assert!(presenter.present().near_limit);
    let shown = details(&presenter);
    let input = presenter.source_capture().expect("Source");
    assert!(presenter.replace_source(&input, "b").is_err());
    // Asking for details must not clear the reason the edit was refused.
    assert_eq!(details(&presenter), shown);
    let view = presenter.present();
    assert!(view.status_is_refusal);
    assert_eq!(view.notice, Some("No recovery"));
    assert_eq!(
        shown[1].1[2],
        ("Size", "131,072 bytes with unsaved edits".into())
    );
}
