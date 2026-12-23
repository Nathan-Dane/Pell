use pell_views::{
    patterns::{Action, Decision, Example, SAVE_LABELS, Sample, State, View},
    tool::Tool,
};
use std::collections::HashSet;

fn ids(view: &View) -> Vec<Action> {
    view.choices
        .iter()
        .map(|choice| choice.decision.id())
        .collect()
}

fn decision(view: &View, action: Action) -> &Decision {
    &view
        .choices
        .iter()
        .find(|choice| choice.decision.id() == action)
        .expect("available action")
        .decision
}

fn choose(example: &mut Example, action: Action) {
    let view = example.view().expect("open example");
    let current = decision(&view, action);
    assert!(example.activate(current));
    assert!(!example.activate(current));
}

#[test]
fn launchers_offer_named_choices_and_reachable_focus() {
    let mut launchers = HashSet::new();
    for example in Example::launchers() {
        let label = example.launcher_label();
        assert!(!label.is_empty() && launchers.insert(label));
        let view = example.view().expect("open");
        let mut names = HashSet::new();
        let mut actions = HashSet::new();
        for choice in &view.choices {
            assert!(!choice.label.is_empty());
            assert!(!choice.accessible_name.is_empty());
            assert!(names.insert(&choice.accessible_name));
            assert!(actions.insert(choice.decision.id()));
        }
        assert!(actions.contains(&view.preferred_focus));
    }
}

#[test]
fn choices_name_their_tools_and_plain_answers_have_none() {
    let tool = |view: &View, action| {
        let mut choices = view.choices.iter();
        let choice = choices.find(|choice| choice.decision.id() == action);
        choice.expect("offered choice").tool
    };
    let mut example = Example::new(Sample::Conflict);
    let conflict = example.view().expect("conflict");
    assert_eq!(tool(&conflict, Action::Cancel), None);
    assert_eq!(tool(&conflict, Action::Compare), Some(Tool::Compare));
    assert_eq!(tool(&conflict, Action::SaveAs), Some(Tool::SaveCopy));
    choose(&mut example, Action::Compare);
    let versions = example.view().expect("comparison");
    assert_eq!(tool(&versions, Action::Back), Some(Tool::Back));
    assert_eq!(tool(&versions, Action::KeepOne), None);
    choose(&mut example, Action::KeepOne);
    let versions = example.view().expect("versions to keep");
    // Replacing the disk version and dropping edits lose different things.
    assert_eq!(
        tool(&versions, Action::ReplaceDisk),
        Some(Tool::ReplaceFile)
    );
    assert_eq!(tool(&versions, Action::UseDisk), Some(Tool::Discard));
}

#[test]
fn draft_backup_preserves_conflict_and_retires_the_previous_choices() {
    use Action::*;
    let mut example = Example::new(Sample::Conflict);
    let before = example.view().expect("conflict");
    choose(&mut example, SimulateCheckpoint);
    let backed_up = example.view().expect("backed-up conflict");
    assert_eq!(backed_up.state, State::Conflict);
    assert_eq!(backed_up.title, before.title);
    assert_eq!(backed_up.message, before.message);
    assert_eq!(backed_up.notice, Some("Draft backed up locally"));
    assert_eq!(ids(&backed_up), [Cancel, Compare, SaveAs]);
    assert!(!example.activate(decision(&before, SaveAs)));
    choose(&mut example, Compare);
    assert_eq!(example.view().expect("comparison").notice, backed_up.notice);
    choose(&mut example, Back);
    assert_eq!(example.view().expect("conflict").notice, backed_up.notice);
    example.reopen();
    assert_eq!(example.view().expect("reopened conflict").notice, None);
}

#[test]
fn disk_change_retires_old_choices_and_refresh_binds_every_outcome_to_the_latest_disk() {
    use Action::*;
    for resolution in [UseDisk, ReplaceDisk, SaveAs] {
        let mut example = Example::new(Sample::Conflict);
        choose(&mut example, SimulateCheckpoint);
        choose(&mut example, Compare);
        choose(&mut example, KeepOne);
        choose(&mut example, UseDisk);
        let old_use_disk = example.view().expect("original disk confirmation");
        choose(&mut example, Back);
        choose(&mut example, ReplaceDisk);
        let old_replace_disk = example.view().expect("original replacement confirmation");
        choose(&mut example, Back);
        choose(&mut example, Back);
        choose(&mut example, SaveAs);
        let old_naming = example.view().expect("original copy naming");
        choose(&mut example, Back);
        let old_compact = example.view().expect("original compact comparison");
        let old_roomy = example
            .view_with_comparison_space(true)
            .expect("original roomy comparison");
        choose(&mut example, SimulateDiskChange);
        let stale = example.view().expect("stale comparison");
        assert_eq!(stale.state, State::StaleComparison);
        assert_eq!(stale.title, "Comparison out of date");
        assert_eq!(stale.notice, Some("Draft backed up locally"));
        assert_eq!(stale.preferred_focus, Back);
        assert_eq!(stale.versions[0].label, "Previous disk version");
        assert_eq!(stale.versions[0].detail, "09:40");
        assert!(
            stale.versions[0]
                .accessible_changes()
                .starts_with("Previous disk version · 09:40.")
        );
        assert_eq!(stale.versions[0].text, old_compact.versions[0].text);
        for roomy in [false, true] {
            let view = example
                .view_with_comparison_space(roomy)
                .expect("stale comparison");
            assert_eq!(ids(&view), [Back, RefreshComparison]);
        }
        for choice in old_compact.choices.iter().chain(&old_roomy.choices) {
            assert!(!example.activate(&choice.decision));
        }
        assert!(!example.submit_copy(decision(&old_naming, SaveCopy), "Field notes copy.md"));

        choose(&mut example, RefreshComparison);
        let fresh = example
            .view_with_comparison_space(true)
            .expect("refreshed comparison");
        assert_eq!(fresh.preferred_focus, Back);
        assert_eq!(fresh.versions[0].label, "On disk");
        assert_eq!(fresh.versions[0].detail, "Modified 09:44");
        assert!(fresh.versions[0].text.starts_with("Twenty"));
        assert_eq!(
            fresh.versions[0].accessible_changes(),
            "On disk · Modified 09:44. Changed text: Twenty, outer, dusk"
        );
        assert_eq!(fresh.versions[1].text, old_compact.versions[1].text);
        assert!(!example.activate(decision(&stale, RefreshComparison)));
        assert!(!example.activate(decision(&old_roomy, resolution)));
        assert!(example.activate(decision(&fresh, resolution)));
        match resolution {
            UseDisk => {
                assert_eq!(example.view().expect("discard edits prompt").notice, None);
                assert!(!example.activate(decision(&old_use_disk, ConfirmUseDisk)));
                choose(&mut example, ConfirmUseDisk);
            }
            ReplaceDisk => {
                assert!(!example.activate(decision(&old_replace_disk, ConfirmReplaceDisk)));
                choose(&mut example, ConfirmReplaceDisk);
            }
            SaveAs => {
                assert!(
                    !example.submit_copy(decision(&old_naming, SaveCopy), "Field notes copy.md")
                );
                name_copy(&mut example, "Field notes copy.md");
            }
            _ => unreachable!(),
        }
        let resolved = example.view().expect("resolved comparison");
        match resolution {
            ReplaceDisk => {
                assert_eq!(resolved.state, State::KeptEdits);
                assert_eq!(resolved.versions[0].text, fresh.versions[1].text);
            }
            UseDisk | SaveAs => {
                assert_eq!(
                    resolved.state,
                    if resolution == UseDisk {
                        State::KeptDisk
                    } else {
                        State::KeptBoth
                    }
                );
                assert_eq!(resolved.versions[0].text, fresh.versions[0].text);
                assert_eq!(resolved.versions[0].detail, "On disk · 09:44");
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn conflict_compares_two_labelled_versions_with_separate_changed_ranges() {
    use Action::*;
    let mut example = Example::new(Sample::Conflict);
    let conflict = example.view().expect("conflict");
    assert_eq!(
        ids(&conflict),
        [Cancel, Compare, SaveAs, SimulateCheckpoint]
    );
    assert_eq!(conflict.preferred_focus, Cancel);
    assert!(conflict.message.contains("disk") && conflict.message.contains("unsaved"));
    assert!(conflict.error.is_none());
    assert_eq!(
        conflict.heading_summary(),
        "Compare versions or save your edits as a copy."
    );

    choose(&mut example, Compare);
    let comparison = example.view().expect("comparison");
    assert_eq!(comparison.file_name, conflict.file_name);
    assert_eq!(
        ids(&comparison),
        [Back, KeepOne, SaveAs, SimulateDiskChange]
    );
    assert!(comparison.comparison_resolution().is_none());
    assert_eq!(comparison.preferred_focus, Back);
    assert_eq!(comparison.choices[2].label, SAVE_LABELS[0]);
    assert_eq!(comparison.keep_both_hint(), Some("Keep both"));
    assert!(
        example
            .view_with_comparison_space(true)
            .expect("roomy comparison")
            .comparison_resolution()
            .is_some()
    );

    let [disk, edited] = comparison.versions.as_ref() else {
        panic!("expected two versions");
    };
    for (version, label, detail, expected_changes) in [
        (
            disk,
            "On disk",
            "Modified 09:40",
            &["Twelve", "west", "dawn"][..],
        ),
        (
            edited,
            "Your edits",
            "This window · Unsaved · 09:42",
            &["Fifteen", "east", "noon", "Bring the field guide."][..],
        ),
    ] {
        assert_eq!(version.label, label);
        assert!(
            version
                .changed
                .windows(2)
                .all(|pair| pair[0].end < pair[1].start)
        );
        let name = version.accessible_name();
        assert!(name.starts_with(label));
        assert!(name.contains(detail));
        assert!(name.ends_with(version.text));
        let changes: Vec<_> = version
            .changed
            .iter()
            .map(|range| &version.text[range.clone()])
            .collect();
        assert_eq!(changes.as_slice(), expected_changes);
    }
    choose(&mut example, Back);
    assert!(!example.activate(decision(&conflict, SaveAs)));
    assert!(!example.activate(decision(&comparison, SaveAs)));
}

#[test]
fn save_a_copy_keeps_both_versions_only_after_submission() {
    use Action::*;
    for from_comparison in [false, true] {
        let mut example = Example::new(Sample::Conflict);
        if from_comparison {
            choose(&mut example, Compare);
        }
        let origin = example.view().expect("copy origin");
        choose(&mut example, SaveAs);
        let naming = example.view().expect("copy name");
        assert_eq!(naming.state, State::CopyName { from_comparison });
        assert!(naming.proposed_copy_name.is_some());
        assert_eq!(ids(&naming), [Back, SaveCopy]);
        assert_eq!(naming.preferred_focus, Back);

        choose(&mut example, Back);
        assert_eq!(example.view().expect("returned").state, origin.state);
        choose(&mut example, SaveAs);
        let current = example.view().expect("new naming screen");
        let retired = decision(&naming, SaveCopy);
        let save = decision(&current, SaveCopy);
        let name = "North pier — revised 🐦.md";
        assert!(!example.is_current(retired));
        assert!(!example.submit_copy(retired, name));
        assert!(!example.activate(save));
        for invalid in [
            "",
            "  ",
            "../copy.md",
            "sub\\copy.md",
            origin.file_name.expect("original filename"),
        ] {
            assert!(!example.submit_copy(save, invalid));
        }
        assert!(example.submit_copy(save, name));
        assert!(!example.submit_copy(save, name));
        let result = example.view().expect("both versions kept");
        assert_eq!(result.state, State::KeptBoth);
        assert_eq!(result.file_name, None);
        assert_eq!(result.preferred_focus, Done);
        assert_eq!(ids(&result), [Done]);
        let [disk, edited] = result.versions.as_ref() else {
            panic!("expected both versions in the outcome");
        };
        assert_eq!(Some(disk.label.as_ref()), origin.file_name);
        assert_eq!(disk.detail, "On disk · 09:40");
        assert!(disk.accessible_name().contains(disk.detail));
        assert_eq!(edited.label, name);
        assert_eq!(edited.detail, "Saved copy");
        assert!(edited.accessible_name().starts_with(edited.label.as_ref()));
        assert!(edited.accessible_name().contains(edited.detail));
        assert!(!edited.accessible_name().contains("Unsaved"));
        choose(&mut example, Done);
        assert!(example.view().is_none());
    }
}

#[test]
fn keep_one_requires_fresh_confirmation_and_returns_one_step_at_a_time() {
    use Action::*;
    for (request, confirm, result, retained, detail) in [
        (
            UseDisk,
            ConfirmUseDisk,
            State::KeptDisk,
            0,
            "On disk · 09:40",
        ),
        (
            ReplaceDisk,
            ConfirmReplaceDisk,
            State::KeptEdits,
            1,
            "Saved to the original file",
        ),
    ] {
        let mut example = Example::new(Sample::Conflict);
        choose(&mut example, Compare);
        let comparison = example.view().expect("comparison");
        choose(&mut example, KeepOne);
        let alternatives = example.view().expect("keep one");
        assert_eq!(ids(&alternatives), [Back, UseDisk, ReplaceDisk]);
        assert_eq!(alternatives.preferred_focus, Back);

        choose(&mut example, request);
        let prompt = example.view().expect("confirm loss");
        assert_eq!(prompt.file_name, comparison.file_name);
        assert!(prompt.message.contains("lose"));
        assert_eq!(ids(&prompt), [Back, confirm]);
        assert_eq!(prompt.preferred_focus, Back);
        choose(&mut example, Back);
        assert_eq!(example.view().expect("alternatives").state, State::KeepOne);
        choose(&mut example, Back);
        assert_eq!(example.view().expect("comparison").state, comparison.state);

        choose(&mut example, KeepOne);
        choose(&mut example, request);
        assert!(!example.activate(decision(&prompt, Back)));
        assert!(!example.activate(decision(&prompt, confirm)));
        choose(&mut example, confirm);
        let resolved = example.view().expect("resolved");
        assert_eq!(resolved.state, result);
        assert_eq!(resolved.file_name, None);
        assert_eq!(resolved.preferred_focus, Done);
        assert_eq!(ids(&resolved), [Done]);
        let [version] = resolved.versions.as_ref() else {
            panic!("expected one persisted version");
        };
        assert_eq!(version.text, comparison.versions[retained].text);
        assert_eq!(Some(version.label.as_ref()), comparison.file_name);
        assert_eq!(version.detail, detail);
        assert!(
            version
                .accessible_name()
                .starts_with(version.label.as_ref())
        );
        assert!(version.accessible_name().contains(detail));
        assert!(!version.accessible_name().contains("Unsaved"));
        choose(&mut example, Done);
        example.reopen();
        assert!(!example.activate(decision(&prompt, confirm)));
        assert_eq!(
            example.view().expect("fresh simulation").state,
            State::Conflict
        );
    }
}

#[test]
fn roomy_comparison_offers_both_loss_choices_directly() {
    use Action::*;
    for (request, confirm) in [(UseDisk, ConfirmUseDisk), (ReplaceDisk, ConfirmReplaceDisk)] {
        let mut example = Example::new(Sample::Conflict);
        choose(&mut example, Compare);
        let comparison = example
            .view_with_comparison_space(true)
            .expect("roomy comparison");
        assert_eq!(
            ids(&comparison),
            [Back, UseDisk, ReplaceDisk, SaveAs, SimulateDiskChange]
        );
        assert_eq!(comparison.preferred_focus, Back);
        assert!(example.activate(decision(&comparison, request)));

        let confirmation = example.view().expect("confirmation");
        assert_eq!(ids(&confirmation), [Back, confirm]);
        assert_eq!(confirmation.preferred_focus, Back);
        choose(&mut example, Back);
        let compact = example.view().expect("comparison after resize");
        assert_eq!(ids(&compact), [Back, KeepOne, SaveAs, SimulateDiskChange]);
        assert!(!example.activate(decision(&confirmation, confirm)));
        assert!(!example.activate(decision(&comparison, request)));
    }
}

#[test]
fn save_failure_preserves_slot_error_and_focus_through_retry_and_comparison() {
    use Action::*;
    let mut example = Example::new(Sample::SaveFailed);
    let failure = Example::new(Sample::SaveFailed).view().expect("failure");
    assert!(failure.error.is_some());
    assert_eq!(
        failure.heading_summary(),
        "Your unsaved edits are still here."
    );
    assert_eq!(failure.error_summary(), Some("The folder is read-only."));
    let [save_copy_label, retry_label] = SAVE_LABELS;
    assert_eq!(save_copy_label, "Save a copy…");
    assert_eq!(retry_label, "Retry");
    for _ in 0..2 {
        let retry = example.view().expect("retry");
        assert_eq!(retry.state, State::SaveFailed);
        assert_eq!(retry.error, failure.error);
        assert_eq!(ids(&retry), [Cancel, Compare, AlternateLocation, SaveAs]);
        assert_eq!(retry.preferred_focus, SaveAs);
        assert_eq!(retry.choices[3].label, retry_label);
        assert!(retry.choices[3].accessible_name.contains(retry_label));
        assert!(retry.choices[3].accessible_name.contains("copy"));
        assert!(!example.activate(decision(&failure, SaveAs)));
        choose(&mut example, SaveAs);
        assert!(!example.activate(decision(&retry, Cancel)));
        choose(&mut example, Compare);
        let comparison = example.view().expect("comparison after failure");
        assert_eq!(ids(&comparison), [Back, SaveAs]);
        assert_eq!(comparison.choices[1].label, save_copy_label);
        assert!(
            comparison.choices[1]
                .accessible_name
                .contains(save_copy_label)
        );
        choose(&mut example, Back);
    }
    choose(&mut example, Cancel);
    assert!(example.view().is_none());
}

fn launch(state: State) -> Example {
    Example::launchers()
        .into_iter()
        .find(|example| example.view().is_some_and(|view| view.state == state))
        .expect("matching launcher")
}

fn name_copy(example: &mut Example, name: &str) {
    let naming = example.view().expect("naming");
    let submit = decision(&naming, Action::SaveCopy);
    assert!(example.submit_copy(submit, name));
    assert!(!example.submit_copy(submit, name));
}

#[test]
fn missing_disk_has_safe_exit_and_save_as_with_no_comparison() {
    use Action::*;
    let mut example = launch(State::Missing);
    let missing = example.view().expect("missing");
    assert_eq!(ids(&missing), [Cancel, SaveAs]);
    assert_eq!(missing.preferred_focus, Cancel);
    assert!(missing.versions.is_empty());
    choose(&mut example, Cancel);
    assert!(example.view().is_none());
    example.reopen();
    assert!(!example.activate(decision(&missing, SaveAs)));
    choose(&mut example, SaveAs);
    choose(&mut example, Back);
    assert_eq!(example.view().expect("back").state, State::Missing);

    choose(&mut example, SaveAs);
    name_copy(&mut example, "Recreated notes.md");
    let saved = example.view().expect("receipt");
    assert_eq!(saved.state, State::SavedCopy);
    assert_eq!(
        saved.destination.as_deref(),
        Some("Survey / Field notes / Recreated notes.md")
    );
    choose(&mut example, SimulateEdit);
    let newer = example.view().expect("modified after receipt");
    assert_eq!(newer.state, State::ModifiedAfterSave);
    assert_eq!(newer.destination, saved.destination);
}

#[test]
fn named_copy_failure_retries_the_exact_target_and_can_change_location() {
    use Action::*;
    let mut example = Example::new(Sample::SaveFailed);
    choose(&mut example, Compare);
    let comparison = example.view().expect("comparison");
    choose(&mut example, SaveAs);
    choose(&mut example, Back);
    assert_eq!(example.view().expect("returned").state, comparison.state);
    choose(&mut example, SaveAs);
    let name = "North pier — revised.md";
    name_copy(&mut example, name);
    let failed = example.view().expect("failed named copy");
    assert_eq!(failed.state, State::SaveFailed);
    assert_eq!(
        failed.destination.as_deref(),
        Some("Survey / Field notes / North pier — revised.md")
    );
    choose(&mut example, SaveAs);
    assert_eq!(
        example.view().expect("retry").destination,
        failed.destination
    );
    choose(&mut example, AlternateLocation);
    let alternate = example.view().expect("alternate naming");
    assert_eq!(alternate.destination.as_deref(), Some("Survey / Exports"));
    assert_eq!(alternate.proposed_copy_name.as_deref(), Some(name));
    choose(&mut example, Back);
    assert_eq!(
        example.view().expect("backed out").destination,
        failed.destination
    );
    choose(&mut example, AlternateLocation);
    name_copy(&mut example, name);
    let result = example.view().expect("both versions");
    assert_eq!(result.state, State::KeptBoth);
    assert_eq!(result.versions[1].label, name);
    assert_eq!(
        result.destination.as_deref(),
        Some("Survey / Exports / North pier — revised.md")
    );
}

#[test]
fn interrupted_leave_keeps_its_request_through_backout_retry_and_stale_refusal() {
    use Action::*;
    let mut example = launch(State::LeaveStart);
    let requests: Vec<_> = ids(&example.view().expect("leave launcher"))
        .into_iter()
        .filter_map(|action| match action {
            RequestLeave(leave) => Some(leave),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 3);
    for (leave, (after_saving, next, paused)) in requests.into_iter().zip([
        (
            "After saving · New note",
            "Next · New note",
            "Opening a new note is paused",
        ),
        (
            "After saving · Open Tide log.md",
            "Next · Open Tide log.md",
            "Opening Tide log.md is paused",
        ),
        (
            "After saving · Close note",
            "Next · Close note",
            "Closing the note is paused",
        ),
    ]) {
        example.reopen();
        choose(&mut example, RequestLeave(leave));
        let pending = example.view().expect("pending leave");
        assert_eq!(pending.state, State::LeavePending(leave));
        assert_eq!(pending.pending_action, Some(after_saving));
        choose(&mut example, SaveAs);
        choose(&mut example, Back);
        assert_eq!(example.view().expect("cancelled name").state, pending.state);
        choose(&mut example, SaveAs);
        let name = example
            .view()
            .expect("naming")
            .proposed_copy_name
            .expect("proposed filename");
        name_copy(&mut example, &name);
        choose(&mut example, SaveAs);
        choose(&mut example, AlternateLocation);
        name_copy(&mut example, &name);
        let old_prompt = example.view().expect("occupied destination");
        assert_eq!(old_prompt.state, State::ConfirmCopyReplacement);
        assert_eq!(old_prompt.preferred_focus, Back);
        assert_eq!(
            old_prompt.destination.as_deref(),
            Some(format!("Survey / Exports / {name}").as_str())
        );
        assert_eq!(old_prompt.pending_action, pending.pending_action);
        choose(&mut example, Back);
        name_copy(&mut example, &name);
        assert!(!example.activate(decision(&old_prompt, ConfirmCopyReplacement)));
        let prompt = example.view().expect("fresh confirmation");
        choose(&mut example, SimulateEdit);
        assert_eq!(
            example.view().expect("paused confirmation").pending_action,
            Some(paused)
        );
        assert!(!example.activate(decision(&prompt, ConfirmCopyReplacement)));
        choose(&mut example, ConfirmCopyReplacement);
        let stale = example.view().expect("stale refusal");
        assert_eq!(stale.state, State::StaleCopy);
        assert_eq!(stale.pending_action, Some(paused));
        assert_eq!(stale.destination, old_prompt.destination);
        assert_eq!(ids(&stale), [Back]);
        choose(&mut example, Back);
        name_copy(&mut example, &name);
        choose(&mut example, ConfirmCopyReplacement);
        let saved = example.view().expect("receipt before leave");
        assert_eq!(saved.state, State::SavedCopy);
        assert_eq!(saved.destination, stale.destination);
        assert_eq!(saved.pending_action, Some(next));
        choose(&mut example, ContinueLeave);
        assert_eq!(
            example.view().expect("left").state,
            State::LeaveCompleted(leave)
        );
    }
}

#[test]
fn newer_edits_after_the_receipt_retire_continue_leave() {
    use Action::*;
    let mut example = launch(State::LeaveStart);
    let request = example.view().expect("leave launcher").choices[1]
        .decision
        .clone();
    assert!(example.activate(&request));
    choose(&mut example, SaveAs);
    name_copy(&mut example, "New note.md");
    choose(&mut example, AlternateLocation);
    name_copy(&mut example, "New note.md");
    let receipt = example.view().expect("receipt");
    choose(&mut example, SimulateEdit);
    assert!(!example.activate(decision(&receipt, ContinueLeave)));
    let modified = example.view().expect("newer edits");
    assert_eq!(modified.state, State::ModifiedAfterSave);
    assert_eq!(ids(&modified), [Back]);
    assert_eq!(
        modified.pending_action,
        Some("Opening a new note is paused")
    );
    assert_eq!(modified.message, "Only the earlier edits were saved.");
    choose(&mut example, Back);
    assert!(matches!(
        example.view().expect("pending").state,
        State::LeavePending(_)
    ));
    choose(&mut example, SaveAs);
    name_copy(&mut example, "New note.md");
    assert_eq!(
        example.view().expect("new replacement request").state,
        State::ConfirmCopyReplacement
    );
}

#[test]
fn interrupted_leave_keeps_earlier_saved_destinations_occupied_after_back() {
    use Action::*;
    let mut example = launch(State::LeaveStart);
    let start = example.view().expect("leave launcher");
    let request = start
        .choices
        .iter()
        .find(|choice| matches!(choice.decision.id(), RequestLeave(_)))
        .expect("leave request");
    choose(&mut example, request.decision.id());

    choose(&mut example, SaveAs);
    name_copy(&mut example, "Survey alpha.md");
    choose(&mut example, AlternateLocation);
    name_copy(&mut example, "Survey alpha.md");
    let alpha = example.view().expect("first receipt");
    assert_eq!(alpha.state, State::SavedCopy);
    choose(&mut example, Back);

    choose(&mut example, SaveAs);
    name_copy(&mut example, "Survey bravo.md");
    let bravo = example.view().expect("second receipt");
    assert_eq!(bravo.state, State::SavedCopy);
    assert_ne!(bravo.destination, alpha.destination);
    choose(&mut example, Back);

    choose(&mut example, SaveAs);
    name_copy(&mut example, "SURVEY ALPHA.md");
    let replacement = example
        .view()
        .expect("earlier destination needs confirmation");
    assert_eq!(replacement.state, State::ConfirmCopyReplacement);
    assert_eq!(
        replacement.destination.as_deref(),
        Some("Survey / Exports / SURVEY ALPHA.md")
    );
    choose(&mut example, Back);
    assert!(!example.activate(decision(&replacement, ConfirmCopyReplacement)));
    let naming = example.view().expect("returned to naming");
    assert_eq!(
        naming.proposed_copy_name.as_deref(),
        Some("SURVEY ALPHA.md")
    );
    name_copy(&mut example, "SURVEY ALPHA.md");
    let revisited = example.view().expect("fresh confirmation");
    assert_eq!(revisited.state, State::ConfirmCopyReplacement);
    assert_eq!(revisited.destination, replacement.destination);
    choose(&mut example, ConfirmCopyReplacement);
    assert_eq!(
        example.view().expect("replacement receipt").state,
        State::SavedCopy
    );
}

#[test]
fn staged_leave_failure_retries_the_captured_name_and_retires_old_completions() {
    use Action::*;
    let mut example = launch(State::LeaveStart);
    choose(&mut example, ToggleStagedSaves);
    let close = leave_request(&example, "Close note");
    choose(&mut example, close);
    choose(&mut example, SaveAs);
    let naming = example.view().expect("naming");
    let submit = decision(&naming, SaveCopy);
    assert!(example.submit_copy(submit, "North pier.md"));
    let saving = example.view().expect("saving");
    assert_eq!(saving.state, State::SavingCopy);
    assert_eq!(saving.title, "Saving copy…");
    assert_eq!(saving.pending_action, Some("Next · Close"));
    assert_eq!(ids(&saving), [Cancel, AdvanceEdit, FinishSave]);
    assert!(!example.submit_copy(submit, "Another copy.md"));
    choose(&mut example, FinishSave);
    let failed = example.view().expect("failure");
    assert_eq!(failed.state, State::SaveFailed);
    assert_eq!(failed.destination, saving.destination);
    assert_eq!(failed.preferred_focus, SaveAs);
    assert_eq!(
        failed
            .choices
            .iter()
            .find(|c| c.decision.id() == SaveAs)
            .expect("retry choice")
            .label,
        "Retry"
    );
    choose(&mut example, SaveAs);
    let retry = example.view().expect("retry in flight");
    assert_eq!(retry.state, State::SavingCopy);
    assert_eq!(retry.destination, saving.destination);
    assert!(!example.activate(decision(&saving, FinishSave)));
    choose(&mut example, FinishSave);
    assert_eq!(
        example.view().expect("second failure").destination,
        failed.destination
    );
}

fn leave_request(example: &Example, label: &str) -> Action {
    example
        .view()
        .expect("leave launcher")
        .choices
        .into_iter()
        .find(|choice| choice.label == label)
        .expect("leave request")
        .decision
        .id()
}

fn staged_writable_copy(label: &str) -> (Example, Action) {
    use Action::*;
    let mut example = launch(State::LeaveStart);
    choose(&mut example, ToggleStagedSaves);
    let request = leave_request(&example, label);
    choose(&mut example, request);
    choose(&mut example, SaveAs);
    name_copy(&mut example, "North pier.md");
    choose(&mut example, FinishSave);
    choose(&mut example, AlternateLocation);
    name_copy(&mut example, "North pier.md");
    (example, request)
}

#[test]
fn staged_leave_with_newer_edits_requires_a_fresh_decision() {
    use Action::*;
    let (mut example, RequestLeave(leave)) = staged_writable_copy("Close note") else {
        panic!("close must request leave");
    };
    let saving = example.view().expect("saving");
    choose(&mut example, AdvanceEdit);
    let advanced = example.view().expect("saving earlier revision");
    assert_eq!(advanced.destination, saving.destination);
    assert_eq!(
        advanced.pending_action,
        Some("Newer edits pending · Close paused")
    );
    assert_eq!(ids(&advanced), ids(&saving));
    assert!(!example.activate(decision(&saving, FinishSave)));
    choose(&mut example, FinishSave);
    let review = example.view().expect("fresh decision");
    assert_eq!(review.state, State::ReviewNewerEdits(leave));
    assert_eq!(review.preferred_focus, Cancel);
    assert_eq!(ids(&review), [Cancel, SaveAs]);
    assert_eq!(review.pending_action, Some("Closing the note is paused"));
    assert_eq!(
        review.save_result.as_deref(),
        Some("Copy saved as North pier.md. Newer edits are unsaved.")
    );

    choose(&mut example, SaveAs);
    name_copy(&mut example, "North shore field notes — copy.md");
    let occupied = example.view().expect("replacement confirmation");
    assert_eq!(occupied.state, State::ConfirmCopyReplacement);
    assert_eq!(occupied.save_result, None);
    choose(&mut example, Back);
    choose(&mut example, Back);
    let returned = example.view().expect("returned to the fresh decision");
    assert_eq!(returned.state, review.state);
    assert_eq!(returned.pending_action, review.pending_action);
    assert_eq!(returned.save_result, review.save_result);
    assert!(!example.activate(decision(&occupied, ConfirmCopyReplacement)));

    choose(&mut example, SaveAs);
    name_copy(&mut example, "South pier.md");
    let changed = example.view().expect("new save attempt");
    assert_eq!(changed.state, State::SavingCopy);
    assert_eq!(changed.save_result, None);
    assert!(!example.activate(decision(&advanced, FinishSave)));
    choose(&mut example, Cancel);
    assert!(!example.activate(decision(&changed, FinishSave)));
    assert_eq!(
        example.view().expect("pending").state,
        State::LeavePending(leave)
    );
    choose(&mut example, Cancel);
    let RequestLeave(open) = leave_request(&example, "Open Tide log.md") else {
        panic!("open must request leave");
    };
    choose(&mut example, RequestLeave(open));
    assert!(!example.activate(decision(&changed, FinishSave)));
    assert_eq!(
        example.view().expect("new intent").state,
        State::LeavePending(open)
    );
}

#[test]
fn staged_open_and_new_pause_in_place_after_advancing_an_edit() {
    for (label, next, paused) in [
        ("New note", "Next · New", "Newer edits pending · New paused"),
        (
            "Open Tide log.md",
            "Next · Open",
            "Newer edits pending · Open paused",
        ),
    ] {
        let (mut example, _) = staged_writable_copy(label);
        assert_eq!(example.view().expect("saving").pending_action, Some(next));
        choose(&mut example, Action::AdvanceEdit);
        assert_eq!(
            example.view().expect("advanced").pending_action,
            Some(paused)
        );
    }
}

#[test]
fn unchanged_staged_copy_continues_the_captured_intent_once() {
    for label in ["New note", "Open Tide log.md", "Close note"] {
        let (mut example, Action::RequestLeave(leave)) = staged_writable_copy(label) else {
            panic!("launcher choice must request leave");
        };
        choose(&mut example, Action::FinishSave);
        let completed = example.view().expect("completed");
        assert_eq!(completed.state, State::LeaveCompleted(leave));
        assert_eq!(ids(&completed), [Action::Done]);
        assert_eq!(
            completed.save_result.as_deref(),
            Some("Copy saved as North pier.md.")
        );
    }
}

#[test]
fn duplicate_titles_are_distinct_and_only_fresh_confirmation_removes_one() {
    use Action::*;
    let mut example = Example::new(Sample::Recovery);
    let list = example.view().expect("list");
    let first = list.drafts[0];
    let second = list.drafts[1];
    assert_eq!(first.name, second.name);
    assert!(first.name.len() > 60);
    assert_ne!(first.id, second.id);
    assert_ne!(first.origin, second.origin);
    assert_ne!(first.modified, second.modified);
    assert!(!ids(&list).contains(&ConfirmDiscard(second.id)));
    assert_eq!(
        list.choices
            .iter()
            .find(|choice| choice.decision.id() == RequestDiscard(second.id))
            .expect("discard disclosure")
            .label,
        "Discard…"
    );
    for draft in [first, second] {
        let choice = list
            .choices
            .iter()
            .find(|c| c.decision.id() == RestoreCopy(draft.id))
            .expect("restore");
        for field in [draft.name, draft.origin, draft.modified] {
            assert!(choice.accessible_name.contains(field));
        }
    }
    choose(&mut example, RequestDiscard(second.id));
    let prompt = example.view().expect("confirm");
    assert_eq!(prompt.preferred_focus, Cancel);
    assert_eq!(ids(&prompt), [Cancel, ConfirmDiscard(second.id)]);
    assert_eq!(prompt.choices[1].label, "Discard draft");
    assert_eq!(prompt.drafts, [second]);
    assert!(!example.activate(decision(&list, RestoreCopy(first.id))));
    choose(&mut example, Cancel);
    assert_eq!(example.view().expect("list").drafts, list.drafts);
    choose(&mut example, RequestDiscard(second.id));
    assert!(!example.activate(decision(&prompt, ConfirmDiscard(second.id))));
    choose(&mut example, ConfirmDiscard(second.id));
    choose(&mut example, Close);
    example.reopen();
    let remaining = example.view().expect("remaining");
    assert_eq!(remaining.drafts, [first, list.drafts[2]]);
    choose(&mut example, RetryCheckpoint);
    for draft in remaining.drafts {
        choose(&mut example, RequestDiscard(draft.id));
        choose(&mut example, ConfirmDiscard(draft.id));
    }
    let empty = example.view().expect("empty");
    assert_eq!(empty.state, State::Empty);
    assert_eq!(ids(&empty), [Done]);
    assert!(empty.drafts.is_empty() && empty.error.is_none());
    choose(&mut example, Done);
    assert!(example.view().is_none());
    example.reopen();
    assert_eq!(example.view().expect("reopened").state, State::Empty);
}

#[test]
fn partial_recovery_retry_adds_only_the_unreadable_draft() {
    use Action::*;
    use pell_views::patterns::DraftId;
    let mut example = Example::new(Sample::Unreadable);
    let before = example.view().expect("partial recovery");
    assert!(
        before
            .error
            .expect("partial read warning")
            .contains("Lighthouse.md")
    );
    assert_eq!(before.preferred_focus, Close);
    assert!(!ids(&before).contains(&RestoreCopy(DraftId::Lighthouse)));
    assert_eq!(before.scroll_hint(false, false), None);
    assert_eq!(
        before.scroll_hint(true, false),
        Some("Scroll to see more above")
    );
    assert_eq!(
        before.scroll_hint(true, true),
        Some("Scroll to see more above and below")
    );
    choose(&mut example, RetryRead);
    let retry = example.view().expect("complete recovery list");
    assert_eq!(retry.state, State::Recovery);
    assert!(retry.error.is_none());
    assert!(retry.drafts.starts_with(&before.drafts));
    assert_eq!(retry.drafts.len(), before.drafts.len() + 1);
    assert_eq!(
        retry.drafts.last().expect("retried draft").id,
        DraftId::Lighthouse
    );
    assert!(!ids(&retry).contains(&RetryRead));
    assert!(!example.activate(decision(&before, RetryRead)));
    choose(&mut example, Close);
    assert!(example.view().is_none());
    example.reopen();
    assert_eq!(example.view().expect("reopened").drafts, retry.drafts);
    let draft = retry.drafts[0];
    assert!(!example.activate(decision(&retry, RestoreCopy(draft.id))));
    choose(&mut example, RestoreCopy(draft.id));
    let restored = example.view().expect("copy");
    assert_eq!(restored.state, State::Restored(draft.id));
    assert_eq!(restored.drafts, [draft]);
    assert!(restored.title.contains("unsaved copy"));
    choose(&mut example, Done);
    example.reopen();
    assert_eq!(example.view().expect("list").drafts, retry.drafts);
}

#[test]
fn unreadable_only_is_distinct_from_empty_and_retries_to_one_draft() {
    use Action::*;
    use pell_views::patterns::DraftId;
    let mut example = Example::new(Sample::Unreadable);
    let before = example.view().expect("partial list");
    for draft in before.drafts {
        choose(&mut example, RequestDiscard(draft.id));
        choose(&mut example, ConfirmDiscard(draft.id));
    }
    let unreadable = example.view().expect("unreadable draft remains");
    assert_eq!(unreadable.state, State::Unreadable);
    assert!(unreadable.error.is_some());
    assert_eq!(ids(&unreadable), [Close, RetryRead]);
    choose(&mut example, RetryRead);
    let single = example.view().expect("single draft");
    assert_eq!(single.state, State::Recovery);
    assert_eq!(single.drafts.len(), 1);
    assert_eq!(single.drafts[0].id, DraftId::Lighthouse);
    choose(&mut example, RequestDiscard(DraftId::Lighthouse));
    choose(&mut example, ConfirmDiscard(DraftId::Lighthouse));
    let empty = example.view().expect("empty recovery");
    assert_eq!(empty.state, State::Empty);
    assert!(empty.error.is_none());
    assert_eq!(ids(&empty), [Done]);
}

#[test]
fn checkpoint_failure_survives_dismissal_and_retry_preserves_every_draft() {
    use Action::*;
    let mut example = Example::new(Sample::Recovery);
    let failed = example.view().expect("checkpoint failure");
    let warning = failed.error.expect("checkpoint warning");
    assert!(warning.contains("sample checkpoint failed"));
    assert_eq!(failed.preferred_focus, Close);
    assert!(!ids(&failed).contains(&RetryRead));
    choose(&mut example, Close);
    example.reopen();
    assert_eq!(example.view().expect("dismissed").error, Some(warning));
    assert!(!example.activate(decision(&failed, RetryCheckpoint)));
    choose(&mut example, RetryCheckpoint);
    let recovered = example.view().expect("checkpoint retried");
    assert_eq!(recovered.state, State::Recovery);
    assert!(recovered.error.is_none());
    assert_eq!(
        recovered.notice,
        Some("Sample recovery checkpoint succeeded.")
    );
    assert_eq!(recovered.drafts, failed.drafts);
    assert!(!ids(&recovered).contains(&RetryCheckpoint));
    choose(&mut example, Close);
    example.reopen();
    assert!(example.view().expect("reopened").notice.is_none());
}

#[test]
fn checkpoint_failure_survives_removing_the_last_draft_and_reopening() {
    use Action::*;
    let mut example = Example::new(Sample::Recovery);
    let initial = example.view().expect("checkpoint failure");
    for draft in initial.drafts {
        choose(&mut example, RequestDiscard(draft.id));
        choose(&mut example, ConfirmDiscard(draft.id));
    }

    let empty = example
        .view()
        .expect("empty recovery with a failed checkpoint");
    assert_eq!(empty.state, State::Empty);
    assert!(empty.drafts.is_empty());
    assert_eq!(empty.error, initial.error);
    assert!(empty.error.is_some());
    assert_eq!(empty.preferred_focus, Done);
    assert_eq!(ids(&empty), [Done, RetryCheckpoint]);

    choose(&mut example, Done);
    assert!(example.view().is_none());
    example.reopen();
    let reopened = example.view().expect("reopened with failed checkpoint");
    assert_eq!(reopened.state, State::Empty);
    assert_eq!(reopened.error, empty.error);
    assert_eq!(reopened.preferred_focus, Done);
    assert_eq!(ids(&reopened), [Done, RetryCheckpoint]);
    assert!(!example.activate(decision(&empty, RetryCheckpoint)));

    choose(&mut example, RetryCheckpoint);
    let retried = example.view().expect("empty recovery after retry");
    assert_eq!(retried.state, State::Empty);
    assert!(retried.drafts.is_empty() && retried.error.is_none());
    assert_eq!(retried.preferred_focus, Done);
    assert_eq!(ids(&retried), [Done]);
}
