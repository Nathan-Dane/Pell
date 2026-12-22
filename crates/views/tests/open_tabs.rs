use pell_views::{
    operations::OpenId,
    presentation::{Inspection, shell::OpenTabs},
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
