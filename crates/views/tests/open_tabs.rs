use pell_views::{
    operations::OpenId,
    presentation::{
        Inspection, Presenter, SourceCommand,
        shell::{OpenState, OpenTabs, RecentFiles},
    },
    window::Screen,
};
use std::path::{MAIN_SEPARATOR, PathBuf};

fn screen(path: Option<&str>) -> Screen {
    let reader = Inspection::new(|_| unreachable!("the list reads no contents"));
    Screen::Inspection(match path {
        Some(path) => reader.with_path(PathBuf::from(path)),
        None => reader,
    })
}

fn replace(list: &mut OpenTabs, ids: &[OpenId], paths: &[Option<&str>], active: usize) -> bool {
    let screens: Vec<_> = paths.iter().map(|path| screen(*path)).collect();
    let items = ids.iter().copied().zip(screens.iter().map(Screen::details));
    list.replace(items, ids[active])
}

fn listed(paths: &[Option<&str>], active: usize) -> (Vec<OpenId>, OpenTabs) {
    let ids: Vec<_> = paths.iter().map(|_| OpenId::new()).collect();
    let mut list = OpenTabs::default();
    assert!(replace(&mut list, &ids, paths, active));
    (ids, list)
}

fn shown(list: &OpenTabs) -> Vec<OpenId> {
    list.rows().map(|tab| tab.id).collect()
}

fn locations(list: &OpenTabs) -> Vec<Option<String>> {
    list.rows()
        .map(|tab| {
            let location = tab.location.as_ref()?;
            Some(location.replace(MAIN_SEPARATOR, "/"))
        })
        .collect()
}

#[test]
fn open_tabs_with_one_name_always_show_different_locations() {
    let (_, list) = listed(
        &[
            Some("a/work/notes.md"),
            Some("b/work/notes.md"),
            Some("home/notes.md"),
            Some("work/plan.md"),
            Some("same/copy.md"),
            Some("same/copy.md"),
            None,
            None,
        ],
        0,
    );
    let expected = [
        "a/work",
        "b/work",
        "home",
        "work",
        "same · tab 5",
        "same · tab 6",
        "tab 7",
        "tab 8",
    ];
    assert_eq!(locations(&list), expected.map(|text| Some(text.to_owned())));

    // One tab without a location has nothing to tell apart.
    let (_, list) = listed(&[None, Some("plan.md")], 0);
    assert_eq!(locations(&list), [None, None]);
}

#[test]
fn rows_carry_their_own_full_path_through_save_as() {
    let native = |path: &str| path.replace('/', std::path::MAIN_SEPARATOR_STR);
    let paths = ["a/work/notes.md", "b/work/notes.md"].map(native);
    let full = |list: &OpenTabs| -> Vec<_> {
        let rows = list.rows();
        rows.map(|tab| tab.full_path.as_deref().map(str::to_owned))
            .collect()
    };
    let (ids, mut list) = listed(&[Some(paths[0].as_str()), Some(paths[1].as_str())], 0);
    assert_eq!(full(&list), paths.clone().map(Some));

    // Only a distant folder changes here, so the short location stays "work".
    let (ids, mut moved) = (vec![ids[0]], listed(&[Some(paths[0].as_str())], 0).1);
    assert!(replace(&mut moved, &ids, &[Some(paths[0].as_str())], 0));
    let short = locations(&moved);
    assert!(replace(&mut moved, &ids, &[Some(paths[1].as_str())], 0));
    assert_eq!(locations(&moved), short);
    assert_eq!(full(&moved), [Some(paths[1].clone())]);

    // A closed tab leaves no path behind.
    assert!(replace(&mut list, &ids, &[Some(paths[1].as_str())], 0));
    assert_eq!(full(&list), [Some(paths[1].clone())]);

    let mut recent = RecentFiles::default();
    assert!(recent.replace(&paths.clone().map(PathBuf::from)));
    for (row, path) in paths.iter().enumerate() {
        assert_eq!(&*recent.row(row).expect("file").full_path, path);
    }
}

#[test]
fn a_draft_row_says_it_has_no_destination() {
    use pell_views::presentation::files::labels;
    let draft = Screen::Example(Presenter::untitled());
    let id = OpenId::new();
    let mut list = OpenTabs::default();
    assert!(list.replace(std::iter::once((id, draft.details())), id));
    let row = list.row(0).expect("draft");
    assert_eq!(row.full_path.as_deref(), Some(labels::NO_DESTINATION));
}

#[test]
fn the_tab_filter_matches_every_word_in_the_name_or_location() {
    let paths = [
        Some("home/Notes.md"),
        Some("work/Notes.md"),
        Some("work/Plan.md"),
    ];
    let (ids, mut list) = listed(&paths, 1);
    // Enter without a query keeps the active tab.
    assert_eq!((shown(&list), list.lead()), (ids.clone(), Some(1)));
    list.set_query("NOTES");
    assert_eq!((shown(&list), list.lead()), (ids[..2].to_vec(), Some(0)));
    list.set_query("work  notes");
    assert_eq!((shown(&list), list.lead()), (vec![ids[1]], Some(0)));
    assert_eq!(list.row(0).map(|tab| tab.id), Some(ids[1]));
    assert!(list.row(1).is_none());
    list.set_query("missing");
    assert_eq!((list.count(), list.lead()), (0, None));
    list.set_query("  ");
    assert_eq!((shown(&list), list.lead()), (ids, Some(1)));
}

#[test]
fn a_live_tab_list_keeps_its_query_and_identities() {
    let paths = [Some("work/a.md"), Some("work/b.md"), Some("home/c.md")];
    let (mut ids, mut list) = listed(&paths, 0);
    list.set_query("work");
    assert!(!replace(&mut list, &ids, &paths, 0));

    // A finished Open joins the matches. Existing rows keep their documents.
    ids.push(OpenId::new());
    let paths = [paths[0], paths[1], paths[2], Some("work/d.md")];
    assert!(replace(&mut list, &ids, &paths, 0));
    assert_eq!(list.query(), "work");
    assert_eq!(shown(&list), [ids[0], ids[1], ids[3]]);

    // Save As and close leave no row for the old location or document.
    let moved = [Some("home/a.md"), Some("work/d.md")];
    assert!(replace(&mut list, &[ids[0], ids[3]], &moved, 0));
    assert_eq!(shown(&list), [ids[3]]);
    assert_eq!(list.ids().collect::<Vec<_>>(), [ids[0], ids[3]]);
}

#[test]
fn unsaved_tabs_share_the_filter_and_identities_of_the_full_list() {
    let mut screens = [
        screen(Some("work/plan.md")),
        Screen::Example(Presenter::untitled()),
    ];
    let ids: [OpenId; 2] = std::array::from_fn(|_| OpenId::new());
    let mut list = OpenTabs::default();
    let install = |list: &mut OpenTabs, screens: &[Screen]| {
        let items = ids.iter().copied().zip(screens.iter().map(Screen::details));
        list.replace(items, ids[0])
    };
    assert!(install(&mut list, &screens));
    list.set_unsaved_only(true);
    assert_eq!((list.count(), list.lead()), (0, None));

    let Screen::Example(draft) = &mut screens[1] else {
        panic!("draft")
    };
    let input = draft.source_input().expect("input");
    draft.replace_source(&input, "text").expect("edit");
    // The first edit changes the list. Later typing leaves it alone.
    assert!(install(&mut list, &screens));
    assert!(!install(&mut list, &screens));
    assert_eq!(shown(&list), [ids[1]]);
    // Enter without a query must not leave the active tab for a draft.
    assert_eq!(list.lead(), None);
    list.set_query("plan");
    assert_eq!(list.count(), 0);
    list.set_unsaved_only(false);
    assert_eq!((shown(&list), list.query()), (vec![ids[0]], "plan"));
}

#[test]
fn recent_files_need_a_query_before_enter_can_open_one() {
    let paths = ["work/Plan.md", "home/notes.md"].map(PathBuf::from);
    let mut recent = RecentFiles::default();
    assert!(recent.replace(&paths));
    assert!(!recent.replace(&paths));
    assert_eq!((recent.count(), recent.lead()), (2, None));
    recent.set_query("WORK plan");
    assert_eq!((recent.count(), recent.lead()), (1, Some(0)));
    assert_eq!(recent.row(0).map(|file| &*file.path), Some(&*paths[0]));
    assert_eq!(recent.row(0).expect("match").label(), "Plan.md · work");

    // A newly opened file moves to the front and the query stays.
    let paths = ["work/plan-b.md", "work/Plan.md"].map(PathBuf::from);
    assert!(recent.replace(&paths));
    assert_eq!(recent.count(), 2);
    assert_eq!(recent.paths().count(), 2);
    recent.set_query("missing");
    assert_eq!((recent.count(), recent.lead()), (0, None));
}

#[test]
fn unchanged_documents_do_not_need_new_labels() {
    let mut screens = vec![
        screen(Some("work/plan.md")),
        Screen::Example(Presenter::untitled()),
        Screen::Example(Presenter::untitled()),
    ];
    let mut ids: Vec<_> = screens.iter().map(|_| OpenId::new()).collect();
    let mut seen = OpenState::default();
    let changed = |seen: &mut OpenState, ids: &[OpenId], screens: &[Screen], active: usize| {
        let first = seen.changed(ids.iter().copied().zip(screens), ids[active]);
        // Asking again, as each idle frame does, finds nothing new.
        for _ in 0..3 {
            assert!(!seen.changed(ids.iter().copied().zip(screens), ids[active]));
        }
        first
    };
    assert!(changed(&mut seen, &ids, &screens, 0));
    assert!(changed(&mut seen, &ids, &screens, 1));

    // The first edit marks the tab. More typing changes no label. Undo clears
    // the mark only once the draft is empty again, and Redo restores it.
    let steps = [
        (Ok("a"), "a", true),
        (Ok("b"), "ab", false),
        (Err(SourceCommand::Undo), "a", false),
        (Err(SourceCommand::Undo), "", true),
        (Err(SourceCommand::Redo), "a", true),
    ];
    for (step, text, expected) in steps {
        let Screen::Example(draft) = &mut screens[1] else {
            panic!("draft")
        };
        let input = draft.source_input().expect("input");
        match step {
            Ok(typed) => draft.insert_source(&input, None, typed).expect("type"),
            Err(command) => {
                draft.source_command(&input, command).expect("history");
            }
        }
        assert_eq!(draft.source_input().expect("input").text, text);
        assert_eq!(screens[1].dirty(), !text.is_empty(), "{text}");
        assert_eq!(changed(&mut seen, &ids, &screens, 1), expected, "{text}");
    }

    // A move, a replaced document and closing any tab each count once.
    ids.swap(1, 2);
    screens.swap(1, 2);
    assert!(changed(&mut seen, &ids, &screens, 2));
    ids[1] = OpenId::new();
    assert!(changed(&mut seen, &ids, &screens, 2));
    ids.pop();
    screens.pop();
    assert!(changed(&mut seen, &ids, &screens, 0));
    ids.remove(0);
    screens.remove(0);
    assert!(changed(&mut seen, &ids, &screens, 0));
}
