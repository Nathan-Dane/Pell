use super::*;
use std::path::Path;

fn node(key: u64, depth: u16, label: &str, kind: NodeKind) -> Node {
    Node {
        key: NodeKey::new(key),
        open: None,
        label: label.into(),
        detail: None,
        kind,
        depth,
        expanded: matches!(kind, NodeKind::Folder | NodeKind::Collection).then_some(true),
        reference: false,
        state: NodeState::Ready,
        unsaved: false,
    }
}

/// Live folders have no portable owner yet. This sample stands in for one.
fn sample() -> Vec<Node> {
    let shared = Some(OpenId::new());
    vec![
        node(1, 0, "Travel", NodeKind::Folder),
        Node {
            expanded: Some(false),
            ..node(2, 1, "Engadin", NodeKind::Folder)
        },
        Node {
            open: shared,
            ..node(3, 2, "Packing.md", NodeKind::Note)
        },
        node(4, 2, "Huts.csv", NodeKind::Table),
        node(5, 1, "Budget.csv", NodeKind::Table),
        node(6, 0, "Pinned", NodeKind::Collection),
        Node {
            open: shared,
            reference: true,
            detail: Some("Engadin".into()),
            ..node(7, 1, "Packing.md", NodeKind::Note)
        },
        Node {
            state: NodeState::Offline,
            ..node(8, 0, "Archive", NodeKind::Folder)
        },
    ]
}

fn labels(tree: &Tree) -> Vec<&str> {
    tree.rows().map(|row| &*row.node.label).collect()
}

fn target(tree: &Tree, key: u64) -> Target {
    tree.rows()
        .find(|row| row.node.key == NodeKey::new(key))
        .expect("visible row")
        .target
}

#[test]
fn only_duplicate_tab_names_show_their_parent() {
    let ids: [OpenId; 4] = std::array::from_fn(|_| OpenId::new());
    let mut edited = FileDetails::inspection(Path::new("work/notes.md"));
    edited.identity.modified = true;
    let tabs = tabs(
        [
            (
                ids[0],
                Some(FileDetails::inspection(Path::new("home/notes.md"))),
            ),
            (ids[1], Some(edited)),
            (
                ids[2],
                Some(FileDetails::inspection(Path::new("home/plan.md"))),
            ),
            (ids[3], None),
        ]
        .into_iter(),
        ids[1],
    );
    let compact: Vec<_> = tabs.iter().map(Tab::label).collect();
    assert_eq!(
        compact,
        [
            "notes.md · home",
            "notes.md · work •",
            "plan.md",
            labels::TITLE
        ]
    );
    assert_eq!(tabs[2].located_label(), "plan.md · home");
    assert_eq!(tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(), ids);
    let active: Vec<_> = tabs.iter().filter(|tab| tab.active).collect();
    assert_eq!(active, [&tabs[1]]);
    assert!(tabs[1].modified);
}

#[test]
fn duplicate_tabs_in_folders_with_one_name_show_where_they_differ() {
    let titles = |paths: &[Option<&str>]| -> Vec<String> {
        let ids: Vec<_> = paths.iter().map(|_| OpenId::new()).collect();
        let details = paths
            .iter()
            .map(|path| path.map(|path| FileDetails::inspection(Path::new(path))));
        tabs(ids.iter().copied().zip(details), ids[0])
            .iter()
            .map(|tab| tab.label().replace(MAIN_SEPARATOR_STR, "/"))
            .collect()
    };
    assert_eq!(
        titles(&[
            Some("a/src/x.md"),
            Some("b/src/x.md"),
            Some("src/x.md"),
            Some("home/x.md"),
            Some("a/src/only.md"),
        ]),
        [
            "x.md · a/src",
            "x.md · b/src",
            "x.md · src",
            // Folders that already differ stay short.
            "x.md · home",
            "only.md",
        ]
    );
    // The outermost folder shown is the one that differs.
    assert_eq!(
        titles(&[Some("top/a/lib/src/x.md"), Some("top/b/lib/src/x.md")]),
        ["x.md · a/lib/src", "x.md · b/lib/src"]
    );
    // Closing one leaves nothing to tell apart.
    assert_eq!(titles(&[Some("a/src/x.md")]), ["x.md"]);
    // A repeated path and drafts end the search without a difference.
    assert_eq!(
        titles(&[Some("a/src/x.md"), Some("a/src/x.md"), None, None]),
        ["x.md · a/src", "x.md · a/src", labels::TITLE, labels::TITLE]
    );
}

#[test]
fn filtering_reveals_matches_and_restores_the_supplied_expansion() {
    let mut tree = Tree::default();
    tree.replace(sample());
    let before = [
        "Travel",
        "Engadin",
        "Budget.csv",
        "Pinned",
        "Packing.md",
        "Archive",
    ];
    assert_eq!(labels(&tree), before);

    tree.set_filter("PACK");
    assert_eq!(
        labels(&tree),
        ["Travel", "Engadin", "Packing.md", "Pinned", "Packing.md"]
    );
    // The closed parent is shown open around its match.
    assert_eq!(tree.rows().nth(1).expect("parent").expanded, Some(true));
    // One document keeps two distinct rows.
    let rows: Vec<_> = tree.rows().filter(|row| row.node.open.is_some()).collect();
    assert_eq!(rows[0].node.open, rows[1].node.open);
    assert_ne!(rows[0].node.key, rows[1].node.key);

    // A matching folder does not pull in unrelated children.
    tree.set_filter("engadin");
    assert_eq!(labels(&tree), ["Travel", "Engadin"]);
    assert_eq!(tree.rows().nth(1).expect("match").expanded, Some(false));

    tree.set_filter("nothing");
    assert_eq!(tree.rows().len(), 0);
    tree.set_filter("");
    assert_eq!(labels(&tree), before);
    assert_eq!(tree.rows().nth(1).expect("parent").expanded, Some(false));
}

#[test]
fn targets_retire_with_the_rows_that_displayed_them() {
    let mut tree = Tree::default();
    tree.replace(sample());
    let offline = target(&tree, 8);
    // A failed location stays addressable so it can be retried.
    assert_eq!(
        tree.resolve(&offline).expect("current row").state,
        NodeState::Offline
    );
    tree.set_filter("");
    assert!(tree.resolve(&offline).is_some());

    tree.set_filter("arch");
    assert!(tree.resolve(&offline).is_none());
    let filtered = target(&tree, 8);
    assert!(tree.resolve(&filtered).is_some());

    // The same key in a refreshed listing still needs a fresh target.
    tree.replace(sample());
    assert_eq!(tree.filter(), "arch");
    assert!(tree.resolve(&filtered).is_none());
    assert!(tree.resolve(&target(&tree, 8)).is_some());

    let mut other = Tree::default();
    other.replace(sample());
    assert!(other.resolve(&target(&tree, 8)).is_none());
}

#[test]
fn repeated_keys_resolve_to_the_displayed_row() {
    let mut tree = Tree::default();
    tree.replace(vec![
        node(1, 0, "First.md", NodeKind::Note),
        node(1, 0, "Second.md", NodeKind::Note),
    ]);
    let resolved: Vec<_> = tree
        .rows()
        .map(|row| &*tree.resolve(&row.target).expect("current row").label)
        .collect();
    assert_eq!(resolved, ["First.md", "Second.md"]);
}
