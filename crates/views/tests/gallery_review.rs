use pell_views::gallery_review::{Action, Decision, Example, Operation, ResultKind, Target};

#[test]
fn review_graphemes_reach_the_end_at_the_preview_limit() {
    let tail = "e\u{301}";
    let text = format!("{}{tail}", "x".repeat(Example::PREVIEW_LIMIT - tail.len()));
    assert!(Example::grapheme_ends("").is_empty());
    let ends = Example::grapheme_ends(&text);
    assert_eq!(
        &ends[ends.len() - 2..],
        &[Example::PREVIEW_LIMIT - tail.len(), Example::PREVIEW_LIMIT]
    );
}

const HARBOR: Target = Target::HarborNotes;
const TIDE: Target = Target::TideLog;

fn approve(example: &Example) -> Decision {
    let [deny, approve] = example.preview().expect("a request is displayed").choices;
    assert_eq!(deny.action(), Action::Deny);
    assert_eq!(approve.action(), Action::Approve);
    approve
}

#[test]
fn approval_applies_only_the_displayed_preview_and_undoes_one_step() {
    let mut example = Example::default();
    let original = example.document(HARBOR).text;
    let other = example.document(TIDE).text;
    example.request(HARBOR);
    let before_edit = approve(&example);
    let preview = example.preview().expect("harbor review is displayed");
    assert_eq!(preview.scope.target, HARBOR);
    assert_eq!(preview.scope.operation, Operation::ReplaceText);
    assert_eq!(preview.before, original);
    assert_ne!(preview.after, original);
    let edit = preview.edit_target;
    let replacement = "Meet at the harbor at eleven. ⚓\n";
    assert_eq!(
        example
            .edit_preview(TIDE, &edit, replacement)
            .expect_err("wrong recipient cannot change the preview")
            .kind,
        ResultKind::WrongTarget
    );
    example
        .edit_preview(HARBOR, &edit, replacement)
        .expect("valid edited preview");
    assert_eq!(
        example.activate(HARBOR, &before_edit).kind,
        ResultKind::Stale
    );
    assert_eq!(example.document(HARBOR).text, original);

    let updated = approve(&example);
    assert_eq!(
        example.activate(TIDE, &updated).kind,
        ResultKind::WrongTarget
    );
    assert_eq!(example.document(TIDE).text, other);
    assert!(example.document(TIDE).revoke.is_none());
    let applied = example.activate(HARBOR, &updated);
    assert_eq!(applied.kind, ResultKind::Applied);
    assert_eq!(example.result(), Some(applied));
    assert!(example.preview().is_none());
    assert_eq!(example.document(HARBOR).text, replacement);
    assert!(example.document(HARBOR).revoke.is_some());
    assert_eq!(example.activate(HARBOR, &updated).kind, ResultKind::Stale);

    let undo = example
        .document(HARBOR)
        .undo
        .expect("one scoped undo is available");
    assert_eq!(example.activate(TIDE, &undo).kind, ResultKind::WrongTarget);
    assert_eq!(example.activate(HARBOR, &undo).kind, ResultKind::Undone);
    assert_eq!(example.document(HARBOR).text, original);
    assert_eq!(example.document(TIDE).text, other);
    assert!(example.document(HARBOR).undo.is_none());
    assert_eq!(example.activate(HARBOR, &undo).kind, ResultKind::Stale);
}

#[test]
fn successive_approved_edits_undo_through_the_session_history() {
    let mut example = Example::default();
    let original = example.document(HARBOR).text;
    let intermediate = "Meet at the harbor at noon.\n";
    let final_text = "Meet at the harbor at one.\n";

    for replacement in [intermediate, final_text] {
        example.request(HARBOR);
        let edit = example
            .preview()
            .expect("edit request is displayed")
            .edit_target;
        example
            .edit_preview(HARBOR, &edit, replacement)
            .expect("replacement fits the preview");
        let decision = approve(&example);
        assert_eq!(
            example.activate(HARBOR, &decision).kind,
            ResultKind::Applied
        );
        assert_eq!(example.document(HARBOR).text, replacement);
    }

    for expected in [intermediate, original.as_str()] {
        let undo = example
            .document(HARBOR)
            .undo
            .expect("a prior edit is available to undo");
        assert_eq!(example.activate(HARBOR, &undo).kind, ResultKind::Undone);
        assert_eq!(example.document(HARBOR).text, expected);
    }
    assert!(example.document(HARBOR).undo.is_none());
}

#[test]
fn refresh_and_denial_retire_decisions_even_for_the_same_scope() {
    let mut example = Example::default();
    let original = example.document(HARBOR).text;
    example.request(HARBOR);
    let previous = approve(&example);
    let previous_edit = example.preview().expect("original request").edit_target;
    example.request(HARBOR);
    let [deny, allow] = example.preview().expect("refreshed request").choices;
    let mut other_example = Example::default();
    other_example.request(HARBOR);
    assert_eq!(
        other_example.activate(HARBOR, &allow).kind,
        ResultKind::Stale
    );
    assert_eq!(example.activate(HARBOR, &previous).kind, ResultKind::Stale);
    assert_eq!(
        example
            .edit_preview(HARBOR, &previous_edit, "late input")
            .expect_err("old preview callback")
            .kind,
        ResultKind::Stale
    );
    assert_eq!(example.activate(HARBOR, &deny).kind, ResultKind::Denied);
    assert_eq!(example.activate(HARBOR, &allow).kind, ResultKind::Stale);
    assert!(example.preview().is_none());
    assert_eq!(example.document(HARBOR).text, original);
    assert!(example.document(HARBOR).revoke.is_none());
    assert!(example.document(HARBOR).undo.is_none());
}

#[test]
fn revoke_retires_matching_review_and_preserves_local_undo() {
    let mut example = Example::default();
    let original = example.document(HARBOR).text;
    for target in [HARBOR, TIDE] {
        example.request(target);
        let allow = approve(&example);
        assert_eq!(example.activate(target, &allow).kind, ResultKind::Applied);
    }
    let applied = example.document(HARBOR).text;
    example.request(HARBOR);
    let pending = approve(&example);
    let revoke = example
        .document(HARBOR)
        .revoke
        .expect("harbor grant is active");
    assert_eq!(
        example.activate(TIDE, &revoke).kind,
        ResultKind::WrongTarget
    );
    assert_eq!(example.activate(HARBOR, &revoke).kind, ResultKind::Revoked);
    assert!(example.document(TIDE).revoke.is_some());
    assert!(example.preview().is_none());
    assert_eq!(example.activate(HARBOR, &pending).kind, ResultKind::Stale);
    let harbor = example.document(HARBOR);
    assert!(harbor.revoke.is_none());
    assert_eq!(harbor.text, applied);
    let undo = harbor.undo.expect("local undo survives revocation");
    assert_eq!(example.activate(HARBOR, &undo).kind, ResultKind::Undone);
    assert_eq!(example.document(HARBOR).text, original);
}

#[test]
fn no_change_preserves_undo_and_invalid_input_preserves_preview() {
    let mut example = Example::default();
    let original = example.document(HARBOR).text;
    example.request(HARBOR);
    let decision = approve(&example);
    assert_eq!(
        example.activate(HARBOR, &decision).kind,
        ResultKind::Applied
    );
    let applied = example.document(HARBOR).text;
    example.request(HARBOR);
    let edit = example.preview().expect("second request").edit_target;
    for invalid in ["\0".to_owned(), "x".repeat(1025)] {
        assert_eq!(
            example
                .edit_preview(HARBOR, &edit, &invalid)
                .expect_err("invalid preview is refused")
                .kind,
            ResultKind::InvalidPreview
        );
        assert_eq!(example.preview().expect("request remains").after, applied);
    }
    let decision = approve(&example);
    assert_eq!(
        example.activate(HARBOR, &decision).kind,
        ResultKind::NoChange
    );
    assert_eq!(example.document(HARBOR).text, applied);
    let undo = example
        .document(HARBOR)
        .undo
        .expect("no change preserves the prior edit");
    assert_eq!(example.activate(HARBOR, &undo).kind, ResultKind::Undone);
    assert_eq!(example.document(HARBOR).text, original);
}

#[test]
fn local_undo_retires_preview_until_explicit_refresh_and_fresh_consent() {
    let mut example = Example::default();
    let original = example.document(TIDE).text;
    example.request(TIDE);
    let allow = approve(&example);
    assert_eq!(example.activate(TIDE, &allow).kind, ResultKind::Applied);
    example.request(TIDE);
    let retired = approve(&example);
    let retired_edit = example.preview().expect("pending preview").edit_target;
    let undo = example
        .document(TIDE)
        .undo
        .expect("local edit can be undone");
    assert_eq!(example.activate(TIDE, &undo).kind, ResultKind::Undone);

    assert!(example.preview().is_none());
    assert_eq!(example.refresh_target(), Some(TIDE));
    assert_eq!(
        example
            .edit_preview(TIDE, &retired_edit, "Queued input")
            .expect_err("retired field cannot update the preview")
            .kind,
        ResultKind::Stale
    );
    assert_eq!(example.activate(TIDE, &retired).kind, ResultKind::Stale);
    assert_eq!(example.document(TIDE).text, original);
    assert!(example.document(TIDE).undo.is_none());

    example.request(TIDE);
    assert_eq!(example.refresh_target(), None);
    let preview = example.preview().expect("refreshed preview");
    assert_eq!(preview.before, original);
    let proposed = preview.after.to_owned();
    assert_eq!(example.document(TIDE).text, original);
    assert_eq!(example.activate(TIDE, &retired).kind, ResultKind::Stale);
    let fresh = approve(&example);
    assert_eq!(example.activate(TIDE, &fresh).kind, ResultKind::Applied);
    assert_eq!(example.document(TIDE).text, proposed);
}

#[test]
fn disk_refusal_preserves_the_edit_grant_preview_and_history() {
    let mut example = Example::default();
    example.request(HARBOR);
    let retired = approve(&example);
    assert_eq!(example.activate(HARBOR, &retired).kind, ResultKind::Applied);
    let applied = example.document(HARBOR).text;

    example.request(HARBOR);
    let current = approve(&example);
    let refusal = example.request_disk(HARBOR);
    assert_eq!(refusal.kind, ResultKind::DiskRefused);
    assert_eq!(refusal.scope.operation, Operation::DiskAccess);
    assert_eq!(refusal.scope.target, HARBOR);
    assert_eq!(example.result(), Some(refusal));
    assert!(example.is_current(&current));
    assert!(!example.is_current(&retired));
    let expired = example.activate(HARBOR, &retired);
    assert_eq!(expired.kind, ResultKind::Stale);
    assert_eq!(
        example.outcome_message(expired),
        "Earlier approval expired. Nothing changed. Review the current edit."
    );
    let wrong = example.activate(TIDE, &current);
    assert_eq!(wrong.kind, ResultKind::WrongTarget);
    assert_eq!(
        example.outcome_message(wrong),
        "Tried Tide log. This decision applies to Harbor notes. Nothing changed."
    );
    assert_eq!(example.document(HARBOR).text, applied);
    assert!(example.document(HARBOR).revoke.is_some());
    assert!(example.document(HARBOR).undo.is_some());
    assert_eq!(
        example.activate(HARBOR, &current).kind,
        ResultKind::NoChange
    );
}
