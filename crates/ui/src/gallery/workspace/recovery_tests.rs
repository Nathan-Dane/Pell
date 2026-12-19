use super::*;
use pell_views::patterns::{
    Action as RecoveryAction, Decision as RecoveryDecision, DraftId, Example,
};

fn choice(example: &Example, action: RecoveryAction) -> RecoveryDecision {
    example
        .view()
        .expect("displayed recovery")
        .choices
        .into_iter()
        .find(|choice| choice.decision.id() == action)
        .expect("displayed choice")
        .decision
}

#[test]
fn restored_copy_keeps_its_identity_and_independent_edit_across_recovery_and_tab_switches() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.documents = Collection::new(Sample::Many);
    scene.controls_return = true;
    let mut example = Example::new(pell_views::patterns::Sample::Recovery);
    let restore = choice(&example, RecoveryAction::RestoreCopy(DraftId::Harbor));
    let original_target = scene
        .file_state
        .library
        .menu(&scene.documents.view(), DocumentId::Survey)
        .expect("original Survey row")
        .target;
    let Some(Focus::Row(copy)) = scene.restore_draft(0, &mut example, &restore) else {
        panic!("restored focus");
    };
    scene.end_recovery(Some(copy));
    assert!(example.view().is_none());
    assert!(scene.restore_draft(0, &mut example, &restore).is_none());
    assert!(
        matches!(scene.pending, Some(Destination::Document(Focus::Row(id), Key::Tab(tab))) if id == copy && tab == copy)
    );
    assert!(
        scene
            .file_state
            .library
            .current_row(&scene.documents.view(), &original_target)
            .is_none()
    );

    let view = scene.documents.view();
    let original = *view
        .rows()
        .iter()
        .find(|row| row.id == DocumentId::Survey)
        .expect("Survey remains open");
    let recovered = *view
        .rows()
        .iter()
        .find(|row| row.id == copy)
        .expect("copy is open");
    assert_eq!(view.active(), Some(copy));
    assert_eq!(recovered.title, original.title);
    assert!(recovered.modified);
    assert!(!original.modified);
    assert!(scene.file_state.library.has_duplicate(&view, recovered));
    let details = recovered.details();
    let draft = recovered.recovery().expect("recovery origin");
    assert!(details.contains(docs::RECOVERED));
    assert!(details.contains(draft.origin));
    assert!(details.contains(draft.modified));
    let mut overflow = false;
    assert_eq!(
        resolve_document_row(
            &view,
            copy,
            Key::Tab(copy),
            PanelMode::Closed,
            &mut overflow,
            true
        ),
        Key::Tab(copy)
    );
    assert_eq!(
        resolve_document_row(
            &view,
            copy,
            Key::Tab(copy),
            PanelMode::Closed,
            &mut overflow,
            false
        ),
        Key::Row(copy)
    );
    assert!(overflow);
    let copy_target = scene
        .file_state
        .library
        .menu(&view, copy)
        .expect("copy Files menu")
        .target;
    scene.search.bind_document(&view, false);
    let (_, _, edit) = reading::Control::Edit
        .project(&scene.search)
        .expect("copy edit");
    assert!(scene.search.change_reading(edit.clone()).is_some());
    let edited = scene.search.view().text();
    assert_ne!(edited, recovered.body());
    assert!(scene.search.change_reading(edit).is_none());
    let (_, _, old_undo) = reading::Control::Undo
        .project(&scene.search)
        .expect("copy Undo");

    scene.files.mode = PanelMode::Sheet;
    scene.files_open = true;
    let files_offset = gpui::point(px(0.), px(-90.));
    scene.files.scroll.set_offset(files_offset);
    let before_recovery = scene.epoch;
    assert!(scene.accepts(before_recovery, Key::Recovery));
    scene.begin_recovery();
    assert!(!scene.accepts(scene.epoch, Key::Recovery));
    assert!(!scene.accepts(scene.epoch, Key::Row(copy)));
    assert!(!scene.accepts(scene.epoch, Key::ReturnToControls));
    example.reopen();
    assert!(scene.restore_draft(0, &mut example, &restore).is_none());
    assert!(example.is_current(&choice(
        &example,
        RecoveryAction::RestoreCopy(DraftId::Harbor)
    )));
    assert!(example.activate(&choice(
        &example,
        RecoveryAction::RequestDiscard(DraftId::Island)
    )));
    let discard = choice(&example, RecoveryAction::ConfirmDiscard(DraftId::Island));
    assert!(scene.activate_recovery_choice(0, &mut example, &discard));
    assert!(!scene.activate_recovery_choice(0, &mut example, &discard));
    assert_eq!(scene.restore_notice(copy), docs::RESTORE_NOTICE);
    assert!(
        !example
            .view()
            .expect("remaining drafts")
            .drafts
            .iter()
            .any(|draft| draft.id == DraftId::Island)
    );
    assert!(example.activate(&choice(&example, RecoveryAction::Close)));
    scene.end_recovery(None);
    assert!(matches!(
        scene.pending,
        Some(Destination::Control(Key::Recovery))
    ));
    assert!(!scene.accepts(before_recovery, Key::Recovery));
    assert!(scene.accepts(scene.epoch, Key::Recovery));
    assert!(scene.files_sheet_keys().contains(&Key::Recovery));
    assert_eq!(scene.files.scroll.offset(), files_offset);
    assert_eq!(scene.search.view().text(), edited);
    assert!(
        scene
            .file_state
            .library
            .current_row(&scene.documents.view(), &copy_target)
            .is_none()
    );

    for row in [original, recovered] {
        let switch = scene.documents.view().switch(row.id).expect("other tab");
        assert!(scene.change(Action::Switch(row.id, Some(switch)), Key::Row(row.id)));
        scene.search.bind_document(&scene.documents.view(), false);
        assert_eq!(scene.search.document_text(original), original.body());
        assert_eq!(scene.search.document_text(recovered), edited);
    }
    assert!(scene.search.change_reading(old_undo).is_none());
    let (_, _, undo) = reading::Control::Undo
        .project(&scene.search)
        .expect("current Undo");
    assert!(scene.search.change_reading(undo).is_some());
    assert_eq!(scene.search.view().text(), recovered.body());

    let close = scene
        .documents
        .view()
        .close(copy)
        .expect("dirty copy can close");
    assert!(scene.change(Action::Decide(close), Key::Close(copy)));
    assert_eq!(
        scene
            .foreground_focus_keys(&scene.documents.view())
            .expect("close focus cycle"),
        [Key::Cancel, Key::Discard]
    );
    let pending = scene
        .documents
        .view()
        .close_confirmation()
        .expect("first copy close prompt");
    let held = pending.discard.clone();
    assert!(scene.change(Action::Decide(pending.cancel), Key::Cancel));
    assert!(!scene.change(Action::Decide(held), Key::Discard));
    let close = scene
        .documents
        .view()
        .close(copy)
        .expect("fresh close choice");
    assert!(scene.change(Action::Decide(close), Key::Close(copy)));
    let discard = scene
        .documents
        .view()
        .close_confirmation()
        .expect("fresh copy close prompt")
        .discard;
    assert!(scene.change(Action::Decide(discard), Key::Discard));
    scene.search.bind_document(&scene.documents.view(), false);
    assert_eq!(
        scene
            .documents
            .view()
            .rows()
            .iter()
            .find(|row| row.id == original.id),
        Some(&original)
    );
    assert!(
        scene
            .file_state
            .library
            .menu(&scene.documents.view(), copy)
            .is_none()
    );
    example.reopen();
    assert!(
        example
            .view()
            .expect("reopened Recovery")
            .drafts
            .contains(&draft)
    );
}

#[test]
fn confirmed_original_discard_updates_the_notice_without_changing_copy_history() {
    use pell_views::patterns::Sample as RecoverySample;

    let mut scene = Workspace::with_focus(HashMap::new());
    let mut example = Example::new(RecoverySample::Recovery);
    let restore = choice(&example, RecoveryAction::RestoreCopy(DraftId::Harbor));
    let Some(Focus::Row(copy)) = scene.restore_draft(0, &mut example, &restore) else {
        panic!("restored focus");
    };
    scene.search.bind_document(&scene.documents.view(), false);
    let initial_text = scene.search.view().text();
    let (_, _, edit) = reading::Control::Edit
        .project(&scene.search)
        .expect("copy edit");
    assert!(scene.search.change_reading(edit).is_some());
    let edited = scene.search.view().text();
    let (_, _, undo) = reading::Control::Undo
        .project(&scene.search)
        .expect("copy Undo");

    // Reopening through Controls has no Files recovery modal to return to.
    example.reopen();
    let request = choice(&example, RecoveryAction::RequestDiscard(DraftId::Harbor));
    assert!(scene.activate_recovery_choice(0, &mut example, &request));
    let old_confirm = choice(&example, RecoveryAction::ConfirmDiscard(DraftId::Harbor));
    let cancel = choice(&example, RecoveryAction::Cancel);
    assert!(scene.activate_recovery_choice(0, &mut example, &cancel));
    assert!(!scene.activate_recovery_choice(0, &mut example, &old_confirm));
    assert_eq!(scene.restore_notice(copy), docs::RESTORE_NOTICE);

    let request = choice(&example, RecoveryAction::RequestDiscard(DraftId::Harbor));
    assert!(scene.activate_recovery_choice(0, &mut example, &request));
    let confirm = choice(&example, RecoveryAction::ConfirmDiscard(DraftId::Harbor));
    assert!(scene.activate_recovery_choice(0, &mut example, &confirm));
    assert_eq!(scene.restore_notice(copy), library::en::UNSAVED_COPY);
    assert_eq!(scene.documents.view().active(), Some(copy));
    assert!(
        scene
            .documents
            .view()
            .rows()
            .iter()
            .any(|row| row.id == copy && row.modified)
    );
    assert_eq!(scene.search.view().text(), edited);
    assert!(scene.search.change_reading(undo).is_some());
    assert_eq!(scene.search.view().text(), initial_text);
}

#[test]
fn recovery_focus_keeps_files_when_two_docks_shrink_to_one() {
    let scene = Workspace::with_focus(HashMap::new());
    let fit = |width, active| {
        panels::fit(
            width,
            panels::MIN_EDITOR_WIDTH,
            Some(panels::PREFERRED_WIDTH),
            Some(panels::PREFERRED_WIDTH),
            active,
        )
    };
    let roomy = fit(934., panels::Side::Trailing);
    assert!(roomy.leading.is_some() && roomy.trailing.is_some());
    let active = scene
        .focused_panel(Key::Recovery)
        .expect("Recovery belongs to Files");
    let compact = fit(800., active);
    assert!(compact.leading.is_some());
    assert_eq!(compact.collapsed, Some(panels::Side::Trailing));
    assert!(files_panel_key(Key::Recovery));
}
