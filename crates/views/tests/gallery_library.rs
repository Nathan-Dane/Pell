use pell_views::{
    presentation::{
        gallery_documents::{Collection, DocumentId, Sample, Space, View},
        gallery_library::{
            Command, Effect, FileStatus, Library, MenuItem, OpenRequest, OpenResult,
        },
    },
    tool::Tool,
};

use DocumentId::{HarborNotes, IslandNotes, Survey};

fn request(library: &mut Library, view: &View<'_>, id: DocumentId) -> OpenRequest {
    let target = library.menu(view, id).expect("file menu").target;
    let Some(Effect::Load(request)) = library.apply(view, &target, Command::Open) else {
        panic!("expected a synthetic open request");
    };
    request
}

#[test]
fn menu_targets_duplicate_names_and_leaves_pinning_to_the_collection() {
    let mut collection = Collection::new(Sample::Many);
    let view = collection.view();
    let mut library = Library::default();
    let harbor = library.menu(&view, HarborNotes).expect("Harbor Notes menu");
    let island = library.menu(&view, IslandNotes).expect("Island Notes menu");
    assert_eq!(harbor.filename, island.filename);
    assert_ne!(harbor.accessible_name, island.accessible_name);
    assert_eq!(island.accessible_name, view.rows()[1].accessible_name());
    assert_eq!(view.active(), Some(HarborNotes));
    assert_eq!(
        island.items,
        [
            MenuItem::Action {
                label: "Switch to tab",
                tool: Tool::OpenDocument,
                command: Command::Open
            },
            MenuItem::Action {
                label: "Pin in window",
                tool: Tool::Pin,
                command: Command::TogglePin
            },
            MenuItem::Action {
                label: "File options…",
                tool: Tool::FileOptions,
                command: Command::FileOptions
            },
            MenuItem::Rule,
            MenuItem::Action {
                label: "Close tab",
                tool: Tool::CloseTab,
                command: Command::Close
            },
        ]
    );

    let before = view.rows().to_vec();
    let Some(Effect::Pin(pin)) = library.apply(&view, &island.target, Command::TogglePin) else {
        panic!("expected a pin decision");
    };
    // Nothing moves until the collection takes the decision.
    assert_eq!(view.rows(), before.as_slice());
    assert_eq!(view.active(), Some(HarborNotes));
    assert!(collection.activate(pin));
    library.invalidate_targets(&collection.view());

    let view = collection.view();
    assert!(view.pinned(IslandNotes));
    assert!(
        library
            .apply(&view, &island.target, Command::TogglePin)
            .is_none()
    );
    let harbor = library.file(&view, HarborNotes).expect("Harbor Notes");
    assert!(harbor.active && harbor.open && !harbor.pinned);
    let island = library.file(&view, IslandNotes).expect("Island Notes");
    assert!(island.pinned);
    assert_eq!(island.pin.label(), "Unpin");
    let Some(Effect::Pin(unpin)) = library.apply(&view, &island.target, Command::TogglePin) else {
        panic!("expected an unpin decision");
    };
    assert!(collection.activate(unpin));
    assert!(!collection.view().pinned(IslandNotes));
}

#[test]
fn every_catalog_file_is_clean_until_it_is_opened() {
    let collection = Collection::new(Sample::Single);
    let view = collection.view();
    let library = Library::default();
    assert_eq!(library.catalog().len(), 6);
    for row in library.catalog() {
        let file = library.file(&view, row.id).expect("catalog file");
        assert!(!file.row.modified);
        assert_eq!(file.open, row.id == HarborNotes);
        assert_eq!(file.active, row.id == HarborNotes);
        assert!(!file.pinned && file.status.is_none());
    }
}

#[test]
fn switch_to_tab_routes_through_the_current_collection() {
    let mut collection = Collection::new(Sample::Many);
    let view = collection.view();
    let mut library = Library::default();
    let menu = library
        .menu(&view, IslandNotes)
        .expect("open Island Notes menu");
    let Some(Effect::Activate {
        id,
        decision: Some(switch),
    }) = library.apply(&view, &menu.target, Command::Open)
    else {
        panic!("expected Collection switch");
    };
    assert_eq!(id, IslandNotes);
    assert!(collection.activate(switch));
    assert_eq!(collection.view().active(), Some(IslandNotes));
}

#[test]
fn reverse_completion_opens_both_samples_and_activates_only_the_latest() {
    let mut collection = Collection::new(Sample::Single);
    let mut library = Library::default();
    let first = request(&mut library, &collection.view(), IslandNotes);
    let menu = library
        .menu(&collection.view(), IslandNotes)
        .expect("pending Island Notes menu");
    let second = request(&mut library, &collection.view(), Survey);
    assert!(
        library
            .apply(&collection.view(), &menu.target, Command::TogglePin)
            .is_none()
    );

    for (request, expected) in [(&second, true), (&first, false)] {
        let Some(Effect::Open { row, activate }) =
            library.complete_open(&collection.view(), request, OpenResult::Ready)
        else {
            panic!("expected an insertion effect");
        };
        assert_eq!(row.id, request.id());
        assert_eq!(activate, expected);
        assert!(collection.open_sample(row.id, activate));
        library.invalidate_targets(&collection.view());
        assert_eq!(collection.view().active(), Some(Survey));
    }
    let view = collection.view();
    assert!(
        view.rows()
            .iter()
            .any(|row| row.id == IslandNotes && !row.modified)
    );
    assert!(
        library
            .complete_open(&view, &second, OpenResult::Ready)
            .is_none()
    );
}

#[test]
fn failed_open_can_retry_and_ignores_late_completion_from_original_attempt() {
    let collection = Collection::new(Sample::Single);
    let view = collection.view();
    let mut library = Library::default();
    let first = request(&mut library, &view, IslandNotes);
    let status = |library: &Library| {
        library
            .file(&view, IslandNotes)
            .expect("Island Notes during open and retry")
            .status
    };
    assert!(matches!(status(&library), Some(FileStatus::Loading(_))));
    assert!(
        library
            .complete_open(&view, &first, OpenResult::Failed)
            .is_none()
    );
    assert!(matches!(
        status(&library),
        Some(FileStatus::Failed {
            retry_label: "Retry",
            ..
        })
    ));
    let retry = request(&mut library, &view, IslandNotes);
    assert!(
        library
            .complete_open(&view, &first, OpenResult::Ready)
            .is_none()
    );
    assert!(matches!(status(&library), Some(FileStatus::Loading(_))));
    let active = library
        .menu(&view, HarborNotes)
        .expect("active Harbor Notes menu");
    assert!(matches!(
        library.apply(&view, &active.target, Command::Open),
        Some(Effect::Activate {
            id: HarborNotes,
            decision: None
        })
    ));
    assert!(matches!(
        library.complete_open(&view, &retry, OpenResult::Ready),
        Some(Effect::Open {
            activate: false,
            ..
        })
    ));
}

#[test]
fn closing_last_clean_tab_keeps_late_open_from_taking_activation() {
    let mut collection = Collection::new(Sample::Single);
    let mut library = Library::default();
    let view = collection.view();
    let pending = request(&mut library, &view, IslandNotes);
    let menu = library
        .menu(&view, HarborNotes)
        .expect("last open tab menu");
    let Some(Effect::Close(close)) = library.apply(&view, &menu.target, Command::Close) else {
        panic!("expected Collection close for the last clean tab");
    };
    assert!(collection.activate(close));
    let view = collection.view();
    assert!(view.rows().is_empty());
    assert_eq!(view.active(), None);
    library.invalidate_targets(&view);

    let Some(Effect::Open { row, activate }) =
        library.complete_open(&view, &pending, OpenResult::Ready)
    else {
        panic!("expected the pending sample to remain eligible for insertion");
    };
    assert_eq!(row.id, IslandNotes);
    assert!(!activate);
}

#[test]
fn refused_close_preserves_pending_open_activation() {
    let collection = Collection::new(Sample::Single);
    let mut library = Library::default();
    let view = collection.view();
    let pending = request(&mut library, &view, IslandNotes);
    let menu = library
        .menu(&view, Survey)
        .expect("closed Survey sample menu");
    assert!(library.apply(&view, &menu.target, Command::Close).is_none());
    assert!(matches!(
        library.complete_open(&view, &pending, OpenResult::Ready),
        Some(Effect::Open { activate: true, .. })
    ));
}

#[test]
fn close_uses_collection_guard_and_captured_open_actions_refuse_a_closed_tab() {
    let mut collection = Collection::new(Sample::Many);
    let mut library = Library::default();
    let captured = library
        .menu(&collection.view(), IslandNotes)
        .expect("modified Island Notes tab menu");
    assert!(matches!(
        library.apply(&collection.view(), &captured.target, Command::FileOptions),
        Some(Effect::FileOptions { id: IslandNotes })
    ));
    assert_eq!(collection.view().active(), Some(HarborNotes));
    let Some(Effect::Close(close)) =
        library.apply(&collection.view(), &captured.target, Command::Close)
    else {
        panic!("expected Collection close");
    };
    assert!(collection.activate(close));
    let confirmation = collection
        .view()
        .close_confirmation()
        .expect("discard confirmation for modified Island Notes");
    assert_eq!(confirmation.row.id, IslandNotes);
    assert!(collection.activate(confirmation.discard));

    let view = collection.view();
    for command in [
        Command::Open,
        Command::TogglePin,
        Command::FileOptions,
        Command::Close,
    ] {
        assert!(library.apply(&view, &captured.target, command).is_none());
    }
    let closed = library
        .menu(&view, IslandNotes)
        .expect("closed Island Notes sample menu");
    assert_eq!(closed.items.len(), 2);
    assert_eq!(
        closed.items[0],
        MenuItem::Action {
            label: "Open",
            tool: Tool::OpenDocument,
            command: Command::Open
        }
    );
    assert!(
        library
            .apply(&view, &closed.target, Command::Close)
            .is_none()
    );
}

#[test]
fn late_insertion_behind_a_pin_keeps_the_active_tab() {
    let mut collection = Collection::new(Sample::Many);
    let mut library = Library::default();
    for id in [IslandNotes, Survey] {
        let close = collection.view().close(id).expect("fixture tab");
        assert!(collection.activate(close));
        if let Some(confirmation) = collection.view().close_confirmation() {
            assert!(collection.activate(confirmation.discard));
        }
    }
    let pending = request(&mut library, &collection.view(), IslandNotes);
    let view = collection.view();
    let target = library.menu(&view, HarborNotes).expect("Harbor tab").target;
    let Some(Effect::Pin(pin)) = library.apply(&view, &target, Command::TogglePin) else {
        panic!("expected a pin decision");
    };
    assert!(collection.activate(pin));
    let view = collection.view();
    let replacement = view.rows()[0].id;
    assert_ne!(replacement, HarborNotes);
    assert_eq!(view.active(), Some(HarborNotes));
    // Choosing another tab while the file loads drops its claim to focus.
    let target = library.menu(&view, replacement).expect("open tab").target;
    let Some(Effect::Activate {
        id,
        decision: Some(switch),
    }) = library.apply(&view, &target, Command::Open)
    else {
        panic!("expected a switch to the other tab");
    };
    assert_eq!(id, replacement);
    assert!(collection.activate(switch));
    assert_eq!(collection.view().active(), Some(replacement));
    library.invalidate_targets(&collection.view());

    let Some(Effect::Open { row, activate }) =
        library.complete_open(&collection.view(), &pending, OpenResult::Ready)
    else {
        panic!("expected late insertion");
    };
    assert!(!activate);
    assert!(collection.open_sample(row.id, activate));
    let view = collection.view();
    assert_eq!(view.active(), Some(replacement));
    // The new tab goes before the pin, which stays last.
    let last = view.rows().last().expect("pinned row");
    assert_eq!(last.id, HarborNotes);
    assert!(view.pinned(HarborNotes));
}

#[test]
fn duplicate_origins_are_recognized_even_if_the_other_sample_is_closed() {
    let collection = Collection::new(Sample::Single);
    let view = collection.view();
    let library = Library::default();
    let row = |id| library.file(&view, id).expect("sample file").row;
    for id in [HarborNotes, IslandNotes] {
        assert!(library.has_duplicate(&view, row(id)));
    }
    assert!(!library.has_duplicate(&view, row(Survey)));
}

#[test]
fn another_space_never_receives_what_the_last_one_was_opening() {
    let mut collection = Collection::new(Sample::Single);
    let mut library = Library::default();
    let pending = request(&mut library, &collection.view(), Survey);
    let switch = collection
        .view()
        .switch_space(Space::Journal)
        .expect("another space");
    assert!(collection.activate(switch));
    library.change_space();
    let view = collection.view();
    assert!(
        library
            .complete_open(&view, &pending, OpenResult::Ready)
            .is_none()
    );
    let file = library.file(&view, Survey).expect("sample file");
    assert_eq!(file.status, None);
}
