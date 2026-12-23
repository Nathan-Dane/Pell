use pell_views::{
    patterns::{Action, Decision, DraftId, Example, Sample as RecoverySample, State},
    presentation::{
        gallery_documents::{
            Collection, DocumentId, Focus, RECOVERED, RESTORE_NOTICE, Row, Sample,
        },
        gallery_find::{Finder, Summary},
        gallery_library::Library,
    },
    source::{Affinity, Anchor, Selection, Zoom},
};

fn choice(example: &Example, action: Action) -> Decision {
    example
        .view()
        .expect("visible recovery")
        .choices
        .into_iter()
        .find(|choice| choice.decision.id() == action)
        .expect("available choice")
        .decision
}

fn row(documents: &Collection, id: DocumentId) -> Row {
    *documents
        .view()
        .rows()
        .iter()
        .find(|row| row.id == id)
        .expect("open row")
}

fn restore(documents: &mut Collection, example: &mut Example, draft: DraftId) -> Row {
    let decision = choice(example, Action::RestoreCopy(draft));
    let Focus::Row(id) = documents
        .restore_copy(example, &decision)
        .expect("restore accepted")
    else {
        panic!("restore focuses the new row");
    };
    assert_eq!(documents.view().active(), Some(id));
    assert!(documents.restore_copy(example, &decision).is_none());
    row(documents, id)
}

#[test]
fn restore_uses_the_selected_duplicate_and_keeps_survey_and_drafts() {
    let mut documents = Collection::new(Sample::Many);
    let survey = row(&documents, DocumentId::Survey);
    let mut recovery = Example::new(RecoverySample::Recovery);
    let initial = recovery.view().expect("recovery list").drafts;
    let selected = initial[1];
    assert_eq!(selected.id, DraftId::Island);
    assert_eq!(survey.title, selected.name);
    assert_eq!(initial[0].name, selected.name);
    assert_ne!(initial[0].origin, selected.origin);

    let mut payload_probe = Example::new(RecoverySample::Recovery);
    let decision = choice(&payload_probe, Action::RestoreCopy(selected.id));
    let payload = payload_probe
        .restore_copy(&decision)
        .expect("exact payload");
    assert_eq!(payload.draft, selected);
    assert!(payload.text.starts_with("Island survey\n"));
    assert!(payload_probe.restore_copy(&decision).is_none());

    let copy = restore(&mut documents, &mut recovery, selected.id);
    assert_ne!(copy.id, survey.id);
    assert_eq!(copy.title, survey.title);
    assert!(copy.modified);
    assert_eq!(copy.recovery(), Some(selected));
    assert_eq!(copy.body(), payload.text);
    assert_ne!(copy.body(), survey.body());
    assert!(copy.details().contains("Recovered"));
    assert!(copy.details().contains(selected.origin));
    assert!(copy.details().contains(selected.modified));
    assert!(copy.accessible_name().contains(selected.modified));
    assert_eq!(RESTORE_NOTICE, "Unsaved copy · Original draft retained");
    assert_eq!(row(&documents, survey.id), survey);
    let view = documents.view();
    let library = Library::default();
    for (expected, active) in [(survey, false), (copy, true)] {
        let file = library.file(&view, expected.id).expect("open file");
        assert_eq!((file.row, file.open, file.active), (expected, true, active));
    }

    let receipt = recovery.view().expect("restore receipt");
    assert_eq!(receipt.state, State::Restored(selected.id));
    assert_eq!(receipt.drafts, [selected]);
    assert!(receipt.destination.is_none());
    recovery.reopen();
    assert_eq!(recovery.view().expect("retained drafts").drafts, initial);

    let sibling = restore(&mut documents, &mut recovery, DraftId::Harbor);
    assert_eq!(sibling.title, copy.title);
    assert_ne!(sibling.body(), copy.body());
    assert_ne!(sibling.details(), copy.details());
    recovery.reopen();
    let discard = choice(&recovery, Action::RequestDiscard(DraftId::Harbor));
    assert!(recovery.activate(&discard));
    let confirm = choice(&recovery, Action::ConfirmDiscard(DraftId::Harbor));
    assert!(recovery.activate(&confirm));
    assert_eq!(row(&documents, copy.id), copy);
    assert_eq!(row(&documents, sibling.id).body(), sibling.body());
    assert_eq!(
        recovery.view().expect("remaining drafts").drafts,
        initial[1..]
    );
}

#[test]
fn stale_recovery_and_close_choices_cannot_act_on_a_new_copy() {
    let mut documents = Collection::new(Sample::Many);
    let mut recovery = Example::new(RecoverySample::Recovery);
    let old_restore = choice(&recovery, Action::RestoreCopy(DraftId::Island));
    let discard = choice(&recovery, Action::RequestDiscard(DraftId::Island));
    assert!(recovery.activate(&discard));
    assert!(
        documents
            .restore_copy(&mut recovery, &old_restore)
            .is_none()
    );
    recovery.reopen();
    assert!(
        documents
            .restore_copy(&mut recovery, &old_restore)
            .is_none()
    );
    assert_eq!(documents.view().rows().len(), 6);

    let current = choice(&recovery, Action::RestoreCopy(DraftId::Island));
    let dirty_close = documents
        .view()
        .close(DocumentId::IslandNotes)
        .expect("dirty sample close");
    assert!(documents.activate(dirty_close));
    assert!(documents.restore_copy(&mut recovery, &current).is_none());
    assert!(recovery.is_current(&current));
    let cancel = documents
        .view()
        .close_confirmation()
        .expect("pending close")
        .cancel;
    assert!(documents.activate(cancel));

    let old_close = documents
        .view()
        .close(DocumentId::Survey)
        .expect("Survey close");
    let copy = restore(&mut documents, &mut recovery, DraftId::Island);
    assert!(!documents.activate(old_close));
    recovery.reopen();
    let repeated = restore(&mut documents, &mut recovery, DraftId::Island);
    assert_ne!(repeated.id, copy.id);
    let close = documents.view().close(copy.id).expect("copy close");
    assert_eq!(
        documents.activate_with_focus(close),
        Some(Focus::CancelClose)
    );
    let confirmation = documents.view().close_confirmation().expect("unsaved copy");
    assert_eq!(confirmation.row, copy);
    assert_eq!(
        documents.activate_with_focus(confirmation.discard),
        Some(Focus::Row(repeated.id))
    );
    assert_eq!(documents.view().active(), Some(repeated.id));
    assert!(documents.view().rows().iter().all(|row| row.id != copy.id));
    assert_eq!(row(&documents, DocumentId::Survey).title, repeated.title);
}

#[test]
fn repeated_copies_keep_independent_checked_history_and_reading_selection() {
    let mut documents = Collection::new(Sample::Many);
    let mut recovery = Example::new(RecoverySample::Recovery);
    let survey = row(&documents, DocumentId::Survey);
    let mut finder = Finder::new(survey.find_document());
    finder.bind_row_reading(survey, None);
    let selection = Selection {
        anchor: Anchor {
            byte: 6,
            affinity: Affinity::Before,
        },
        head: Anchor {
            byte: 0,
            affinity: Affinity::After,
        },
    };
    let viewport = finder.begin_viewport_report();
    assert!(finder.record_reading(&viewport, 6, Some(selection), Zoom::default()));
    let survey_reading = finder.view().reading_state();

    let first = restore(&mut documents, &mut recovery, DraftId::Island);
    finder.bind_row_reading(first, None);
    assert!(finder.view().undo_target().is_none());
    let open = finder.view().open_from_reading();
    finder.activate(open).expect("find in recovered copy");
    let query = finder.view().target();
    assert!(finder.set_query(&query, "next count"));
    assert_eq!(finder.view().summary(), Summary::NoMatches);
    let edit = finder.view().revision_target().expect("first copy edit");
    let addition = finder.simulate_edit(&edit).expect("checked edit");
    let start = first.body().len() + "\n\n".len();
    assert_eq!(addition.reveal, Some(start));
    assert_eq!(finder.view().anchor(), start);
    assert!(finder.view().text()[start..].starts_with("Check these notes"));
    assert_eq!(finder.view().hits().count(), 1);
    assert!(!finder.set_query(&query, "late query"));
    let edited = finder.view().reading_state();
    assert!(edited.text().starts_with(first.body()));
    assert_ne!(edited.text(), first.body());
    assert!(finder.simulate_edit(&edit).is_none());
    let late_undo = finder.view().undo_target().expect("first copy undo");

    recovery.reopen();
    let second = restore(&mut documents, &mut recovery, DraftId::Island);
    finder.bind_row_reading(second, Some(edited));
    assert_eq!(finder.view().text(), second.body());
    assert!(finder.undo_edit(&late_undo).is_none());
    let second_edit = finder.view().revision_target().expect("second copy edit");
    finder
        .simulate_edit(&second_edit)
        .expect("independent edit");
    let second_reading = finder.view().reading_state();
    assert_eq!(second_reading.anchor(), 0, "Find is closed");

    finder.bind_row_reading(first, Some(edited));
    assert_eq!(finder.view().text(), edited.text());
    assert!(finder.undo_edit(&late_undo).is_none());
    let undo = finder.view().undo_target().expect("fresh first copy undo");
    let restored = finder.undo_edit(&undo).expect("checked undo");
    assert_eq!(restored.reveal, Some(first.body().len()));
    assert!(finder.view().edit_span().is_none());
    assert_eq!(finder.view().text(), first.body());
    assert!(finder.undo_edit(&undo).is_none());
    assert!(row(&documents, first.id).modified);

    finder.bind_row_reading(second, Some(second_reading));
    assert_eq!(finder.view().text(), second_reading.text());
    assert!(finder.view().undo_target().is_some());
    finder.bind_row_reading(survey, Some(survey_reading));
    assert_eq!(finder.view().text(), survey.body());
    assert_eq!(finder.view().reading_state().selection(), Some(selection));
    assert_eq!(finder.view().reading_state().anchor(), 6);
}

#[test]
fn a_recovered_tab_is_qualified_only_beside_a_tab_of_the_same_name() {
    let mut documents = Collection::new(Sample::Single);
    let mut recovery = Example::new(RecoverySample::Recovery);
    let drafts = recovery.view().expect("recovery list").drafts;
    let untitled = drafts
        .iter()
        .find(|draft| draft.name == "Untitled")
        .expect("a draft without a file");
    let copy = restore(&mut documents, &mut recovery, untitled.id);
    assert_eq!(documents.view().qualifier(copy), None);

    let Some(Focus::Row(note)) = documents.new_note() else {
        panic!("expected a note");
    };
    let note = row(&documents, note);
    assert_eq!(note.name(), copy.name());
    assert_eq!(documents.view().qualifier(copy), Some(RECOVERED.to_owned()));
    assert_eq!(documents.view().qualifier(note), None);
    // The name stays as it was, and the full name already says recovered.
    assert_eq!(row(&documents, copy.id).name(), "Untitled");
    assert!(copy.accessible_name().contains(RECOVERED));
    assert_ne!(copy.accessible_name(), note.accessible_name());

    // The next note has a number, so only the first one needs telling apart.
    documents.new_note().expect("another note");
    let close = documents.view().close(note.id).expect("open note");
    assert!(documents.activate(close));
    assert_eq!(documents.view().qualifier(copy), None);
}

#[test]
fn repeated_copies_of_a_name_keep_their_own_numbers() {
    let mut documents = Collection::new(Sample::Many);
    let mut recovery = Example::new(RecoverySample::Recovery);
    let mut copies = Vec::new();
    // The same draft twice, then another draft of the same name.
    for draft in [DraftId::Island, DraftId::Island, DraftId::Harbor] {
        copies.push(restore(&mut documents, &mut recovery, draft));
        recovery.reopen();
    }
    let names = ["Recovered", "Recovered 2", "Recovered 3"];
    for (copy, name) in copies.iter().zip(names) {
        assert_eq!(documents.view().qualifier(*copy).as_deref(), Some(name));
        assert!(copy.accessible_name().contains(&format!(", {name}, ")));
        assert!(copy.details().starts_with(&format!("{name} · ")));
        assert!(copy.close_label().contains(&format!(", {name}, ")));
    }

    // Closing the first renames nothing, and its number is not used again.
    let close = documents.view().close(copies[0].id).expect("open copy");
    documents.activate(close);
    let discard = documents
        .view()
        .close_confirmation()
        .expect("unsaved copy")
        .discard;
    assert!(documents.activate(discard));
    let next = restore(&mut documents, &mut recovery, DraftId::Island);
    let view = documents.view();
    assert_eq!(view.qualifier(copies[1]).as_deref(), Some("Recovered 2"));
    assert_eq!(view.qualifier(next).as_deref(), Some("Recovered 4"));
}
