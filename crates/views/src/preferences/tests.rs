use super::*;
use std::collections::HashSet;

fn contrast<T>(catalog: &Catalog<T>) -> &Row {
    catalog.pages()[0].groups[0]
        .rows
        .iter()
        .find(|r| r.id == RowId("contrast"))
        .expect("contrast")
}

fn choices(row: &Row) -> &[Choice] {
    let Control::Choice(choices) = &row.control else {
        panic!("expected choice group")
    };
    choices
}

fn check_catalog<T>(catalog: &Catalog<T>) {
    let mut pages = HashSet::new();
    let mut groups = HashSet::new();
    let mut rows = HashSet::new();
    let mut count = 0;
    for page in catalog.pages() {
        assert!(pages.insert(page.id) && !page.name.is_empty());
        for group in &page.groups {
            assert!(groups.insert(group.id) && !group.name.is_empty());
            for row in &group.rows {
                assert!(rows.insert(row.id) && !row.name.is_empty());
                assert!(row.aliases.iter().all(|alias| !alias.is_empty()));
                assert!(row.help.is_none_or(|help| !help.is_empty()));
                assert_eq!(
                    row.reset.is_some(),
                    row.changed && row.unavailable.is_none()
                );
                let mut check = |action: &Option<Action>| {
                    if let Some(action) = action {
                        assert!(row.unavailable.is_none());
                        assert!(!action.accessible_name.is_empty());
                        assert_eq!(action.intent.row(), row.id);
                        assert!(catalog.resolve(&action.intent).is_some());
                        count += 1;
                    }
                };
                check(&row.reset);
                match &row.control {
                    Control::Choice(options) | Control::Menu(options) => {
                        let mut ids = HashSet::new();
                        assert_eq!(options.iter().filter(|o| o.selected).count(), 1);
                        for option in options {
                            assert!(ids.insert(option.id) && !option.label.is_empty());
                            assert_eq!(
                                option.select.is_some(),
                                !option.selected
                                    && row.unavailable.is_none()
                                    && option.unavailable.is_none()
                            );
                            check(&option.select);
                        }
                    }
                    Control::Switch { toggle, .. } => check(toggle),
                    Control::Stepper {
                        unit,
                        decrease,
                        increase,
                        ..
                    } => {
                        assert!(!unit.is_empty());
                        check(decrease);
                        check(increase);
                    }
                    Control::Description { text, action } => {
                        assert!(!text.is_empty());
                        check(action);
                    }
                }
            }
        }
    }
    assert_eq!(count, catalog.bindings.len());
}

#[test]
fn contrast_projects_settings_and_resolves_only_deliberate_changes() {
    let defaults = Settings::default();
    let catalog = Catalog::new(defaults, Access::Editable);
    check_catalog(&catalog);
    assert_eq!(catalog.pages().len(), 3);
    let row = contrast(&catalog);
    assert!(!row.changed);
    assert!(row.reset.is_none());
    let options = choices(row);
    assert_eq!(options.len(), 2);
    assert!(options[0].selected);
    let select = options[1].select.as_ref().expect("Always on");
    let changed = *catalog.resolve(&select.intent).expect("current choice");
    assert_eq!(changed.contrast, ContrastChoice::AlwaysOn);

    let next = Catalog::new(changed, Access::Editable);
    check_catalog(&next);
    let updated = contrast(&next);
    assert_eq!(row.id, updated.id);
    assert_ne!(row.preview, updated.preview);
    assert!(updated.changed && choices(updated)[1].selected);
    let reset = updated.reset.as_ref().expect("changed preference");
    assert!(reset.accessible_name.contains(options[0].label));
    assert_eq!(next.resolve(&reset.intent), Some(&defaults));
    let follow = choices(updated)[0].select.as_ref().expect("Follow system");
    assert_eq!(next.resolve(&follow.intent), Some(&defaults));
}

#[test]
fn rejects_foreign_forged_and_withdrawn_offers() {
    let settings = Settings {
        contrast: ContrastChoice::AlwaysOn,
        ..Settings::default()
    };
    let catalog = Catalog::new(settings, Access::Editable);
    let intent = &contrast(&catalog).reset.as_ref().expect("reset").intent;
    let other = Catalog::new(settings, Access::Editable);
    assert_eq!(other.resolve(intent), None);
    let mut forged = intent.clone();
    forged.row = RowId("another-row");
    assert_eq!(catalog.resolve(&forged), None);
    forged.row = intent.row();
    forged.token = Arc::new(());
    assert_eq!(catalog.resolve(&forged), None);

    for access in [Access::ReadOnly, Access::Unsupported] {
        let protected = Catalog::new(settings, access);
        check_catalog(&protected);
        let row = contrast(&protected);
        assert!(row.unavailable.is_some_and(|reason| !reason.is_empty()));
        assert!(row.changed && row.reset.is_none());
        assert!(choices(row).iter().all(|option| option.select.is_none()));
        assert_eq!(protected.resolve(intent), None);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Fixture {
    settings: Settings,
    wrap: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Apply(Fixture),
    Size(i32),
    Language(&'static str),
    ShowShortcuts,
}

fn sample(id: &'static str, name: &'static str, control: Control) -> Row {
    Row {
        id: RowId(id),
        name,
        aliases: &[],
        help: None,
        scope: Scope::Global,
        unavailable: None,
        changed: false,
        reset: None,
        preview: None,
        control,
    }
}

fn page(id: &'static str, name: &'static str, rows: Vec<Row>) -> Page {
    Page {
        icon: PageIcon::Settings,
        preview: None,
        id: PageId(id),
        name,
        groups: vec![Group {
            heading: None,
            description: None,
            id: GroupId(id),
            name,
            rows,
        }],
    }
}

fn fixture(state: Fixture) -> Catalog<Outcome> {
    // Keep this synthetic catalog limited to contrast and the fixture rows.
    let mut base = Catalog::new(state.settings, Access::Editable);
    base.pages.truncate(1);
    base.pages[0].groups[0]
        .rows
        .retain(|row| row.id == RowId("contrast"));
    base.bindings
        .retain(|(intent, _)| intent.row() == RowId("contrast"));
    let mut catalog = Catalog {
        reload: false,
        reset_all: None,
        pages: base.pages,
        bindings: base
            .bindings
            .into_iter()
            .map(|(intent, settings)| (intent, Outcome::Apply(Fixture { settings, ..state })))
            .collect(),
    };
    let wrap = |wrap| Outcome::Apply(Fixture { wrap, ..state });
    let mut row = sample(
        "wrap",
        "Wrap lines",
        Control::Switch {
            on: state.wrap,
            toggle: Some(catalog.bind(RowId("wrap"), "Wrap lines".into(), wrap(!state.wrap))),
        },
    );
    let default = Fixture::default().wrap;
    row.changed = state.wrap != default;
    row.reset = row
        .changed
        .then(|| catalog.bind(row.id, en::reset(row.name, "Off"), wrap(default)));
    row.preview = Some(Preview::Reading {
        description: if state.wrap { "Wrapped" } else { "Single line" },
    });
    catalog.pages.push(page("reading", "Reading", vec![row]));
    catalog
}

#[test]
fn individual_resets_preserve_siblings_and_expire_even_after_returning_to_the_same_state() {
    let initial = Fixture::default();
    let catalog = fixture(initial);
    check_catalog(&catalog);
    let first = &choices(contrast(&catalog))[1]
        .select
        .as_ref()
        .expect("choice")
        .intent;
    let Some(Outcome::Apply(one)) = catalog.resolve(first) else {
        panic!("contrast")
    };
    let next = fixture(*one);
    let reading = |catalog: &Catalog<Outcome>| catalog.pages()[1].groups[0].rows[0].clone();
    let Control::Switch {
        toggle: Some(toggle),
        ..
    } = reading(&next).control
    else {
        panic!("switch")
    };
    let Some(Outcome::Apply(two)) = next.resolve(&toggle.intent) else {
        panic!("wrap")
    };
    let both = fixture(*two);
    check_catalog(&both);
    assert_ne!(reading(&next).preview, reading(&both).preview);
    assert!(contrast(&both).changed && reading(&both).changed);
    let reset = &contrast(&both)
        .reset
        .as_ref()
        .expect("reset contrast")
        .intent;
    let Some(Outcome::Apply(remaining)) = both.resolve(reset) else {
        panic!("reset")
    };
    assert_eq!(
        *remaining,
        Fixture {
            wrap: true,
            ..initial
        }
    );
    let after = fixture(*remaining);
    assert!(after.resolve(reset).is_none());
    assert!(fixture(*two).resolve(reset).is_none());
    let reset_wrap = reading(&both).reset.expect("reset wrap");
    assert_eq!(
        both.resolve(&reset_wrap.intent),
        Some(&Outcome::Apply(*one))
    );
    assert!(next.resolve(&reset_wrap.intent).is_none());
}

#[test]
fn populated_pages_offer_standard_controls_through_the_same_route() {
    let catalog = populated();
    assert_eq!(catalog.pages().len(), 7);
    check_catalog(&catalog);
}

fn populated() -> Catalog<Outcome> {
    let mut catalog = fixture(Fixture::default());
    let size = sample(
        "size",
        "Size",
        Control::Stepper {
            value: 12,
            unit: "pt",
            decrease: Some(catalog.bind(RowId("size"), "Decrease size".into(), Outcome::Size(10))),
            increase: Some(catalog.bind(RowId("size"), "Increase size".into(), Outcome::Size(14))),
        },
    );
    catalog.pages[1].groups[0].rows.push(size);
    let language = sample(
        "language",
        "Language",
        Control::Menu(vec![
            Choice {
                unavailable: None,
                id: OptionId("en"),
                label: "English",
                selected: true,
                select: None,
            },
            Choice {
                unavailable: None,
                id: OptionId("da"),
                label: "Danish",
                selected: false,
                select: Some(catalog.bind(
                    RowId("language"),
                    "Danish".into(),
                    Outcome::Language("da"),
                )),
            },
        ]),
    );
    for (id, name, text) in [
        ("editing", "Editing", "Editing information"),
        ("documents", "Documents", "Document information"),
        ("privacy", "Recovery and privacy", "Recovery information"),
    ] {
        catalog.pages.push(page(
            id,
            name,
            vec![sample(
                id,
                name,
                Control::Description { text, action: None },
            )],
        ));
    }
    catalog
        .pages
        .push(page("keyboard", "Keyboard and language", vec![language]));
    let shortcuts = sample(
        "shortcuts",
        "Shortcuts",
        Control::Description {
            text: "View shortcuts",
            action: Some(catalog.bind(
                RowId("shortcuts"),
                "View shortcuts".into(),
                Outcome::ShowShortcuts,
            )),
        },
    );
    catalog
        .pages
        .push(page("elsewhere", "Elsewhere in Pell", vec![shortcuts]));
    catalog
}

fn offered<T>(panel: &Panel<T>, target: Target) -> Offer {
    panel.present().offer(target).expect("visible offer")
}

fn activate<T>(panel: &mut Panel<T>, target: Target) -> Effect<'_, T> {
    let offer = offered(panel, target);
    panel.dispatch(&offer, Event::Activate).expect("activation")
}

fn search<T>(panel: &mut Panel<T>, text: &str) {
    let input = offered(panel, Target::Search);
    assert!(matches!(
        panel.dispatch(&input, Event::Search(text.into())),
        Some(Effect::ScrollToTop)
    ));
}

fn key<T>(panel: &mut Panel<T>, event: Event) -> Effect<'_, T> {
    let focus = offered(panel, panel.present().focus);
    panel.dispatch(&focus, event).expect("keyboard event")
}

const CHANGED: Target = Target::Page(Destination::Changed);

#[test]
fn category_search_and_changed_retire_all_previous_offers() {
    let catalog = Catalog::new(Settings::default(), Access::Editable);
    let row = contrast(&catalog);
    let always = Target::Choice(row.id, choices(row)[1].id);
    let mut panel = Panel::new(catalog);
    let view = panel.present();
    assert_eq!(view.navigation.len(), 4);
    assert_eq!(view.navigation[3].changed, 0);
    let action = offered(&panel, always);
    let input = offered(&panel, Target::Search);
    let page = offered(&panel, CHANGED);
    search(&mut panel, "missing");
    assert_eq!(panel.present().empty, Some(en::NO_RESULTS));
    assert!(panel.present().offer(always).is_none());
    assert_eq!(panel.dispatch(&action, Event::Activate), None);
    activate(&mut panel, Target::Clear);
    assert_eq!(panel.dispatch(&input, Event::Search("old".into())), None);
    assert_eq!(panel.dispatch(&page, Event::Activate), None);
    assert_eq!(panel.dispatch(&action, Event::Activate), None);
    for term in [
        "APPEARANCE borders",
        "Always on",
        "accessibility",
        "contrast",
    ] {
        search(&mut panel, term);
        assert_eq!(panel.present().count, 1);
    }
    activate(&mut panel, CHANGED);
    let view = panel.present();
    assert_eq!(view.query, "");
    assert_eq!(view.empty, Some(en::DEFAULTS));
    assert!(view.offer(Target::ResetAll).is_none());
    assert!(view.offer(always).is_none());
}

#[test]
fn changed_resets_one_field_and_follows_the_next_surviving_control() {
    let both = Fixture {
        settings: Settings {
            contrast: ContrastChoice::AlwaysOn,
            ..Settings::default()
        },
        wrap: true,
    };
    let mut panel = Panel::new(fixture(both));
    assert!(panel.present().offer(Target::ResetAll).is_none());
    activate(&mut panel, CHANGED);
    let view = panel.present();
    assert_eq!(
        view.navigation
            .iter()
            .map(|n| n.changed)
            .collect::<Vec<_>>(),
        [1, 1, 2]
    );
    assert_eq!(view.sections.len(), 2);
    let all = offered(&panel, Target::ResetAll);
    assert_eq!(activate(&mut panel, Target::ResetAll), Effect::ResetAll);
    let reset = Target::Reset(RowId("contrast"));
    let remaining = Fixture {
        wrap: true,
        ..Fixture::default()
    };
    assert_eq!(
        activate(&mut panel, reset),
        Effect::Propose(&Outcome::Apply(remaining))
    );
    panel.replace(fixture(remaining));
    assert_eq!(panel.present().focus, Target::Control(RowId("wrap")));
    assert!(panel.present().offer(Target::ResetAll).is_none());
    activate(&mut panel, Target::Reset(RowId("wrap")));
    panel.replace(fixture(Fixture::default()));
    assert_eq!(panel.present().focus, CHANGED);
    assert_eq!(panel.present().count, 0);
    panel.replace(fixture(both));
    assert_eq!(panel.dispatch(&all, Event::Activate), None);
}

#[test]
fn replacing_access_withdraws_reset_and_restores_current_choice_after_change() {
    let settings = Settings {
        contrast: ContrastChoice::AlwaysOn,
        ..Settings::default()
    };
    let mut panel = Panel::new(Catalog::new(settings, Access::Editable));
    let reset = Target::Reset(RowId("contrast"));
    let old = offered(&panel, reset);
    panel.replace(Catalog::new(settings, Access::ReadOnly));
    assert!(panel.present().offer(reset).is_none());
    assert_eq!(panel.dispatch(&old, Event::Activate), None);
    panel.replace(Catalog::new(settings, Access::Editable));
    assert_eq!(panel.dispatch(&old, Event::Activate), None);
    assert_eq!(
        activate(&mut panel, reset),
        Effect::Propose(&Settings::default())
    );
    panel.replace(Catalog::new(Settings::default(), Access::Editable));
    assert_eq!(
        panel.present().focus,
        Target::Choice(RowId("contrast"), OptionId("follow-system"))
    );
}

#[test]
fn reset_focus_survives_temporary_withdrawal_until_navigation_or_row_removal() {
    let settings = Settings {
        contrast: ContrastChoice::AlwaysOn,
        ..Settings::default()
    };
    let id = RowId("contrast");
    let follow = Target::Choice(id, OptionId("follow-system"));
    for (on_changed, navigate, expected) in [
        (false, false, follow),
        (false, true, READING),
        (true, false, CHANGED),
    ] {
        let mut panel = Panel::new(Catalog::new(settings, Access::Editable));
        if on_changed {
            activate(&mut panel, CHANGED);
        }
        let reset = offered(&panel, Target::Reset(id));
        assert_eq!(
            panel.dispatch(&reset, Event::Activate),
            Some(Effect::Propose(&Settings::default()))
        );
        panel.replace_pending(Catalog::new(Settings::default(), Access::ReadOnly));
        assert!(panel.present().offer(follow).is_none());
        assert!(panel.present().offer(Target::Reset(id)).is_none());
        assert_eq!(panel.dispatch(&reset, Event::Activate), None);
        key(&mut panel, Event::Focus);
        if navigate {
            key(&mut panel, Event::Travel(Travel::Down));
        }
        panel.replace(Catalog::new(Settings::default(), Access::Editable));
        assert_eq!(panel.present().focus, expected);
        panel.replace(Catalog::new(settings, Access::Editable));
        assert_eq!(panel.dispatch(&reset, Event::Activate), None);
        if on_changed || navigate {
            assert_eq!(panel.present().focus, expected);
        }
    }
}

#[test]
fn keyboard_movement_never_commits_and_escape_peels_one_layer() {
    let mut panel = Panel::new(populated());
    assert_eq!(panel.present().navigation.len(), 8);
    search(&mut panel, "contrast");
    key(&mut panel, Event::Travel(Travel::Down));
    assert_eq!(
        key(&mut panel, Event::Travel(Travel::Right)),
        Effect::Refresh
    );
    assert!(matches!(
        key(&mut panel, Event::Activate),
        Effect::Propose(Outcome::Apply(_))
    ));
    assert_eq!(panel.present().query, "contrast");
    assert_eq!(key(&mut panel, Event::Escape), Effect::ScrollToTop);
    assert_eq!(key(&mut panel, Event::Escape), Effect::Close);
}

#[test]
fn narrow_selector_and_menu_expose_only_the_current_layer() {
    let mut panel = Panel::new(populated());
    search(&mut panel, "reading");
    assert_eq!(panel.present().count, 2);
    let initial = panel.present().selected;
    panel.set_narrow(true);
    assert_eq!(panel.present().query, "reading");
    assert!(panel.present().offer(CHANGED).is_none());
    activate(&mut panel, Target::Selector);
    assert!(panel.present().offer(Target::Search).is_none());
    key(&mut panel, Event::Travel(Travel::Down));
    assert_eq!(panel.present().selected, initial);
    key(&mut panel, Event::Activate);
    assert_eq!(
        panel.present().selected,
        Destination::Category(PageId("reading"))
    );
    assert_eq!(panel.present().query, "");
    search(&mut panel, "danish");
    let language = Target::Control(RowId("language"));
    let danish = Target::Choice(RowId("language"), OptionId("da"));
    assert!(panel.present().offer(danish).is_none());
    activate(&mut panel, language);
    let stale = offered(&panel, danish);
    key(&mut panel, Event::Escape);
    assert_eq!(panel.present().focus, language);
    activate(&mut panel, language);
    assert_eq!(panel.dispatch(&stale, Event::Activate), None);
    assert_eq!(
        activate(&mut panel, danish),
        Effect::Propose(&Outcome::Language("da"))
    );
}

fn check_names<T>(panel: &Panel<T>) {
    let view = panel.present();
    assert!(view.offer(view.focus).is_some());
    for target in view.offered_targets() {
        assert!(
            view.label(target)
                .is_some_and(|name| !name.trim().is_empty()),
            "missing accessible name for {target:?}"
        );
    }
}

#[test]
fn every_offered_control_has_a_localized_name_including_popup_items() {
    let mut panel = Panel::new(populated());
    let contrast = RowId("contrast");
    let selected = Target::Choice(contrast, OptionId("follow-system"));
    assert_eq!(
        panel.present().sections[0].groups[0].rows[0].help,
        Some(en::HELP)
    );
    assert_eq!(
        panel.present().label(selected),
        Some("Increased contrast, Follow system")
    );
    check_names(&panel);
    let pages: Vec<_> = panel
        .present()
        .navigation
        .iter()
        .map(|n| n.destination)
        .collect();
    for page in pages {
        activate(&mut panel, Target::Page(page));
        check_names(&panel);
    }
    search(&mut panel, "language");
    let language = Target::Control(RowId("language"));
    assert_eq!(panel.present().label(language), Some("Language, English"));
    check_names(&panel);
    activate(&mut panel, language);
    check_names(&panel);
    assert_eq!(
        panel.present().label(panel.present().focus),
        Some("Language, English")
    );
    key(&mut panel, Event::Escape);
    panel.set_narrow(true);
    check_names(&panel);
    activate(&mut panel, Target::Selector);
    check_names(&panel);

    let mut changed = Panel::new(fixture(Fixture {
        settings: Settings {
            contrast: ContrastChoice::AlwaysOn,
            ..Settings::default()
        },
        wrap: true,
    }));
    activate(&mut changed, CHANGED);
    check_names(&changed);
    assert_eq!(
        changed.present().label(Target::ResetAll),
        Some(en::RESET_ALL)
    );
}

const SIZE: RowId = RowId("size");
const READING: Target = Target::Page(Destination::Category(PageId("reading")));

fn with_stepper(state: Fixture, value: i32, enabled: bool) -> Catalog<Outcome> {
    stepper_catalog(state, value, enabled, 12)
}

fn stepper_catalog(state: Fixture, value: i32, enabled: bool, default: i32) -> Catalog<Outcome> {
    let mut catalog = fixture(state);
    let mut size = sample(
        "size",
        "Size",
        Control::Stepper {
            value,
            unit: "pt",
            decrease: (enabled && value > 10)
                .then(|| catalog.bind(SIZE, "Decrease size".into(), Outcome::Size(value - 2))),
            increase: (enabled && value < 14)
                .then(|| catalog.bind(SIZE, "Increase size".into(), Outcome::Size(value + 2))),
        },
    );
    size.changed = value != default;
    size.reset = size.changed.then(|| {
        catalog.bind(
            SIZE,
            en::reset(size.name, &format!("{default} pt")),
            Outcome::Size(default),
        )
    });
    catalog.pages[1].groups[0].rows.insert(0, size);
    check_catalog(&catalog);
    catalog
}

#[test]
fn repeated_stepper_activation_preserves_direction_until_the_limit() {
    for (start, direction, end) in [
        (10, Target::Increase(SIZE), 14),
        (14, Target::Decrease(SIZE), 10),
    ] {
        let catalog = |value| with_stepper(Fixture::default(), value, true);
        let mut panel = Panel::new(catalog(start));
        activate(&mut panel, READING);
        assert_eq!(
            activate(&mut panel, direction),
            Effect::Propose(&Outcome::Size(12))
        );
        panel.replace(catalog(12));
        assert_eq!(panel.present().focus, direction);
        assert_eq!(
            key(&mut panel, Event::Activate),
            Effect::Propose(&Outcome::Size(end))
        );
        panel.replace(catalog(end));
        assert!(panel.present().offer(direction).is_none());
        assert_eq!(panel.present().focus, READING);
        assert_eq!(key(&mut panel, Event::Activate), Effect::ScrollToTop);
    }
}

#[test]
fn withdrawn_step_never_repeats_into_reset_or_a_neighbor() {
    let state = Fixture {
        wrap: true,
        ..Fixture::default()
    };
    for (direction, start, end) in [
        (Target::Increase(SIZE), 10, 14),
        (Target::Decrease(SIZE), 14, 10),
    ] {
        for (page, from, to, replacement, can_reset) in [
            // Only the opposite direction and Reset remain.
            (READING, 12, end, with_stepper(state, end, true), true),
            // Both directions are withdrawn, with or without Reset.
            (READING, 12, end, with_stepper(state, end, false), true),
            (READING, start, 12, with_stepper(state, 12, false), false),
            // The row leaves the catalog or disappears from Changed.
            (READING, 12, end, fixture(state), false),
            (CHANGED, start, 12, with_stepper(state, 12, true), false),
        ] {
            let mut panel = Panel::new(with_stepper(state, from, true));
            activate(&mut panel, page);
            let step = offered(&panel, direction);
            assert_eq!(
                panel.dispatch(&step, Event::Activate),
                Some(Effect::Propose(&Outcome::Size(to)))
            );
            panel.replace(replacement);
            assert!(panel.present().offer(direction).is_none());
            assert_eq!(panel.dispatch(&step, Event::Activate), None);
            assert_eq!(panel.present().focus, page);
            assert_eq!(key(&mut panel, Event::Activate), Effect::ScrollToTop);
            let reset = Target::Reset(SIZE);
            assert_eq!(panel.present().offer(reset).is_some(), can_reset);
            if can_reset {
                assert_eq!(
                    activate(&mut panel, reset),
                    Effect::Propose(&Outcome::Size(12))
                );
            }
        }
    }
}

#[test]
fn pending_withdrawal_of_a_step_does_not_restore_it_on_completion() {
    for (direction, end) in [(Target::Increase(SIZE), 14), (Target::Decrease(SIZE), 10)] {
        let catalog = |value| with_stepper(Fixture::default(), value, true);
        let mut panel = Panel::new(catalog(12));
        activate(&mut panel, READING);
        activate(&mut panel, direction);
        panel.replace_pending(read_only(catalog(end)));
        assert_eq!(panel.present().focus, READING);
        panel.replace(catalog(end));
        assert_eq!(key(&mut panel, Event::Activate), Effect::ScrollToTop);
    }
}

#[test]
fn reset_to_either_limit_follows_the_surviving_stepper_direction() {
    for (default, expected) in [(10, Target::Increase(SIZE)), (14, Target::Decrease(SIZE))] {
        let catalog = |value| stepper_catalog(Fixture::default(), value, true, default);
        let mut panel = Panel::new(catalog(12));
        activate(&mut panel, READING);
        let reset = offered(&panel, Target::Reset(SIZE));
        assert_eq!(
            panel.dispatch(&reset, Event::Activate),
            Some(Effect::Propose(&Outcome::Size(default)))
        );
        panel.replace(catalog(default));
        assert_eq!(panel.present().focus, expected);
        assert!(panel.present().offer(Target::Reset(SIZE)).is_none());
        assert_eq!(panel.dispatch(&reset, Event::Activate), None);
        assert_eq!(
            key(&mut panel, Event::Activate),
            Effect::Propose(&Outcome::Size(12))
        );
        panel.replace(catalog(12));
        assert_eq!(panel.present().focus, expected);
        assert_eq!(panel.dispatch(&reset, Event::Activate), None);
    }
}

#[test]
fn navigating_before_reset_refresh_keeps_the_new_focus() {
    let mut panel = Panel::new(with_stepper(Fixture::default(), 14, false));
    activate(&mut panel, READING);
    let stale = offered(&panel, Target::Reset(SIZE));
    activate(&mut panel, Target::Reset(SIZE));
    key(&mut panel, Event::Travel(Travel::Next));
    let wrap = Target::Control(RowId("wrap"));
    assert_eq!(panel.present().focus, wrap);
    assert_eq!(panel.dispatch(&stale, Event::Activate), None);
    panel.replace(with_stepper(Fixture::default(), 12, true));
    assert_eq!(panel.present().focus, wrap);
}

#[test]
fn changed_follows_the_next_row_after_a_nonprimary_choice_removes_the_first() {
    let mut state = Fixture {
        settings: Settings {
            contrast: ContrastChoice::AlwaysOn,
            ..Settings::default()
        },
        wrap: true,
    };
    let mut panel = Panel::new(with_stepper(state, 14, true));
    activate(&mut panel, CHANGED);
    assert_eq!(panel.present().count, 3);
    let follow = Target::Choice(RowId("contrast"), OptionId("follow-system"));
    state.settings = Settings::default();
    assert_eq!(
        activate(&mut panel, follow),
        Effect::Propose(&Outcome::Apply(state))
    );
    panel.replace(with_stepper(state, 14, true));
    assert_eq!(panel.present().count, 2);
    assert_eq!(panel.present().focus, Target::Decrease(SIZE));
}

#[test]
fn reset_only_stepper_returns_to_its_own_control_when_available() {
    let mut panel = Panel::new(with_stepper(Fixture::default(), 14, false));
    activate(&mut panel, READING);
    activate(&mut panel, Target::Reset(SIZE));
    panel.replace(with_stepper(Fixture::default(), 12, true));
    assert_eq!(panel.present().focus, Target::Decrease(SIZE));
}

#[test]
fn changed_retains_reset_only_row_position_then_falls_back_to_the_page() {
    let contrast = Settings {
        contrast: ContrastChoice::AlwaysOn,
        ..Settings::default()
    };
    let choice = Target::Choice(RowId("contrast"), OptionId("always-on"));
    let wrap = Target::Control(RowId("wrap"));
    for (settings, wrapped, expected) in [
        (contrast, true, wrap),
        (contrast, false, choice),
        (Settings::default(), true, wrap),
        (Settings::default(), false, CHANGED),
    ] {
        let state = Fixture {
            settings,
            wrap: wrapped,
        };
        let catalog = |value, enabled| {
            let mut catalog = with_stepper(state, value, enabled);
            // Put Wrap immediately after Size, with Contrast further away.
            catalog.pages.swap(0, 1);
            catalog
        };
        let mut panel = Panel::new(catalog(14, false));
        activate(&mut panel, CHANGED);
        assert_eq!(
            activate(&mut panel, Target::Reset(SIZE)),
            Effect::Propose(&Outcome::Size(12))
        );
        assert_eq!(panel.present().focus, Target::Reset(SIZE));
        panel.replace(catalog(12, true));
        assert_eq!(panel.present().focus, expected);
        assert!(panel.present().offer(expected).is_some());
        assert_eq!(panel.present().count == 0, expected == CHANGED);
    }
}

#[test]
fn refreshing_an_open_narrow_selector_returns_focus_to_its_owner() {
    let mut panel = Panel::new(populated());
    panel.set_narrow(true);
    activate(&mut panel, Target::Selector);
    key(&mut panel, Event::Travel(Travel::Down));
    let highlighted = offered(&panel, panel.present().focus);
    panel.replace(populated());
    assert_eq!(panel.present().popup, None);
    assert_eq!(panel.present().focus, Target::Selector);
    assert_eq!(panel.dispatch(&highlighted, Event::Activate), None);
    key(&mut panel, Event::Activate);
    assert_eq!(panel.present().popup, Some(Target::Selector));
}

fn read_only(mut catalog: Catalog<Outcome>) -> Catalog<Outcome> {
    catalog.bindings.clear();
    for row in catalog
        .pages
        .iter_mut()
        .flat_map(|p| &mut p.groups)
        .flat_map(|g| &mut g.rows)
    {
        row.unavailable = Some(en::READ_ONLY);
        row.reset = None;
        match &mut row.control {
            Control::Choice(options) => {
                for option in options {
                    option.select = None;
                }
            }
            Control::Switch { toggle, .. } => *toggle = None,
            Control::Stepper {
                decrease, increase, ..
            } => {
                *decrease = None;
                *increase = None;
            }
            _ => panic!("unexpected fixture control"),
        }
    }
    check_catalog(&catalog);
    catalog
}

#[test]
fn changed_restores_the_original_position_after_pending_frames() {
    let contrast = RowId("contrast");
    let wrap = RowId("wrap");
    let always = Target::Choice(contrast, OptionId("always-on"));
    let follow = Target::Choice(contrast, OptionId("follow-system"));
    let size = Target::Decrease(SIZE);
    let toggle = Target::Control(wrap);
    // Changed order is Contrast, Size, Wrap. The last row falls back to Size.
    for (id, action, restored, neighbor) in [
        (contrast, Target::Reset(contrast), always, size),
        (contrast, follow, always, size),
        (SIZE, Target::Reset(SIZE), size, toggle),
        (wrap, Target::Reset(wrap), toggle, size),
        (wrap, toggle, toggle, size),
    ] {
        let catalog = |applied: bool| {
            let removed = applied.then_some(id);
            let state = Fixture {
                settings: Settings {
                    contrast: if removed == Some(contrast) {
                        ContrastChoice::FollowSystem
                    } else {
                        ContrastChoice::AlwaysOn
                    },
                    ..Settings::default()
                },
                wrap: removed != Some(wrap),
            };
            with_stepper(state, if removed == Some(SIZE) { 12 } else { 14 }, true)
        };
        for early in [false, true] {
            for success in [false, true] {
                let mut panel = Panel::new(catalog(false));
                activate(&mut panel, CHANGED);
                let old = offered(&panel, action);
                assert!(matches!(
                    panel.dispatch(&old, Event::Activate),
                    Some(Effect::Propose(_))
                ));
                for applied in [false, early, early] {
                    panel.replace_pending(read_only(catalog(applied)));
                    assert_eq!(panel.present().focus, CHANGED);
                    assert_eq!(panel.dispatch(&old, Event::Activate), None);
                    key(&mut panel, Event::Focus);
                }
                if early && id == SIZE {
                    // The pending catalog can omit the entire stepper.
                    panel.replace_pending(read_only(fixture(Fixture {
                        settings: Settings {
                            contrast: ContrastChoice::AlwaysOn,
                            ..Settings::default()
                        },
                        wrap: true,
                    })));
                }
                panel.replace(catalog(success));
                assert_eq!(
                    panel.present().focus,
                    if success { neighbor } else { restored }
                );
                assert_eq!(panel.dispatch(&old, Event::Activate), None);
            }
        }
    }
}

#[test]
fn pending_focus_depends_on_publication_status_even_with_unrelated_available_rows() {
    let state = Fixture {
        settings: Settings {
            contrast: ContrastChoice::AlwaysOn,
            ..Settings::default()
        },
        wrap: true,
    };
    let mixed = || {
        let mut catalog = read_only(fixture(state));
        let action = catalog.bind(
            RowId("shortcuts"),
            "View shortcuts".into(),
            Outcome::ShowShortcuts,
        );
        catalog.pages.push(page(
            "keyboard",
            "Keyboard",
            vec![sample(
                "shortcuts",
                "Shortcuts",
                Control::Description {
                    text: "View shortcuts",
                    action: Some(action),
                },
            )],
        ));
        check_catalog(&catalog);
        catalog
    };
    let empty = || Catalog {
        reload: false,
        reset_all: None,
        pages: Vec::new(),
        bindings: Vec::new(),
    };
    for interim in [mixed(), empty()] {
        let mut panel = Panel::new(with_stepper(state, 14, true));
        activate(&mut panel, CHANGED);
        let reset = offered(&panel, Target::Reset(SIZE));
        assert_eq!(
            panel.dispatch(&reset, Event::Activate),
            Some(Effect::Propose(&Outcome::Size(12)))
        );
        panel.replace_pending(interim);
        assert_eq!(panel.present().focus, CHANGED);
        let stale_page = offered(&panel, CHANGED);
        panel.replace(fixture(state));
        assert_eq!(panel.present().focus, Target::Control(RowId("wrap")));
        assert_eq!(panel.dispatch(&stale_page, Event::Activate), None);
        assert_eq!(panel.dispatch(&reset, Event::Activate), None);
    }

    for terminal in [mixed(), empty(), read_only(with_stepper(state, 14, true))] {
        let mut panel = Panel::new(with_stepper(state, 14, true));
        activate(&mut panel, CHANGED);
        activate(&mut panel, Target::Reset(SIZE));
        panel.replace_pending(mixed());
        let stale = offered(&panel, CHANGED);
        panel.replace(terminal);
        assert_eq!(panel.dispatch(&stale, Event::Activate), None);
        assert_eq!(panel.present().focus, CHANGED);
        panel.replace(with_stepper(state, 14, true));
        assert_eq!(panel.present().focus, CHANGED);
    }
}

#[test]
fn changed_pending_focus_yields_to_navigation_and_clears_after_empty_completion() {
    let state = Fixture {
        wrap: true,
        ..Fixture::default()
    };
    for navigate in [true, false] {
        let mut panel = Panel::new(fixture(state));
        activate(&mut panel, CHANGED);
        activate(&mut panel, Target::Control(RowId("wrap")));
        panel.replace_pending(read_only(fixture(state)));
        if navigate {
            activate(&mut panel, READING);
        }
        panel.replace_pending(read_only(fixture(Fixture::default())));
        panel.replace(fixture(Fixture::default()));
        panel.replace(fixture(state));
        assert_eq!(
            panel.present().focus,
            if navigate { READING } else { CHANGED }
        );
    }
}

#[test]
fn changed_menu_focus_follows_original_neighbors_across_removal_and_withdrawal() {
    const IDS: [&str; 4] = ["a", "b", "c", "d"];
    const DEFAULT: OptionId = OptionId("default");
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum State {
        Available,
        Withdrawn,
        Removed,
    }
    use State::*;

    fn menus(states: [State; 4]) -> Catalog<RowId> {
        let mut catalog = Catalog {
            reload: false,
            reset_all: None,
            pages: vec![],
            bindings: vec![],
        };
        let mut rows = Vec::new();
        for (name, state) in IDS.into_iter().zip(states) {
            if state == Removed {
                continue;
            }
            let id = RowId(name);
            let mut row = sample(
                name,
                name,
                Control::Menu(vec![
                    Choice {
                        unavailable: None,
                        id: DEFAULT,
                        label: "Default",
                        selected: false,
                        select: (state == Available)
                            .then(|| catalog.bind(id, en::select(name, "Default"), id)),
                    },
                    Choice {
                        unavailable: None,
                        id: OptionId("custom"),
                        label: "Custom",
                        selected: true,
                        select: None,
                    },
                ]),
            );
            row.changed = true;
            row.unavailable = (state == Withdrawn).then_some(en::READ_ONLY);
            row.reset =
                (state == Available).then(|| catalog.bind(id, en::reset(name, "Default"), id));
            rows.push(row);
        }
        catalog.pages.push(page("menus", "Menus", rows));
        catalog
    }

    // Each entry lists the expected priority for one original position.
    let priority = [[0, 1, 2, 3], [1, 2, 3, 0], [2, 3, 1, 0], [3, 2, 1, 0]];
    for (index, order) in priority.into_iter().enumerate() {
        let id = RowId(IDS[index]);
        for code in 0usize..81 {
            let states = std::array::from_fn(|i| {
                [Available, Withdrawn, Removed][code / 3usize.pow(i as u32) % 3]
            });
            let expected = order
                .into_iter()
                .find(|&i| states[i] == Available)
                .map_or(CHANGED, |i| Target::Control(RowId(IDS[i])));
            for (open, apply) in [(true, false), (true, true), (false, true)] {
                for pending in [false, true] {
                    let mut panel = Panel::new(menus([Available; 4]));
                    activate(&mut panel, CHANGED);
                    let target = if open {
                        activate(&mut panel, Target::Control(id));
                        Target::Choice(id, DEFAULT)
                    } else {
                        Target::Reset(id)
                    };
                    let old = offered(&panel, target);
                    if apply {
                        assert_eq!(
                            panel.dispatch(&old, Event::Activate),
                            Some(Effect::Propose(&id))
                        );
                    }
                    if pending {
                        panel.replace_pending(menus([Withdrawn; 4]));
                        let mut partial = [Withdrawn; 4];
                        partial[index] = Removed;
                        panel.replace_pending(menus(partial));
                    }
                    panel.replace(menus(states));
                    assert_eq!(
                        panel.present().focus,
                        expected,
                        "{index} {states:?} {open} {apply} {pending}"
                    );
                    assert_eq!(panel.dispatch(&old, Event::Activate), None);
                }
            }
        }
    }
}

#[test]
fn reset_returns_to_appearance_after_empty_pending_catalogs() {
    let settings = Settings {
        contrast: ContrastChoice::AlwaysOn,
        ..Settings::default()
    };
    let mut panel = Panel::new(Catalog::new(settings, Access::Editable));
    let appearance = panel.present().selected;
    activate(&mut panel, Target::Reset(RowId("contrast")));
    for _ in 0..2 {
        panel.replace_pending(Catalog {
            reload: false,
            reset_all: None,
            pages: vec![],
            bindings: vec![],
        });
        assert_eq!(panel.present().selected, Destination::Changed);
        assert_eq!(panel.present().focus, CHANGED);
        key(&mut panel, Event::Focus);
    }
    let fallback = offered(&panel, CHANGED);
    panel.replace(Catalog::new(Settings::default(), Access::Editable));
    assert_eq!(panel.present().selected, appearance);
    assert_eq!(
        panel.present().focus,
        Target::Choice(RowId("contrast"), OptionId("follow-system"))
    );
    assert_eq!(panel.dispatch(&fallback, Event::Activate), None);
}

fn only_page(mut catalog: Catalog<Outcome>, id: PageId) -> Catalog<Outcome> {
    catalog.pages.retain(|p| p.id == id);
    assert_eq!(catalog.pages.len(), 1);
    let rows: HashSet<_> = catalog.pages[0]
        .groups
        .iter()
        .flat_map(|group| &group.rows)
        .map(|row| row.id)
        .collect();
    catalog
        .bindings
        .retain(|(intent, _)| rows.contains(&intent.row()));
    check_catalog(&catalog);
    catalog
}

#[test]
fn only_page_keeps_actions_in_every_group_and_row() {
    let mut catalog = populated();
    let reading = catalog.pages.remove(1);
    catalog.pages[0].groups.extend(reading.groups);
    let mut panel = Panel::new(only_page(catalog, PageId("appearance")));
    assert_eq!(
        activate(&mut panel, Target::Increase(SIZE)),
        Effect::Propose(&Outcome::Size(14))
    );
}

#[test]
fn pending_page_restoration_ends_on_navigation_or_terminal_deletion() {
    let appearance = PageId("appearance");
    let reading = PageId("reading");
    for (navigate, deleted) in [(false, false), (true, false), (false, true)] {
        let mut panel = Panel::new(fixture(Fixture {
            wrap: true,
            ..Fixture::default()
        }));
        activate(&mut panel, READING);
        activate(&mut panel, Target::Reset(RowId("wrap")));
        panel.replace_pending(only_page(fixture(Fixture::default()), appearance));
        assert_eq!(panel.present().selected, Destination::Category(appearance));
        if navigate {
            activate(&mut panel, CHANGED);
        }
        panel.replace_pending(Catalog {
            reload: false,
            reset_all: None,
            pages: vec![],
            bindings: vec![],
        });
        panel.replace_pending(only_page(fixture(Fixture::default()), appearance));
        if deleted {
            panel.replace(only_page(fixture(Fixture::default()), appearance));
        }
        panel.replace(fixture(Fixture::default()));
        let view = panel.present();
        if navigate {
            assert_eq!(view.selected, Destination::Changed);
            assert_eq!(view.focus, CHANGED);
        } else if deleted {
            assert_eq!(view.selected, Destination::Category(appearance));
            assert_eq!(view.focus, Target::Page(view.selected));
        } else {
            assert_eq!(view.selected, Destination::Category(reading));
            assert_eq!(view.focus, Target::Control(RowId("wrap")));
        }
    }
}

#[test]
fn widening_keeps_the_highlight_without_activating_or_reusing_the_menu_offer() {
    for deleted in [false, true] {
        let mut panel = Panel::new(fixture(Fixture::default()));
        let appearance = panel.present().selected;
        panel.set_narrow(true);
        activate(&mut panel, Target::Selector);
        key(&mut panel, Event::Travel(Travel::Down));
        let menu = offered(&panel, READING);
        panel.set_narrow(false);
        assert_eq!(panel.present().popup, None);
        assert_eq!(panel.present().focus, READING);
        assert_eq!(panel.present().selected, appearance);
        assert_eq!(panel.dispatch(&menu, Event::Activate), None);
        if deleted {
            let sidebar = offered(&panel, READING);
            panel.replace(only_page(fixture(Fixture::default()), PageId("appearance")));
            assert_eq!(panel.dispatch(&sidebar, Event::Activate), None);
            assert_eq!(panel.present().focus, Target::Page(appearance));
        }
        key(&mut panel, Event::Activate);
        assert_eq!(
            panel.present().selected,
            if deleted {
                appearance
            } else {
                Destination::Category(PageId("reading"))
            }
        );
    }
}

#[test]
fn visibility_controls_changes_search_and_confirmation_without_losing_hidden_values() {
    let settings = Settings {
        theme: ThemeChoice::Dark,
        accent: AccentChoice::Fern,
        transparency: TransparencyChoice::AlwaysSolid,
        folders_first: true,
        ..Settings::default()
    };
    for visible in [false, true] {
        let catalog = Catalog::project(settings, Access::Editable, false, visible);
        check_catalog(&catalog);
        let mut panel = Panel::new(catalog);
        assert_eq!(panel.present().count, if visible { 4 } else { 3 });
        assert!(panel.reset_proposal().is_none());
        search(&mut panel, "transparency");
        assert_eq!(panel.present().count, usize::from(visible));
        activate(&mut panel, CHANGED);
        assert_eq!(panel.present().count, if visible { 4 } else { 3 });
        assert_eq!(activate(&mut panel, Target::ResetAll), Effect::ResetAll);
        assert_eq!(
            panel.reset_proposal(),
            Some(Settings {
                transparency: if visible {
                    TransparencyChoice::FollowSystem
                } else {
                    settings.transparency
                },
                ..Settings::default()
            })
        );
        assert_eq!(
            activate(&mut panel, Target::Reset(RowId("theme"))),
            Effect::Propose(&Settings {
                theme: ThemeChoice::FollowSystem,
                ..settings
            })
        );
        let protected = Catalog::project(settings, Access::ReadOnly, false, visible);
        assert!(protected.bindings.is_empty());
        panel.replace(protected);
        assert!(panel.reset_proposal().is_none());
        assert!(panel.present().offer(Target::ResetAll).is_none());
    }
}

#[test]
fn contrast_holds_reduced_without_changing_the_preference() {
    let settings = Settings::default();
    let mut panel = Panel::new(Catalog::project(settings, Access::Editable, true, true));
    {
        let view = panel.present();
        let row = view.sections[0].groups[0].rows[3];
        assert!(!row.changed);
        assert!(choices(row)[1].selected);
        assert_eq!(choices(row)[1].label, "Reduced");
        assert!(choices(row).iter().all(|c| c.select.is_none()));
        assert_eq!(view.navigation[0].changed, 0);
    }
    assert_eq!(
        activate(&mut panel, Target::Choice(RowId("theme"), OptionId("dark"))),
        Effect::Propose(&Settings {
            theme: ThemeChoice::Dark,
            ..settings
        })
    );
    panel.replace(Catalog::project(settings, Access::Editable, false, true));
    let view = panel.present();
    let options = choices(view.sections[0].groups[0].rows[3]);
    assert!(options[0].selected && options[1].select.is_some());
}

#[test]
fn one_measured_overflow_folds_the_whole_page_and_resize_retires_offers() {
    let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
    let theme = Target::Control(RowId("theme"));
    let selected = Target::Choice(RowId("theme"), OptionId("follow-system"));
    panel.set_layout(true, false);
    let stale = offered(&panel, selected);
    let folded = panel.present().needs_fold(|row| row.name != en::CONTRAST);
    assert!(folded);
    panel.set_layout(false, folded);
    assert!(panel.dispatch(&stale, Event::Activate).is_none());
    let view = panel.present();
    assert!(
        view.sections[0].groups[0]
            .rows
            .iter()
            .all(|r| view.is_menu(r))
    );
    assert!(!view.narrow && view.offer(selected).is_none());
    activate(&mut panel, theme);
    let old = offered(&panel, selected);
    panel.resized();
    assert!(panel.dispatch(&old, Event::Activate).is_none());
    key(&mut panel, Event::Travel(Travel::Down));
    assert_eq!(
        key(&mut panel, Event::Travel(Travel::Next)),
        Effect::Refresh
    );
    assert_eq!(panel.present().popup, None);
    assert_eq!(panel.present().focus, Target::Control(RowId("accent")));
    key(&mut panel, Event::Travel(Travel::Next));
    assert_eq!(panel.present().focus, Target::Control(RowId("contrast")));
    panel.set_layout(true, false);
    check_names(&panel);
    activate(&mut panel, Target::Selector);
    key(&mut panel, Event::Travel(Travel::Down));
    assert_eq!(
        key(&mut panel, Event::Travel(Travel::Previous)),
        Effect::Refresh
    );
    assert_eq!(panel.present().focus, Target::Search);
    assert_eq!(
        panel.present().selected,
        Destination::Category(PageId("appearance"))
    );
}

#[test]
fn counts_always_use_a_menu_and_folders_toggle_is_independent() {
    let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
    activate(&mut panel, READING);
    let view = panel.present();
    let rows = &view.sections[0].groups[0].rows;
    assert!(choices(rows[0])[1].selected);
    let Control::Menu(items) = &rows[1].control else {
        panic!("counts menu")
    };
    assert_eq!(
        items.iter().map(|o| o.label).collect::<Vec<_>>(),
        ["Words and characters", "Words", "Hidden"]
    );
    activate(&mut panel, Target::Control(RowId("status_counts")));
    let next = Settings {
        status_counts: StatusCounts::Hidden,
        ..Settings::default()
    };
    assert_eq!(
        activate(
            &mut panel,
            Target::Choice(RowId("status_counts"), OptionId("hidden"))
        ),
        Effect::Propose(&next)
    );
    panel.replace(Catalog::new(next, Access::Editable));
    activate(
        &mut panel,
        Target::Page(Destination::Category(PageId("files"))),
    );
    assert_eq!(
        activate(&mut panel, Target::Control(RowId("folders_first"))),
        Effect::Propose(&Settings {
            folders_first: true,
            ..next
        })
    );
}

#[test]
fn reset_all_can_clear_visible_overrides_while_contrast_holds_transparency() {
    let settings = Settings {
        contrast: ContrastChoice::AlwaysOn,
        transparency: TransparencyChoice::AlwaysSolid,
        ..Settings::default()
    };
    let mut panel = Panel::new(Catalog::project(settings, Access::Editable, false, true));
    activate(&mut panel, CHANGED);
    assert_eq!(panel.present().count, 2);
    assert_eq!(activate(&mut panel, Target::ResetAll), Effect::ResetAll);
    assert_eq!(panel.reset_proposal(), Some(Settings::default()));
    panel.replace(Catalog::project(settings, Access::ReadOnly, false, true));
    assert_eq!(panel.reset_proposal(), None);
}

#[test]
fn publication_conflicts_request_a_reread_and_preview_matches_sample() {
    use storage::{ChangeError, failure_label};
    assert_eq!(failure_label(&ChangeError::Stale), en::STALE);
    assert_eq!(failure_label(&ChangeError::Busy), en::BUSY);
    assert_eq!(
        failure_label(&ChangeError::Refused(storage::RewriteRefusal::Comments)),
        en::READ_ONLY
    );
    assert_eq!(en::PREVIEW_TEXT.split_whitespace().count(), 6);
    assert_eq!(en::PREVIEW_TEXT.chars().count(), 28);
}

mod contract;
