//! Files options shared by the folder and sort menus.
use super::labels;
use crate::icon::Icon;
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

#[cfg(test)]
mod tests {
    use super::*;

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
