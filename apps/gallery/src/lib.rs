//! Isolated examples of production controls with synthetic state.

use pell_interface::{Invalid, Surface, Window};
use pell_views::{
    icon::Icon,
    presentation::files::menu::{OptionAction, options},
};

/// Reuse the production declaration without a filesystem, visit or grant.
pub fn folder_options() -> Result<Box<dyn Window<OptionAction, Icon>>, Invalid> {
    pell_host::mount(Surface::Menu(vec![options()]))
}

#[test]
fn synthetic_options_do_not_need_a_browser_or_a_grant() {
    use pell_interface::{Event, Settlement, Update};
    for (key, action) in [
        ("home", OptionAction::Refresh),
        ("end", OptionAction::CollapseAll),
    ] {
        let mut menu = folder_options().expect("gallery");
        let frame = menu.frame().id;
        assert!(matches!(
            menu.input(frame, Event::key(key)),
            Update::Focus(_)
        ));
        assert_eq!(menu.input(frame, Event::key("enter")), Update::Requested);
        assert_eq!(menu.take_request(), Some(action));
        assert_eq!(menu.settle(Settlement::Accepted), Update::Dismiss);
        assert_eq!(menu.input(frame, Event::key("enter")), Update::Ignored);
    }
}

#[test]
fn a_reordered_group_keeps_the_action_bound_to_its_occurrence() {
    use pell_interface::{Event, Node, Update};
    let Node::Group(mut entries) = options() else {
        panic!("options")
    };
    entries.reverse();
    for (id, expected) in [
        ("files.refresh", OptionAction::Refresh),
        ("files.collapse_all", OptionAction::CollapseAll),
    ] {
        let mut menu = pell_host::mount(Surface::Menu(entries.clone())).expect("options");
        let frame = menu.frame().id;
        assert_eq!(menu.input(frame, Event::Accessible(id)), Update::Requested);
        assert_eq!(menu.take_request(), Some(expected));
    }
}
