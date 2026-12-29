use super::super::fixture as examples;
use super::*;
use pell_actions::draft::Setting;

#[test]
fn reload_uses_the_current_layer_and_expires_on_every_accepted_activation() {
    let mut panel = Panel::new(examples::catalog().with_reload(true));
    let reload = Target::Reload;
    let stale = offered(&panel, reload);
    panel.resized();
    assert_eq!(panel.dispatch(&stale, Event::Activate), None);
    key(&mut panel, Event::Travel(Travel::Previous));
    assert_eq!(panel.present().focus, reload);
    assert_eq!(panel.present().label(reload), Some(en::RELOAD));
    key(&mut panel, Event::Travel(Travel::Previous));
    assert_eq!(panel.present().focus, Target::Close);
    key(&mut panel, Event::Travel(Travel::Next));
    let offer = offered(&panel, reload);
    assert_eq!(
        panel.dispatch(&offer, Event::Activate),
        Some(Effect::Reload)
    );
    assert_eq!(panel.dispatch(&offer, Event::Activate), None);
    for owner in [Target::Control(RowId("palette")), Target::Selector] {
        panel.set_narrow(owner == Target::Selector);
        let old = offered(&panel, reload);
        activate(&mut panel, owner);
        assert!(panel.present().offer(reload).is_none());
        assert_eq!(panel.dispatch(&old, Event::Activate), None);
        key(&mut panel, Event::Escape);
        assert_eq!(panel.dispatch(&old, Event::Activate), None);
    }
    panel.set_narrow(false);
    let last = Target::Control(RowId("palette"));
    assert_eq!(
        panel.dispatch(&offered(&panel, last), Event::Focus),
        Some(Effect::Refresh)
    );
    key(&mut panel, Event::Travel(Travel::Down));
    assert_eq!(
        panel.present().focus,
        panel.present().first_primary().expect("first row")
    );
}

#[test]
fn reload_focus_survives_only_an_uninterrupted_pending_read() {
    let catalog =
        |enabled| Catalog::new(Settings::default(), Access::ReadOnly).with_reload(enabled);
    for (navigate, failed) in [(false, true), (true, true), (false, false)] {
        let mut panel = Panel::new(catalog(true));
        let old = offered(&panel, Target::Reload);
        assert_eq!(activate(&mut panel, Target::Reload), Effect::Reload);
        for _ in 0..2 {
            panel.replace_pending(catalog(false));
            assert!(panel.present().offer(Target::Reload).is_none());
            assert_eq!(panel.dispatch(&old, Event::Activate), None);
            key(&mut panel, Event::Focus);
        }
        if navigate {
            key(&mut panel, Event::Travel(Travel::Previous));
            assert_eq!(panel.present().focus, Target::Search);
        }
        panel.replace(catalog(failed));
        assert_eq!(panel.present().focus == Target::Reload, failed && !navigate);
        if !failed {
            panel.replace(catalog(true));
            assert_ne!(panel.present().focus, Target::Reload);
        }
        assert_eq!(panel.dispatch(&old, Event::Activate), None);
    }
}

#[test]
fn profile_issues_distinguish_retained_values_and_offer_standalone_recovery() {
    use ProfileIssue::*;
    assert_eq!(Startup.message(), en::READ_FAILED);
    assert!(!Retained.message().contains("defaults"));
    assert!(Retained.message().contains("previous"));
    for issue in [Startup, Retained, Protected, Stale, Busy, Save] {
        assert!(issue.notice().contains(en::SETTINGS));
        assert!(issue.notice().contains(en::RELOAD));
    }
    assert_eq!(
        ProfileIssue::change(&storage::ChangeError::Io(std::io::Error::other("write"))),
        Save
    );
}

#[test]
fn grouped_fixture_projects_semantics_and_portable_primary_targets() {
    let catalog = examples::catalog();
    check_catalog(&catalog);
    let mut panel = Panel::new(catalog);
    let view = panel.present();
    assert_eq!(
        view.navigation.iter().map(|n| n.icon).collect::<Vec<_>>(),
        [
            PageIcon::Settings,
            PageIcon::Appearance,
            PageIcon::Reading,
            PageIcon::Files,
            PageIcon::Changed
        ]
    );
    assert_eq!(view.preview, None);
    let groups = &view.sections[0].groups;
    assert_eq!(groups.len(), 2);
    assert!(
        groups
            .iter()
            .all(|g| g.heading.is_some() && g.description.is_some())
    );
    assert_eq!(view.first_primary(), Some(Target::Decrease(SIZE)));
    assert_eq!(view.primary(RowId("information")), None);
    assert_eq!(
        view.primary(RowId("restore")),
        Some(Target::Control(RowId("restore")))
    );
    assert_eq!(en::stepper_value(12, "pt"), "12 pt");
    for (id, expected) in [
        (
            "group",
            Settings {
                folders_first: true,
                ..Settings::default()
            },
        ),
        (
            "outline",
            Settings {
                contrast: ContrastChoice::AlwaysOn,
                ..Settings::default()
            },
        ),
    ] {
        assert_eq!(
            activate(&mut panel, Target::Control(RowId(id))),
            Effect::Propose(&expected)
        );
    }
    for (line_spacing, enabled, disabled) in [
        (
            LineSpacing::Compact,
            Target::Increase(SIZE),
            Target::Decrease(SIZE),
        ),
        (
            LineSpacing::Relaxed,
            Target::Decrease(SIZE),
            Target::Increase(SIZE),
        ),
    ] {
        panel.replace(examples::catalog_for(Settings {
            line_spacing,
            ..Settings::default()
        }));
        assert_eq!(panel.present().first_primary(), Some(enabled));
        assert!(panel.present().offer(disabled).is_none());
        assert_eq!(
            activate(&mut panel, enabled),
            Effect::Propose(&Settings::default())
        );
    }
    activate(&mut panel, READING);
    assert_eq!(panel.present().preview, Some(PreviewKind::Workspace));
    search(&mut panel, "adjust sample");
    assert_eq!(panel.present().count, 3);
    assert_eq!(panel.present().preview, None);
    activate(&mut panel, CHANGED);
    assert_eq!(panel.present().preview, None);
}

#[test]
fn disabled_choices_are_skipped_even_when_folded_reordered_or_named_alike() {
    for (id, folded) in [("tone", false), ("tone", true), ("palette", false)] {
        let mut panel = Panel::new(examples::catalog());
        panel.set_layout(false, folded);
        let row = RowId(id);
        let owner = Target::Control(row);
        let current = Target::Choice(row, OptionId("follow-system"));
        let disabled = Target::Choice(row, OptionId("light"));
        let next = Target::Choice(row, OptionId("dark"));
        let menu = folded || id == "palette";
        if menu {
            activate(&mut panel, owner);
        } else {
            assert_eq!(
                panel.dispatch(&offered(&panel, current), Event::Focus),
                Some(Effect::Refresh)
            );
        }
        let view = panel.present();
        assert_eq!(view.focus, current);
        assert_eq!(view.label(current), view.label(next));
        assert!(view.offer(disabled).is_none());
        let stale = offered(&panel, next);
        key(
            &mut panel,
            Event::Travel(if menu { Travel::Down } else { Travel::Right }),
        );
        assert_eq!(panel.present().focus, next);
        let dark = Settings {
            theme: ThemeChoice::Dark,
            ..Settings::default()
        };
        assert_eq!(key(&mut panel, Event::Activate), Effect::Propose(&dark));
        let mut replacement = examples::catalog_for(dark);
        let rows = &mut replacement.pages[0].groups[1].rows;
        rows.reverse();
        for row in rows {
            if let Control::Choice(items) | Control::Menu(items) = &mut row.control {
                items.reverse();
                items[0].label = "Dunkel";
            }
        }
        panel.replace(replacement);
        assert_eq!(panel.dispatch(&stale, Event::Activate), None);
        if menu {
            activate(&mut panel, owner);
        }
        assert_eq!(panel.present().primary(row), Some(next));
        assert!(panel.present().offer(disabled).is_none());
        assert_eq!(
            activate(&mut panel, current),
            Effect::Propose(&Settings::default())
        );
        panel.set_layout(false, false);
        search(&mut panel, "DUNKEL");
        assert_eq!(panel.present().count, 2);
    }
}

#[test]
fn accent_menu_search_keyboard_and_reset_preserve_hidden_recovery() {
    let initial = Settings {
        draft_recovery: Setting::Off,
        ..Settings::default()
    };
    let changed = Settings {
        accent: AccentChoice::Ember,
        ..initial
    };
    let id = RowId("accent");
    let owner = Target::Control(id);
    for catalog in [
        Catalog::new(initial, Access::Editable),
        examples::catalog_for(initial),
    ] {
        let mut panel = Panel::new(catalog);
        search(&mut panel, "accent colour nether");
        let view = panel.present();
        assert_eq!(view.count, 1);
        assert_eq!(view.label(owner), Some("Accent colour, Lagoon"));
        let Control::Menu(items) = &view.sections[0].groups[0].rows[0].control else {
            panic!("accent menu")
        };
        assert_eq!(
            items.iter().map(|item| item.label).collect::<Vec<_>>(),
            ["Lagoon", "Ember", "Rose", "Fern", "Nether"]
        );
        key(&mut panel, Event::Travel(Travel::Down));
        assert_eq!(panel.present().focus, owner);
        key(&mut panel, Event::Activate);
        key(&mut panel, Event::Travel(Travel::Down));
        let ember = Target::Choice(id, OptionId("ember"));
        assert_eq!(panel.present().focus, ember);
        assert_eq!(panel.present().label(ember), Some("Accent colour, Ember"));
        assert_eq!(key(&mut panel, Event::Activate), Effect::Propose(&changed));
    }

    let mut panel = Panel::new(examples::catalog_for(changed));
    assert_eq!(
        activate(&mut panel, Target::Control(RowId("restore"))),
        Effect::Propose(&initial)
    );
    activate(&mut panel, CHANGED);
    assert_eq!(
        panel.present().label(Target::Reset(id)),
        Some("Reset Accent colour to Lagoon")
    );
    assert_eq!(
        activate(&mut panel, Target::Reset(id)),
        Effect::Propose(&initial)
    );
}

#[test]
fn every_visible_choice_projects_once_and_resets_only_its_field() {
    let settings = Settings {
        theme: ThemeChoice::Dark,
        accent: AccentChoice::Nether,
        contrast: ContrastChoice::FollowSystem,
        transparency: TransparencyChoice::AlwaysSolid,
        line_spacing: LineSpacing::Compact,
        status_counts: StatusCounts::Hidden,
        folders_first: true,
        draft_recovery: Setting::Off,
    };
    macro_rules! verify {
        ($field:ident, $ty:ty) => {
            for &value in <$ty>::ALL {
                let current = Settings {
                    $field: value,
                    ..settings
                };
                let catalog = Catalog::project(current, Access::Editable, false, true);
                check_catalog(&catalog);
                let id = RowId(Settings::KEYS.$field);
                let row = catalog
                    .pages()
                    .iter()
                    .flat_map(|p| &p.groups)
                    .flat_map(|g| &g.rows)
                    .find(|r| r.id == id)
                    .expect("declared field");
                let (Control::Choice(items) | Control::Menu(items)) = &row.control else {
                    panic!("choices")
                };
                assert_eq!(items.len(), <$ty>::ALL.len());
                for &option in <$ty>::ALL {
                    let item = items
                        .iter()
                        .find(|i| i.id == OptionId(option.id()))
                        .expect("stored choice");
                    assert_eq!(item.selected, option == value);
                    if let Some(action) = &item.select {
                        assert_eq!(
                            catalog.resolve(&action.intent),
                            Some(&Settings {
                                $field: option,
                                ..current
                            })
                        );
                    }
                }
                assert_eq!(row.changed, value != <$ty>::default());
                if let Some(reset) = &row.reset {
                    assert_eq!(
                        catalog.resolve(&reset.intent),
                        Some(&Settings {
                            $field: <$ty>::default(),
                            ..current
                        })
                    );
                }
            }
        };
    }
    verify!(theme, ThemeChoice);
    verify!(accent, AccentChoice);
    verify!(contrast, ContrastChoice);
    verify!(transparency, TransparencyChoice);
    verify!(line_spacing, LineSpacing);
    verify!(status_counts, StatusCounts);
}

#[test]
fn hidden_recovery_is_neither_counted_nor_reset_by_the_panel() {
    for draft_recovery in [Setting::On, Setting::Off] {
        let hidden = Settings {
            draft_recovery,
            ..Settings::default()
        };
        let one_change = Settings {
            theme: ThemeChoice::Dark,
            ..hidden
        };
        let catalog = Catalog::new(one_change, Access::Editable);
        assert!(
            catalog
                .pages()
                .iter()
                .flat_map(|p| &p.groups)
                .flat_map(|g| &g.rows)
                .all(|row| row.id != RowId(Settings::KEYS.draft_recovery))
        );
        let mut panel = Panel::new(catalog);
        activate(&mut panel, CHANGED);
        assert_eq!(panel.present().count, 1);
        assert!(panel.present().offer(Target::ResetAll).is_none());

        for two_changes in [
            Settings {
                folders_first: true,
                ..one_change
            },
            Settings {
                accent: AccentChoice::Rose,
                ..one_change
            },
        ] {
            let mut panel = Panel::new(Catalog::new(two_changes, Access::Editable));
            activate(&mut panel, CHANGED);
            assert_eq!(panel.present().count, 2);
            assert_eq!(activate(&mut panel, Target::ResetAll), Effect::ResetAll);
            assert_eq!(panel.reset_proposal(), Some(hidden));
        }
    }
}
