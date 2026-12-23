use pell_views::{
    presentation::{
        gallery_documents::{Collection, DocumentId, Sample, View},
        gallery_library::{
            Command, Effect, FileStatus, Library, MenuItem, OpenRequest, OpenResult, Section,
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
fn menu_targets_duplicate_names_and_pins_without_changing_collection() {
    let collection = Collection::new(Sample::Many);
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
                label: "Pin",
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
    assert!(matches!(
        library.apply(&view, &island.target, Command::TogglePin),
        Some(Effect::PinChanged {
            id: IslandNotes,
            pinned: true
        })
    ));
    assert_eq!(view.rows(), before.as_slice());
    assert_eq!(view.active(), Some(HarborNotes));
    assert!(
        library
            .apply(&view, &island.target, Command::TogglePin)
            .is_none()
    );
    let pinned = library.listing(&view, Section::Pinned);
    assert_eq!(pinned.files.len(), 1);
    assert_eq!(pinned.files[0].row.id, IslandNotes);
    let tabs = library.listing(&view, Section::OpenTabs);
    assert!(!tabs.files[0].pinned);
    assert_eq!(tabs.files[1].pin.label(), "Unpin");
    assert!(matches!(
        library.apply(&view, &tabs.files[1].target, Command::TogglePin),
        Some(Effect::PinChanged {
            id: IslandNotes,
            pinned: false
        })
    ));
    assert_eq!(
        library.listing(&view, Section::Pinned).empty,
        Some("No pinned files")
    );
}

#[test]
fn projection_filters_current_tabs_and_clean_available_samples() {
    let collection = Collection::new(Sample::Single);
    let view = collection.view();
    let mut library = Library::default();
    assert_eq!(library.listing(&view, Section::OpenTabs).files.len(), 1);
    assert_eq!(library.listing(&view, Section::Available).files.len(), 6);
    library.set_filter("ISLAND STATION");
    let listing = library.listing(&view, Section::Available);
    let island = listing
        .files
        .iter()
        .find(|file| file.row.id == IslandNotes)
        .expect("Island Notes in the filtered listing");
    assert!(!island.row.modified);
    assert!(!island.active);
    assert!(
        listing
            .files
            .iter()
            .all(|file| file.row.parent == "Island station")
    );

    library.set_filter("missing file");
    assert_eq!(
        library.listing(&view, Section::Available).empty,
        Some("No matching files")
    );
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
            .listing(&view, Section::Available)
            .files
            .into_iter()
            .find(|file| file.row.id == IslandNotes)
            .expect("Island Notes in available files during open and retry")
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
    assert_eq!(closed.items.len(), 3);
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
fn pin_survives_close_and_late_insertion_keeps_the_active_tab() {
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
    assert!(matches!(
        library.apply(&view, &target, Command::TogglePin),
        Some(Effect::PinChanged { pinned: true, .. })
    ));
    let replacement = view.rows()[1].id;
    let switch = view.switch(replacement).expect("second open tab");
    assert!(collection.activate(switch));
    library.invalidate_targets(&collection.view());

    let view = collection.view();
    let target = library.menu(&view, HarborNotes).expect("pinned tab").target;
    let Some(Effect::Close(close)) = library.apply(&view, &target, Command::Close) else {
        panic!("expected guarded close");
    };
    assert!(collection.activate(close));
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
    let pinned = library.listing(&view, Section::Pinned);
    assert_eq!(pinned.files[0].row.id, HarborNotes);
    assert!(!pinned.files[0].open);
}

#[test]
fn filtering_distinguishes_empty_scope_from_no_matching_rows() {
    let collection = Collection::new(Sample::Single);
    let mut library = Library::default();
    library.set_filter("missing file");
    assert_eq!(
        library.listing(&collection.view(), Section::Pinned).empty,
        Some("No pinned files")
    );
    assert_eq!(
        library.listing(&collection.view(), Section::OpenTabs).empty,
        Some("No matching files")
    );
}

#[test]
fn duplicate_origins_are_recognized_even_if_the_other_sample_is_closed() {
    let collection = Collection::new(Sample::Single);
    let view = collection.view();
    let library = Library::default();
    let catalog = library.listing(&view, Section::Available);
    for id in [HarborNotes, IslandNotes] {
        let row = catalog
            .files
            .iter()
            .find(|file| file.row.id == id)
            .expect("duplicate sample")
            .row;
        assert!(library.has_duplicate(&view, row));
    }
    let survey = catalog
        .files
        .iter()
        .find(|file| file.row.id == Survey)
        .expect("survey sample")
        .row;
    assert!(!library.has_duplicate(&view, survey));
}
