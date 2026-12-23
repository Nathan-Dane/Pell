use pell_views::presentation::gallery_documents::{
    Collection, DocumentId, EMPTY, Focus, OPEN_DOCUMENTS, Placement, Sample,
};

use DocumentId::{Checklist, HarborNotes, Inventory, IslandNotes, Survey, TideLog};

fn order(collection: &Collection) -> Vec<DocumentId> {
    collection.view().rows().iter().map(|row| row.id).collect()
}

#[test]
fn opening_a_closed_sample_inserts_a_clean_row_and_keeps_background_focus() {
    let mut collection = Collection::new(Sample::Many);
    collection.update_harbor_modified("Edited Harbor");
    let close = collection.view().close(HarborNotes).expect("Harbor row");
    assert!(collection.activate(close));
    let discard = collection
        .view()
        .close_confirmation()
        .expect("edited Harbor")
        .discard;
    assert!(!collection.open_sample(HarborNotes, true));
    assert!(collection.activate(discard));
    let active = collection.view().active();
    let stale = collection.view().close(Survey).expect("Survey row");
    assert!(collection.open_sample(HarborNotes, false));
    assert_eq!(collection.view().active(), active);
    assert!(!collection.activate(stale));
    assert!(!collection.open_sample(HarborNotes, true));
    let harbor = collection
        .view()
        .rows()
        .last()
        .copied()
        .expect("reopened Harbor");
    assert_eq!(harbor.id, HarborNotes);
    assert!(!harbor.modified);

    let mut empty = Collection::new(Sample::Single);
    let close = empty.view().close(HarborNotes).expect("clean Harbor");
    assert!(empty.activate(close));
    assert!(empty.open_sample(IslandNotes, false));
    assert_eq!(empty.view().active(), Some(IslandNotes));
    assert!(!empty.view().rows()[0].modified);
    assert!(empty.open_sample(HarborNotes, true));
    assert_eq!(empty.view().active(), Some(HarborNotes));
}

#[test]
fn tab_and_overflow_names_preserve_full_title_origin_and_modified_state() {
    let mut many = Collection::new(Sample::Many);
    let view = many.view();
    let [harbor, island, survey, ..] = view.rows() else {
        panic!("missing document fixtures");
    };
    assert_eq!(
        harbor.accessible_name(),
        "Field notes and observations from the December coastal survey.md, Harbor station"
    );
    assert_eq!(
        island.accessible_name(),
        "Field notes and observations from the December coastal survey.md, Island station, modified"
    );
    assert_eq!(
        survey.accessible_name(),
        "North shore field notes and observations from the winter seabird survey.md, Island station"
    );

    let name = island.accessible_name();
    let select = view.switch(IslandNotes).expect("switch to island notes");
    assert!(many.activate(select));
    assert_eq!(many.view().active(), Some(IslandNotes));
    assert_eq!(many.view().rows()[1].accessible_name(), name);
}

#[test]
fn action_labels_identify_the_target_among_duplicate_titles() {
    let many = Collection::new(Sample::Many);
    let view = many.view();
    let rows = view.rows();
    for (row, target) in [
        (
            rows[0],
            "Field notes and observations from the December coastal survey.md, Harbor station",
        ),
        (
            rows[1],
            "Field notes and observations from the December coastal survey.md, Island station",
        ),
        (
            rows[2],
            "North shore field notes and observations from the winter seabird survey.md, Island station",
        ),
    ] {
        assert_eq!(row.close_label(), format!("Close {target}"));
        assert_eq!(row.move_earlier_label(), format!("Move {target} earlier"));
        assert_eq!(row.move_later_label(), format!("Move {target} later"));
    }
}

#[test]
fn open_document_controls_have_localized_labels() {
    assert_eq!(OPEN_DOCUMENTS, "Open documents");
    assert_eq!(EMPTY, "No open documents");
    assert_eq!(Sample::Single.label(), "One document");
    assert_eq!(Sample::Many.label(), "Many documents");
}

#[test]
fn fixtures_share_one_order_and_distinguish_duplicate_titles() {
    let single = Collection::new(Sample::Single);
    let many = Collection::new(Sample::Many);
    assert_eq!(order(&single), [HarborNotes]);
    assert_eq!(single.view().active(), Some(HarborNotes));
    assert!(single.view().switch(HarborNotes).is_none());
    assert!(single.view().switch(IslandNotes).is_none());
    assert_eq!(
        order(&many),
        [
            HarborNotes,
            IslandNotes,
            Survey,
            TideLog,
            Checklist,
            Inventory
        ]
    );
    let view = many.view();
    let rows = view.rows();
    assert_eq!(rows[0].title, rows[1].title);
    assert!(rows[0].title.len() > 60);
    assert_ne!(rows[0].parent, rows[1].parent);
    assert!(!rows[0].modified);
    assert!(rows[1].modified);
    assert!(rows[2].title.len() > 60);
}

#[test]
fn switch_and_reorder_preserve_row_identity_and_active_document() {
    let mut many = Collection::new(Sample::Many);
    let select = many.view().switch(IslandNotes).expect("duplicate title");
    assert!(many.activate(select));
    let before = many
        .view()
        .reorder(Inventory, HarborNotes, Placement::Before)
        .expect("move last to first");
    assert!(many.activate(before));
    let after = many
        .view()
        .reorder(IslandNotes, Checklist, Placement::After)
        .expect("move active row past the anchor");
    assert!(many.activate(after));
    assert_eq!(
        order(&many),
        [
            Inventory,
            HarborNotes,
            Survey,
            TideLog,
            Checklist,
            IslandNotes
        ]
    );
    assert_eq!(many.view().active(), Some(IslandNotes));
    assert!(many.view().rows()[5].modified);
}

#[test]
fn stale_and_foreign_decisions_leave_the_current_display_intact() {
    let mut many = Collection::new(Sample::Many);
    let other = Collection::new(Sample::Many);
    let foreign = other
        .view()
        .switch(IslandNotes)
        .expect("switch offered by the other collection");
    let view = many.view();
    let select = view.switch(Survey).expect("switch to the survey");
    let stale_switch = view
        .switch(IslandNotes)
        .expect("switch to the island notes");
    let stale_move = view
        .reorder(Survey, HarborNotes, Placement::Before)
        .expect("move the survey before the harbor notes");
    assert!(
        view.reorder(HarborNotes, HarborNotes, Placement::After)
            .is_none()
    );
    assert!(
        view.reorder(HarborNotes, IslandNotes, Placement::Before)
            .is_none()
    );
    assert!(
        Collection::new(Sample::Single)
            .view()
            .reorder(HarborNotes, IslandNotes, Placement::After)
            .is_none()
    );
    assert!(!many.activate(foreign));
    assert!(many.activate(select));
    let original_order = order(&many);
    assert!(!many.activate(stale_switch));
    assert!(!many.activate(stale_move));
    assert_eq!(order(&many), original_order);
    assert_eq!(many.view().active(), Some(Survey));
}

#[test]
fn neighboring_moves_keep_other_rows_in_order_and_reject_stale_close() {
    let mut many = Collection::new(Sample::Many);
    let view = many.view();
    assert!(view.move_earlier(HarborNotes).is_none());
    assert!(view.move_later(Inventory).is_none());
    let stale_close = view.close(HarborNotes).expect("close active row");
    let stale_dirty = view.close(IslandNotes).expect("request dirty close");
    let earlier = view.move_earlier(Inventory).expect("move last row earlier");
    assert_eq!(
        many.activate_with_focus(earlier),
        Some(Focus::Row(Inventory))
    );
    assert!(!many.activate(stale_close));
    assert!(!many.activate(stale_dirty));
    assert!(many.view().close_confirmation().is_none());
    assert_eq!(
        order(&many),
        [
            HarborNotes,
            IslandNotes,
            Survey,
            TideLog,
            Inventory,
            Checklist
        ]
    );

    let later = many
        .view()
        .move_later(HarborNotes)
        .expect("move active row later");
    assert_eq!(
        many.activate_with_focus(later),
        Some(Focus::Row(HarborNotes))
    );
    assert_eq!(
        order(&many),
        [
            IslandNotes,
            HarborNotes,
            Survey,
            TideLog,
            Inventory,
            Checklist
        ]
    );
    assert_eq!(many.view().active(), Some(HarborNotes));
}

#[test]
fn close_resolves_first_last_and_overflow_rows_from_the_shared_order() {
    let mut many = Collection::new(Sample::Many);
    let close = many
        .view()
        .close(HarborNotes)
        .expect("close first active row");
    assert_eq!(
        many.activate_with_focus(close),
        Some(Focus::Row(IslandNotes))
    );
    assert_eq!(many.view().active(), Some(IslandNotes));

    // A row omitted from the strip uses the same identity and close path.
    let close = many.view().close(TideLog).expect("close overflow row");
    assert_eq!(many.activate_with_focus(close), Some(Focus::Row(Checklist)));
    assert_eq!(many.view().active(), Some(IslandNotes));

    let switch = many.view().switch(Inventory).expect("switch to last row");
    assert!(many.activate(switch));
    let close = many.view().close(Inventory).expect("close last active row");
    assert_eq!(many.activate_with_focus(close), Some(Focus::Row(Checklist)));
    assert_eq!(many.view().active(), Some(Checklist));
    assert_eq!(order(&many), [IslandNotes, Survey, Checklist]);
}

#[test]
fn closing_the_only_row_leaves_an_empty_focus_target() {
    let mut single = Collection::new(Sample::Single);
    let view = single.view();
    assert!(view.move_earlier(HarborNotes).is_none());
    assert!(view.move_later(HarborNotes).is_none());
    assert!(view.close(IslandNotes).is_none());
    let close = view.close(HarborNotes).expect("close the only row");
    assert_eq!(single.activate_with_focus(close), Some(Focus::Empty));
    let view = single.view();
    assert!(view.rows().is_empty());
    assert_eq!(view.active(), None);
    assert!(view.close(HarborNotes).is_none());
    assert!(view.switch(HarborNotes).is_none());
    assert!(view.close_confirmation().is_none());
}

#[test]
fn dirty_close_defaults_to_cancel_and_requires_a_current_confirmation() {
    let mut many = Collection::new(Sample::Many);
    let mut other = Collection::new(Sample::Many);
    let foreign = other.view().close(IslandNotes).expect("foreign request");
    assert!(!many.activate(foreign.clone()));
    assert!(other.activate(foreign));
    let foreign_discard = other
        .view()
        .close_confirmation()
        .expect("foreign confirmation")
        .discard;

    let original = order(&many);
    let view = many.view();
    let request = view.close(IslandNotes).expect("dirty duplicate title row");
    let queued_switch = view.switch(Survey).expect("switch before the prompt");
    assert_eq!(many.activate_with_focus(request), Some(Focus::CancelClose));
    assert_eq!(order(&many), original);
    assert!(!many.activate(queued_switch));
    assert!(!many.activate(foreign_discard));
    let view = many.view();
    assert!(view.switch(Survey).is_none());
    assert!(view.move_later(HarborNotes).is_none());
    assert!(view.close(HarborNotes).is_none());
    let prompt = view.close_confirmation().expect("pending dirty close");
    assert_eq!(prompt.row.id, IslandNotes);
    assert!(prompt.row.modified);
    assert_ne!(prompt.cancel_label, prompt.discard_label);
    assert_eq!(
        many.activate_with_focus(prompt.cancel),
        Some(Focus::Row(IslandNotes))
    );
    assert_eq!(order(&many), original);
    assert_eq!(many.view().active(), Some(HarborNotes));
    assert!(many.view().close_confirmation().is_none());

    let later = many
        .view()
        .move_later(IslandNotes)
        .expect("reorder after cancel");
    assert!(many.activate(later));
    let request = many.view().close(IslandNotes).expect("request close again");
    assert!(many.activate(request));
    assert!(!many.activate(prompt.discard));
    let discard = many
        .view()
        .close_confirmation()
        .expect("fresh confirmation")
        .discard;
    assert_eq!(
        many.activate_with_focus(discard.clone()),
        Some(Focus::Row(TideLog))
    );
    assert!(!many.activate(discard));
    assert_eq!(
        order(&many),
        [HarborNotes, Survey, TideLog, Checklist, Inventory]
    );
    assert_eq!(many.view().active(), Some(HarborNotes));
    assert!(many.view().close_confirmation().is_none());
}

#[test]
fn quit_reviews_modified_identities_in_current_order_and_can_resume_after_cancel() {
    let mut many = Collection::new(Sample::Many);
    let view = many.view();
    assert_eq!(view.rows()[0].title, view.rows()[1].title);
    let stale_quit = view.quit_sample().expect("quit before reorder");
    let reorder = view
        .reorder(Checklist, IslandNotes, Placement::Before)
        .expect("move checklist ahead of island notes");
    assert!(many.activate(reorder));
    assert!(!many.activate(stale_quit));

    let quit = many.view().quit_sample().expect("quit reordered sample");
    assert_eq!(many.activate_with_focus(quit), Some(Focus::CancelClose));
    let view = many.view();
    let first = view.close_confirmation().expect("first quit confirmation");
    assert_eq!(first.row.id, Checklist);
    assert_eq!(first.remaining_modified, Some(2));
    assert_eq!(first.progress_label().as_deref(), Some("Document 1 of 2"));
    assert_eq!(first.discard_label, "Discard and continue");
    assert_eq!(first.message, "This cannot be undone.");
    assert_eq!(view.active(), Some(Checklist));
    assert!(view.quit_sample().is_none());
    assert!(view.move_earlier(Checklist).is_none());
    assert_eq!(
        many.activate_with_focus(first.discard),
        Some(Focus::CancelClose)
    );
    assert!(!many.activate(first.cancel));

    let view = many.view();
    let second = view.close_confirmation().expect("second quit confirmation");
    assert_eq!(second.row.id, IslandNotes);
    assert_ne!(second.row.parent, view.rows()[0].parent);
    assert_eq!(second.remaining_modified, Some(1));
    assert_eq!(second.progress_label().as_deref(), Some("Document 2 of 2"));
    assert_eq!(second.discard_label, "Discard and quit");
    assert_eq!(second.message, "This cannot be undone.");
    assert_eq!(
        many.activate_with_focus(second.cancel),
        Some(Focus::Row(HarborNotes))
    );
    assert_eq!(many.view().active(), Some(HarborNotes));
    assert_eq!(
        order(&many),
        [HarborNotes, IslandNotes, Survey, TideLog, Inventory]
    );
    assert!(many.view().rows()[1].modified);
    assert!(many.view().close_confirmation().is_none());

    let quit = many.view().quit_sample().expect("quit remaining sample");
    assert!(many.activate(quit));
    assert!(!many.activate(second.discard));
    let current = many.view().close_confirmation().expect("remaining review");
    assert_eq!(current.row.id, IslandNotes);
    assert_eq!(current.remaining_modified, Some(1));
    assert_eq!(
        many.activate_with_focus(current.discard),
        Some(Focus::Empty)
    );
    assert!(many.view().rows().is_empty());
    assert_eq!(many.view().active(), None);
    assert!(many.view().quit_sample().is_none());
    assert!(many.view().close_confirmation().is_none());
}

#[test]
fn quit_cancel_selects_the_reviewed_row_when_the_original_was_discarded() {
    let mut many = Collection::new(Sample::Many);
    let original = many
        .view()
        .switch(IslandNotes)
        .expect("activate modified island notes");
    assert!(many.activate(original));
    let quit = many
        .view()
        .quit_sample()
        .expect("quit with island notes active");
    assert!(many.activate(quit));
    let first = many
        .view()
        .close_confirmation()
        .expect("review island notes");
    assert_eq!(first.row.id, IslandNotes);
    assert_eq!(
        many.activate_with_focus(first.discard),
        Some(Focus::CancelClose)
    );
    let next = many.view().close_confirmation().expect("review checklist");
    assert_eq!(next.row.id, Checklist);
    assert_eq!(
        many.activate_with_focus(next.cancel),
        Some(Focus::Row(Checklist))
    );
    assert_eq!(many.view().active(), Some(Checklist));
    assert!(!order(&many).contains(&IslandNotes));
}

#[test]
fn quit_with_only_clean_documents_reaches_the_reset_focus_without_a_prompt() {
    let mut single = Collection::new(Sample::Single);
    for _ in 0..2 {
        let quit = single.view().quit_sample().expect("quit clean sample");
        assert_eq!(single.activate_with_focus(quit.clone()), Some(Focus::Empty));
        assert!(!single.activate(quit));
        assert!(single.view().rows().is_empty());
        assert!(single.view().close_confirmation().is_none());
        assert_eq!(single.view().active(), None);
        // The gallery's existing Reset creates a fresh collection.
        single = Collection::new(Sample::Single);
    }
}

#[test]
fn checkpoint_warning_survives_close_and_quit_until_a_current_retry() {
    let mut many = Collection::new(Sample::Many);
    let fail = many.view().fail_checkpoint().expect("checkpoint control");
    assert!(many.activate(fail));
    let old_retry = many.view().checkpoint_warning().expect("warning").retry;

    let close = many.view().close(IslandNotes).expect("dirty close");
    assert!(many.activate(close));
    let view = many.view();
    assert!(view.checkpoint_warning().is_some());
    let close = view.close_confirmation().expect("dirty close confirmation");
    assert_eq!(close.remaining_modified, None);
    assert_eq!(close.message, "This cannot be undone.");
    assert!(many.activate(close.discard));
    assert!(!many.activate(old_retry));

    let quit = many.view().quit_sample().expect("quit remaining sample");
    assert!(many.activate(quit));
    let view = many.view();
    let retry = view
        .checkpoint_warning()
        .expect("warning during quit")
        .retry;
    let quit = view.close_confirmation().expect("quit confirmation");
    assert_eq!(quit.row.id, Checklist);
    assert!(many.activate(quit.cancel));
    assert!(!many.activate(retry));
    let retry = many
        .view()
        .checkpoint_warning()
        .expect("warning after cancel")
        .retry;
    assert_eq!(
        many.activate_with_focus(retry),
        Some(Focus::Row(HarborNotes))
    );
    assert!(many.view().checkpoint_warning().is_none());
    assert!(
        many.view()
            .rows()
            .iter()
            .any(|row| row.id == Checklist && row.modified)
    );

    let fail = many
        .view()
        .fail_checkpoint()
        .expect("simulate another failure");
    assert!(many.activate(fail));
    let quit = many.view().quit_sample().expect("quit again");
    assert!(many.activate(quit));
    let discard = many
        .view()
        .close_confirmation()
        .expect("quit confirmation")
        .discard;
    assert_eq!(many.activate_with_focus(discard), Some(Focus::Empty));
    let retry = many
        .view()
        .checkpoint_warning()
        .expect("warning after quit")
        .retry;
    assert_eq!(many.activate_with_focus(retry), Some(Focus::Empty));
    assert!(many.view().checkpoint_warning().is_none());
}

#[test]
fn backup_warning_survives_empty_and_reset_until_service_retry() {
    let mut collection = Collection::new(Sample::Single);
    let fail = collection
        .view()
        .fail_checkpoint()
        .expect("fail local backup");
    assert!(collection.activate(fail));
    let quit = collection.view().quit_sample().expect("quit clean sample");
    assert_eq!(collection.activate_with_focus(quit), Some(Focus::Empty));
    let warning = collection
        .view()
        .checkpoint_warning()
        .expect("backup warning in empty collection");
    assert_eq!(warning.message, "Local backup service failed.");
    assert_eq!(warning.retry_label, "Retry backup");

    collection.reset(Sample::Many);
    assert!(!collection.activate(warning.retry));
    let live = collection
        .view()
        .checkpoint_warning()
        .expect("service warning after reset");
    assert!(collection.activate(live.retry));
    assert!(collection.view().checkpoint_warning().is_none());
}

#[test]
fn retry_while_quit_is_open_preserves_the_review_and_retires_both_answers() {
    let mut many = Collection::new(Sample::Many);
    let fail = many
        .view()
        .fail_checkpoint()
        .expect("simulate checkpoint failure");
    assert!(many.activate(fail));
    let quit = many
        .view()
        .quit_sample()
        .expect("quit with modified documents");
    assert!(many.activate(quit));

    let before = many
        .view()
        .close_confirmation()
        .expect("first quit decision before retry");
    let retry = many
        .view()
        .checkpoint_warning()
        .expect("checkpoint warning during quit")
        .retry;
    let rows = many.view().rows().to_vec();
    assert_eq!(
        many.activate_with_focus(retry.clone()),
        Some(Focus::CancelClose)
    );
    assert!(!many.activate(retry));
    assert!(!many.activate(before.discard));
    assert!(!many.activate(before.cancel));
    assert_eq!(many.view().rows(), rows);
    assert!(many.view().checkpoint_warning().is_none());

    let after = many
        .view()
        .close_confirmation()
        .expect("first quit decision after retry");
    assert_eq!(after.row, before.row);
    assert_eq!(after.remaining_modified, before.remaining_modified);
    assert_eq!(
        many.activate_with_focus(after.discard),
        Some(Focus::CancelClose)
    );
    let final_item = many
        .view()
        .close_confirmation()
        .expect("last modified document");
    assert_eq!(final_item.remaining_modified, Some(1));
    assert_eq!(final_item.discard_label, "Discard and quit");
    assert_eq!(
        many.activate_with_focus(final_item.discard),
        Some(Focus::Empty)
    );
}

#[test]
fn each_workspace_document_searches_its_rendered_body() {
    use pell_views::presentation::{
        gallery_documents::{Collection, DocumentId, Sample},
        gallery_find::Finder,
    };

    let collection = Collection::new(Sample::Many);
    for row in collection.view().rows() {
        let mut finder = Finder::new(row.find_document());
        assert_eq!(finder.view().text(), row.body());
        let open = finder.view().open_from_reading();
        finder.activate(open).expect("open Find");
        let target = finder.view().target();
        let first = row.body().split_whitespace().next().expect("fixture text");
        assert!(finder.set_query(&target, first));
        let hit = finder.view().hits().next().expect("body match");
        assert_eq!(&row.body()[hit.range], first);

        let headings = finder.view().outline().count();
        assert_eq!(
            headings,
            match row.id {
                DocumentId::Survey => 7,
                DocumentId::HarborNotes | DocumentId::IslandNotes => 1,
                _ => 0,
            }
        );
        let outline = finder.view().outline().next().map(|entry| entry.landmark);
        match row.id {
            DocumentId::HarborNotes | DocumentId::IslandNotes | DocumentId::Survey => {
                let heading = outline.expect("article heading");
                assert_eq!(heading.offset, 0);
                assert_eq!(Some(heading.label), row.body().lines().next());
            }
            _ => assert!(outline.is_none()),
        }
    }
}
