use pell_views::presentation::gallery_documents::{Collection, DocumentId, Placement, Sample};

use DocumentId::{Checklist, HarborNotes, Inventory, IslandNotes, Survey, TideLog};

fn order(collection: &Collection) -> Vec<DocumentId> {
    collection.view().rows().iter().map(|row| row.id).collect()
}

#[test]
fn fixtures_share_one_order_and_distinguish_duplicate_titles() {
    let single = Collection::new(Sample::Single);
    let many = Collection::new(Sample::Many);
    assert_eq!(order(&single), [HarborNotes]);
    assert_eq!(single.view().active(), HarborNotes);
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
    assert_eq!(many.view().active(), IslandNotes);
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
    assert_eq!(many.view().active(), Survey);
}
