use pell_views::patterns::{Action, Decision, Example, SAVE_LABELS, Sample, State, View};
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
    for sample in Sample::ALL {
        assert!(!sample.label().is_empty() && launchers.insert(sample.label()));
        let view = Example::new(sample).view().expect("open");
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
fn conflict_preserves_slot_error_and_focus_through_retry_and_comparison() {
    use Action::*;
    let mut example = Example::new(Sample::Conflict);
    let conflict = example.view().expect("conflict");
    assert_eq!(ids(&conflict), [Cancel, Compare, SaveAs]);
    assert_eq!(conflict.preferred_focus, Cancel);
    assert!(conflict.message.contains("disk") && conflict.message.contains("unsaved"));
    let [save_copy_label, retry_label] = SAVE_LABELS;
    assert_eq!(save_copy_label, "Save a copy…");
    assert_eq!(retry_label, "Retry");
    assert_eq!(conflict.choices[2].label, save_copy_label);
    assert!(
        conflict.choices[2]
            .accessible_name
            .contains(save_copy_label)
    );
    assert!(conflict.error.is_none());
    choose(&mut example, Compare);
    let comparison = example.view().expect("comparison");
    assert!(comparison.title.contains("On disk"));
    assert!(comparison.message.contains("Unsaved note"));
    assert_eq!(ids(&comparison), [Back, SaveAs]);
    assert_eq!(comparison.preferred_focus, Back);
    assert_eq!(comparison.choices[1].label, save_copy_label);
    assert!(
        comparison.choices[1]
            .accessible_name
            .contains(save_copy_label)
    );
    choose(&mut example, Back);
    assert!(!example.activate(decision(&conflict, SaveAs)));
    assert!(!example.activate(decision(&comparison, SaveAs)));
    choose(&mut example, SaveAs);
    let failure = Example::new(Sample::SaveFailed).view().expect("failure");
    assert!(failure.error.is_some());
    for _ in 0..2 {
        let retry = example.view().expect("retry");
        assert_eq!(retry.state, State::SaveFailed);
        assert_eq!(retry.error, failure.error);
        assert_eq!(ids(&retry), ids(&conflict));
        assert_eq!(retry.preferred_focus, SaveAs);
        assert_eq!(retry.choices[2].label, retry_label);
        assert!(retry.choices[2].accessible_name.contains(retry_label));
        assert!(retry.choices[2].accessible_name.contains("copy"));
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
        choose(&mut example, SaveAs);
        choose(&mut example, Compare);
        choose(&mut example, Back);
    }
    choose(&mut example, Cancel);
    assert!(example.view().is_none());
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
}

#[test]
fn unreadable_retry_close_and_copy_keep_readable_siblings() {
    use Action::*;
    let mut example = Example::new(Sample::Unreadable);
    let before = example.view().expect("unreadable");
    assert!(before.error.is_some());
    choose(&mut example, RetryRead);
    let retry = example.view().expect("still unreadable");
    assert_eq!(retry.error, before.error);
    assert_eq!(retry.drafts, before.drafts);
    assert_eq!(retry.preferred_focus, RetryRead);
    choose(&mut example, Close);
    assert!(example.view().is_none());
    example.reopen();
    let draft = before.drafts[0];
    assert!(!example.activate(decision(&retry, RestoreCopy(draft.id))));
    choose(&mut example, RestoreCopy(draft.id));
    let restored = example.view().expect("copy");
    assert_eq!(restored.state, State::Restored(draft.id));
    assert_eq!(restored.drafts, [draft]);
    assert!(restored.title.contains("unsaved copy"));
    choose(&mut example, Done);
    example.reopen();
    assert_eq!(example.view().expect("list").drafts, before.drafts);
    for draft in before.drafts {
        choose(&mut example, RequestDiscard(draft.id));
        choose(&mut example, ConfirmDiscard(draft.id));
    }
    let unreadable = example.view().expect("unreadable draft remains");
    assert_eq!(unreadable.state, State::Unreadable);
    assert_eq!(unreadable.error, before.error);
    assert_eq!(ids(&unreadable), [Close, RetryRead]);
}
