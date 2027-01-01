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
    Node::Group(vec![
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
    ])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortAction {
    Browse,
    Resize(SidebarAction),
    Option(OptionAction),
    Name,
}

/// Sort and browse remains available before the first folder is picked.
pub fn sort(mode: SidebarMode, picked: bool) -> Vec<Node<SortAction, Icon>> {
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
        groups.push(options().map(SortAction::Option));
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
