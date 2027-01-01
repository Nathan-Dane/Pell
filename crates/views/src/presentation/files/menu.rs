//! Files options shared by the folder and sort menus.
use super::labels;
use crate::{
    icon::Icon,
    tool::Tool,
    window::{SidebarAction, SidebarMode},
};
use pell_intents::{Entry, Node};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptionAction {
    Refresh,
    CollapseAll,
}

pub fn options() -> Node<OptionAction, Icon> {
    Node::Group(folder_commands())
}

fn folder_commands() -> Vec<Node<OptionAction, Icon>> {
    vec![
        Node::Command(Entry::new(
            "files.refresh",
            OptionAction::Refresh,
            labels::REFRESH,
            Some(Icon::Retry),
        )),
        Node::Command(Entry::new(
            "files.collapse_all",
            OptionAction::CollapseAll,
            labels::COLLAPSE_ALL,
            Some(Icon::CollapseAll),
        )),
    ]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortAction {
    Browse,
    Resize(SidebarAction),
    Show,
    Option(OptionAction),
    Name,
}

/// Sort and browse remains available before the first folder is picked.
pub fn sort(mode: SidebarMode, picked: bool) -> Vec<Node<SortAction, Icon>> {
    sort_with_show(mode, picked, false)
}

/// Only the window knows the document and path behind this offer.
pub fn sort_with_show(
    mode: SidebarMode,
    picked: bool,
    can_show: bool,
) -> Vec<Node<SortAction, Icon>> {
    let Some(action) = mode.size_action() else {
        return Vec::new();
    };
    let size = match action {
        SidebarAction::Full => Tool::FullSidebar,
        SidebarAction::Restore => Tool::RestoreSidebar,
    };
    let browse = Tool::BrowseFolders;
    let mut groups = vec![Node::Group(vec![
        Node::Command(Entry::new(
            "files.browse",
            SortAction::Browse,
            browse.label(),
            Some(browse.icon()),
        )),
        Node::Command(Entry::new(
            action.command().definition().id,
            SortAction::Resize(action),
            size.label(),
            Some(size.icon()),
        )),
    ])];
    if picked {
        let mut folder = Vec::new();
        if can_show {
            folder.push(Node::Command(Entry::new(
                "files.show",
                SortAction::Show,
                labels::SHOW_IN_FILES,
                Some(Icon::ShowInFiles),
            )));
        }
        folder.extend(
            folder_commands()
                .into_iter()
                .map(|node| node.map(SortAction::Option)),
        );
        groups.push(Node::Group(folder));
    }
    let mut name = Entry::new(
        "files.order.name",
        SortAction::Name,
        labels::SORT_NAME,
        Some(Icon::Check),
    );
    name.checked = Some(true);
    groups.push(Node::Group(vec![
        Node::Caption(labels::SORT_BY.to_owned()),
        Node::Command(name),
    ]));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_precedes_refresh_only_in_an_eligible_sort_group() {
        for mode in [SidebarMode::Dock, SidebarMode::Sheet, SidebarMode::Full] {
            assert_eq!(sort_with_show(mode, false, true), sort(mode, false));
            let mut shown = sort_with_show(mode, true, true);
            let Node::Group(folder) = &mut shown[1] else {
                panic!("folder commands")
            };
            let Node::Command(show) = folder.remove(0) else {
                panic!("show command")
            };
            assert_eq!(show.id, "files.show");
            assert_eq!(show.action, SortAction::Show);
            assert_eq!(show.label, labels::SHOW_IN_FILES);
            assert_eq!(show.icon, Some(Icon::ShowInFiles));
            assert!(show.enabled && show.checked.is_none());
            assert_eq!(shown, sort(mode, true));
            assert_eq!(shown[1], options().map(SortAction::Option));
        }
        assert!(sort_with_show(SidebarMode::Hidden, true, true).is_empty());
    }

    #[test]
    fn sort_keeps_browse_and_selected_name_around_the_available_commands() {
        use SidebarMode::{Dock, Full, Hidden, Sheet};
        for picked in [false, true] {
            assert!(sort(Hidden, picked).is_empty());
            for (mode, action, id, tool) in [
                (Dock, SidebarAction::Full, "files.full", Tool::FullSidebar),
                (Sheet, SidebarAction::Full, "files.full", Tool::FullSidebar),
                (
                    Full,
                    SidebarAction::Restore,
                    "files.restore",
                    Tool::RestoreSidebar,
                ),
            ] {
                let groups = sort(mode, picked);
                let [Node::Group(first), middle @ .., Node::Group(last)] = groups.as_slice() else {
                    panic!("sort groups")
                };
                let [Node::Command(browse), Node::Command(size)] = first.as_slice() else {
                    panic!("browse and size")
                };
                assert_eq!(browse.action, SortAction::Browse);
                assert_eq!(size.action, SortAction::Resize(action));
                assert_eq!(size.id, id);
                assert_eq!(size.label, tool.label());
                assert_eq!(size.icon, Some(tool.icon()));
                if picked {
                    assert_eq!(middle, &[options().map(SortAction::Option)]);
                } else {
                    assert!(middle.is_empty());
                }
                let [Node::Caption(title), Node::Command(name)] = last.as_slice() else {
                    panic!("sort order")
                };
                assert_eq!(title, labels::SORT_BY);
                assert_eq!(name.action, SortAction::Name);
                assert_eq!(name.checked, Some(true));
                assert_eq!(name.label, labels::SORT_NAME);
                assert_eq!(name.icon, Some(Icon::Check));
            }
        }
    }

    #[test]
    fn folder_options_keep_distinct_bindings_and_existing_labels() {
        let Node::Group(commands) = options() else {
            panic!("folder options group")
        };
        let [Node::Command(refresh), Node::Command(collapse)] = commands.as_slice() else {
            panic!("two folder commands")
        };
        assert_eq!(refresh.id, "files.refresh");
        assert_eq!(collapse.id, "files.collapse_all");
        assert_eq!(refresh.action, OptionAction::Refresh);
        assert_eq!(collapse.action, OptionAction::CollapseAll);
        assert_eq!(refresh.label, labels::REFRESH);
        assert_eq!(collapse.label, labels::COLLAPSE_ALL);
        assert_eq!(refresh.icon, Some(Icon::Retry));
        assert_eq!(collapse.icon, Some(Icon::CollapseAll));
        assert!(refresh.enabled && collapse.enabled);
        assert_eq!((refresh.checked, collapse.checked), (None, None));
    }
}
