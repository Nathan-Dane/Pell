use super::*;
use gpui::accesskit::{Live, Node};

/// Keep the full offer label for speech. Only omit a redundant, localized
/// trailing Settings noun when the translation actually uses that form.
pub(super) fn compact(destination: Destination, name: &'static str) -> &'static str {
    if destination == Destination::Changed
        && name == labels::CHANGED
        && let Some((short, noun)) = name.rsplit_once(' ')
        && !short.is_empty()
        && noun.eq_ignore_ascii_case(labels::SETTINGS)
    {
        return short;
    }
    name
}

fn disable(node: &mut Node) {
    node.set_disabled();
    node.set_read_only();
    node.clear_actions();
}

/// Unavailable values have no offer to supply a name. Use the same localized
/// selection description as Views, including the effective forced selection.
pub(super) fn passive(
    base: Stateful<Div>,
    view: &Presentation<'_>,
    target: Target,
) -> Stateful<Div> {
    if view.popup.is_some() {
        return base;
    }
    let Some(row) = view
        .sections
        .iter()
        .flat_map(|s| &s.groups)
        .flat_map(|g| &g.rows)
        .find(|r| item(r, target))
    else {
        return base;
    };
    let label = match (&row.control, target) {
        (Control::Switch { .. }, Target::Control(_)) => row.name.to_owned(),
        (Control::Choice(opts) | Control::Menu(opts), Target::Control(_)) => {
            let Some(current) = opts.iter().find(|c| c.selected) else {
                return base;
            };
            labels::select(row.name, current.label)
        }
        (Control::Choice(opts), Target::Choice(_, id)) => {
            let Some(option) = opts.iter().find(|c| c.id == id) else {
                return base;
            };
            labels::select(row.name, option.label)
        }
        _ => return base,
    };
    base.role(Role::Button)
        .aria_label(label)
        .a11y_synthetic_children(|b| disable(b.parent_node()))
}

pub(super) fn toggled(
    button: Stateful<Div>,
    view: &Presentation<'_>,
    role: Role,
    checked: bool,
) -> Stateful<Div> {
    button.when(view.popup.is_none(), |b| {
        b.role(role).aria_toggled(toggle(checked))
    })
}

pub(super) fn status(message: &'static str) -> Stateful<Div> {
    line()
        .id("settings-status")
        .role(Role::Status)
        .aria_label(message)
        .a11y_synthetic_children(|b| b.parent_node().set_live(Live::Polite))
        .child(div().flex_1().min_w_0().child(message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::accesskit::Action;
    use pell_views::preferences::{StatusCounts, ThemeChoice};

    fn node(face: Stateful<Div>) -> Node {
        let mut node = Node::new(face.a11y_role().expect("accessible face"));
        face.write_a11y_info(&mut node);
        node
    }

    fn assert_passive(
        v: &Presentation<'_>,
        t: Target,
        role: Role,
        label: &str,
        checked: Option<bool>,
    ) {
        assert!(v.offer(t).is_none());
        let mut face = passive(div().id("test-control"), v, t);
        if let Some(on) = checked {
            face = toggled(face, v, role, on);
        }
        let mut n = node(face);
        assert_eq!(n.label(), Some(label));
        assert_eq!(n.role(), role);
        assert_eq!(n.toggled(), checked.map(toggle));
        for action in [Action::Click, Action::Focus, Action::SetValue] {
            assert!(!n.supports_action(action));
        }
        // GPUI calls the synthetic-children hook after writing the element.
        disable(&mut n);
        assert!(n.is_disabled() && n.is_read_only());
    }

    #[test]
    fn protected_and_pending_values_keep_names_and_states() {
        let values = Settings {
            theme: ThemeChoice::Dark,
            status_counts: StatusCounts::Hidden,
            folders_first: true,
            ..Default::default()
        };
        let mut panel = Panel::new(Catalog::new(values, Access::ReadOnly));
        for pending in [false, true] {
            if pending {
                panel.replace_pending(Catalog::new(values, Access::ReadOnly));
            }
            let page = panel
                .present()
                .offer(Target::Page(Destination::Changed))
                .expect("Changed");
            panel.dispatch(&page, Input::Activate);
            let v = panel.present();
            let rows: Vec<_> = v
                .sections
                .iter()
                .flat_map(|s| &s.groups)
                .flat_map(|g| &g.rows)
                .collect();
            assert_eq!(rows.len(), 3);
            let Control::Choice(opts) = &rows[0].control else {
                panic!("theme")
            };
            for c in opts {
                assert_passive(
                    &v,
                    Target::Choice(rows[0].id, c.id),
                    Role::RadioButton,
                    &labels::select(labels::THEME, c.label),
                    Some(c.selected),
                );
            }
            assert_passive(
                &v,
                Target::Control(rows[1].id),
                Role::Button,
                &labels::select(labels::STATUS_COUNTS, labels::HIDDEN),
                None,
            );
            assert_passive(
                &v,
                Target::Control(rows[2].id),
                Role::Switch,
                labels::FOLDERS_FIRST,
                Some(true),
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn forced_transparency_reports_effective_reduced() {
        let panel = Panel::new(Catalog::with_contrast(
            Settings::default(),
            Access::Editable,
            true,
        ));
        let v = panel.present();
        let row = v.sections[0].groups[0]
            .rows
            .iter()
            .find(|r| r.unavailable == Some(labels::FORCED_SOLID))
            .expect("forced transparency");
        let Control::Choice(opts) = &row.control else {
            panic!("transparency")
        };
        for c in opts {
            assert_passive(
                &v,
                Target::Choice(row.id, c.id),
                Role::RadioButton,
                &labels::select(labels::TRANSPARENCY, c.label),
                Some(c.selected),
            );
            assert_eq!(c.selected, c.label == labels::REDUCED);
        }
    }

    #[test]
    fn popup_owns_accessibility_and_compact_navigation_preserves_the_full_name() {
        let mut panel = Panel::new(Catalog::new(
            Settings {
                theme: ThemeChoice::Dark,
                status_counts: StatusCounts::Hidden,
                folders_first: true,
                ..Default::default()
            },
            Access::Editable,
        ));
        let v = panel.present();
        let changed = v.navigation.last().expect("Changed");
        assert_eq!(changed.changed, 3);
        let short = compact(changed.destination, changed.name);
        assert!(!short.is_empty() && short.len() < changed.name.len());
        assert_eq!(
            v.label(Target::Page(changed.destination)),
            Some(labels::CHANGED)
        );
        assert_eq!(
            compact(changed.destination, labels::RESULTS),
            labels::RESULTS
        );
        let row = v.sections[0].groups[0].rows[0];
        let Control::Choice(opts) = &row.control else {
            panic!("theme")
        };
        let option = Target::Choice(row.id, opts[0].id);
        panel.set_layout(true, false);
        let selector = panel.present().offer(Target::Selector).expect("selector");
        panel.dispatch(&selector, Input::Activate);
        let v = panel.present();
        assert!(v.offer(option).is_none());
        assert!(v.offer(Target::Page(Destination::Changed)).is_some());
        let base = passive(div().id("covered"), &v, option);
        assert_eq!(
            toggled(base, &v, Role::RadioButton, false).a11y_role(),
            None
        );
    }

    #[test]
    fn visible_status_is_named_for_protection_and_failures() {
        for message in [
            labels::READ_ONLY,
            labels::READ_FAILED,
            labels::STALE,
            labels::BUSY,
            labels::SAVE_FAILED,
        ] {
            let n = node(status(message));
            assert_eq!(n.role(), Role::Status);
            assert_eq!(n.label(), Some(message));
        }
    }
}
