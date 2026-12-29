//! The checked fixture runs through the real panel projection and the real
//! control composition. Only the owner's callbacks are replaced, so this
//! covers faces and targets, not mounted layout or native events.
use super::{scene::Block, *};
use gpui::accesskit::{Action, Node};
use pell_views::preferences::{LineSpacing, ProfileIssue, StatusCounts, ThemeChoice, fixture};
use std::time::Duration;

#[derive(Default)]
struct Recorder {
    faces: RefCell<Vec<(Target, Node)>>,
    texts: RefCell<Vec<Node>>,
}

fn written(face: &Stateful<Div>) -> Node {
    let mut node = Node::new(face.a11y_role().unwrap_or(Role::Unknown));
    face.write_a11y_info(&mut node);
    node
}

impl Ports for Recorder {
    fn mount(&self, target: Target, face: Stateful<Div>) -> Stateful<Div> {
        self.faces.borrow_mut().push((target, written(&face)));
        face
    }
    fn explain(&self, _: RowId, icon: Stateful<Div>) -> Stateful<Div> {
        icon
    }
    fn text(&self, face: Stateful<Div>) -> Stateful<Div> {
        self.texts.borrow_mut().push(written(&face));
        face
    }
}

fn style(touch: bool) -> Appearance {
    Appearance {
        palette: Palette::new(Default::default()),
        caption: 0.,
        increased_contrast: false,
        reduced_motion: false,
        reduced_transparency: false,
        touch,
    }
}

fn compose(panel: &Panel, touch: bool) -> Vec<(Target, Node)> {
    record(panel, touch).faces.into_inner()
}

/// Compose the whole body except its example, and the open list, as the panel
/// does.
fn record(panel: &Panel, touch: bool) -> Recorder {
    let view = panel.present();
    let fit = Layout::fit(if view.narrow { 430. } else { 820. }, 660.);
    let widths = layout::Widths::measure(visible_rows(&view), |label| label.len() as f32 * 7.);
    let mut motion = motion::rows::Rows::default();
    motion.advance(&view, &widths, &motion::Clock::new(Instant::now(), false));
    let ports = Recorder::default();
    let scene = Scene {
        view: &view,
        fit,
        style: style(touch),
        values: Settings::default(),
        cue: true,
        hint: None,
        widths: &widths,
        motion: &motion,
        grouped: 0.,
        anchors: &Default::default(),
        ports: &ports,
    };
    for block in scene::blocks(&view, fit) {
        scene.block(block, |_, _| div().into_any_element());
    }
    for entry in menu::entries(&view) {
        scene.entry(&entry);
    }
    ports
}

/// Every target that visible rows and the open list could offer. The header,
/// rail, search and recovery controls are painted elsewhere.
fn candidates(view: &Presentation<'_>) -> Vec<Target> {
    let mut targets = Vec::new();
    for row in visible_rows(view) {
        let id = row.id;
        targets.extend([
            Target::Reset(id),
            Target::Control(id),
            Target::Decrease(id),
            Target::Increase(id),
        ]);
        if let Control::Choice(options) | Control::Menu(options) = &row.control {
            targets.extend(options.iter().map(|o| Target::Choice(id, o.id)));
        }
    }
    if view.popup == Some(Target::Selector) {
        targets.extend(view.navigation.iter().map(|n| Target::Page(n.destination)));
    }
    targets
}

fn check(panel: &Panel) {
    for touch in [false, true] {
        let view = panel.present();
        let faces = compose(panel, touch);
        for target in candidates(&view) {
            let mounted: Vec<_> = faces.iter().filter(|(t, _)| *t == target).collect();
            if view.offer(target).is_some() {
                let [(_, node)] = mounted[..] else {
                    panic!("{target:?} has {} faces", mounted.len())
                };
                assert_eq!(node.label(), view.label(target), "{target:?}");
                assert_ne!(node.role(), Role::Unknown);
            }
            // The owner alone adds input, and only to a current offer.
            for (_, node) in mounted {
                for action in [Action::Click, Action::Focus] {
                    assert!(!node.supports_action(action));
                }
            }
        }
    }
}

fn act(panel: &mut Panel, target: Target, input: Input) {
    let offer = panel.present().offer(target).expect("offered");
    assert!(panel.dispatch(&offer, input).is_some());
}

#[test]
fn each_offered_row_and_list_option_has_one_face() {
    for line_spacing in [
        LineSpacing::Compact,
        LineSpacing::Standard,
        LineSpacing::Relaxed,
    ] {
        for (narrow, folded) in [(false, false), (false, true), (true, true)] {
            let values = Settings {
                line_spacing,
                theme: ThemeChoice::Dark,
                status_counts: StatusCounts::Hidden,
                folders_first: true,
                ..Settings::default()
            };
            let mut panel = Panel::new(fixture::catalog_for(values));
            panel.set_layout(narrow, folded);
            let pages: Vec<_> = panel
                .present()
                .navigation
                .iter()
                .map(|n| n.destination)
                .collect();
            for page in pages {
                if narrow {
                    act(&mut panel, Target::Selector, Input::Activate);
                    check(&panel);
                }
                act(&mut panel, Target::Page(page), Input::Activate);
                check(&panel);
                let menus: Vec<_> = {
                    let view = panel.present();
                    visible_rows(&view)
                        .map(|row| Target::Control(row.id))
                        .filter(|t| trigger(&view, *t) && view.offer(*t).is_some())
                        .collect()
                };
                for menu in menus {
                    act(&mut panel, menu, Input::Activate);
                    check(&panel);
                    let focus = panel.present().focus;
                    act(&mut panel, focus, Input::Escape);
                }
            }
            act(&mut panel, Target::Search, Input::Search("e".into()));
            check(&panel);
        }
    }
}

#[test]
fn stepper_limits_and_plain_descriptions_offer_nothing() {
    for (line_spacing, less, more) in [
        (LineSpacing::Compact, false, true),
        (LineSpacing::Standard, true, true),
        (LineSpacing::Relaxed, true, false),
    ] {
        let panel = Panel::new(fixture::catalog_for(Settings {
            line_spacing,
            ..Settings::default()
        }));
        let view = panel.present();
        let faces = compose(&panel, false);
        let stepper = visible_rows(&view).next().expect("first row");
        assert!(matches!(stepper.control, Control::Stepper { .. }));
        for (target, enabled) in [
            (Target::Decrease(stepper.id), less),
            (Target::Increase(stepper.id), more),
        ] {
            let (_, node) = faces.iter().find(|(t, _)| *t == target).expect("both ends");
            assert_eq!(view.offer(target).is_some(), enabled);
            assert_eq!(node.role() == Role::Button, enabled);
            assert_eq!(node.label().is_some(), enabled);
        }
        for row in visible_rows(&view) {
            if let Control::Description { action, .. } = &row.control {
                let shown = faces.iter().any(|(t, _)| *t == Target::Control(row.id));
                assert_eq!(shown, action.is_some());
            }
        }
    }
}

#[test]
fn text_outside_controls_is_read_once_without_a_stop() {
    let read = |panel: &Panel| -> Vec<(Role, String)> {
        let view = panel.present();
        let recorder = record(panel, false);
        let texts = recorder.texts.into_inner();
        for node in &texts {
            for action in [Action::Click, Action::Focus, Action::SetValue] {
                assert!(!node.supports_action(action));
            }
            // Plain text states its content, which some readers take as the
            // value and others as the name.
            if node.role() == Role::Label {
                assert_eq!(node.value(), node.label());
            }
        }
        for row in visible_rows(&view) {
            if let Control::Description { action: None, .. } = row.control {
                let target = Target::Control(row.id);
                assert!(view.offer(target).is_none());
                assert!(recorder.faces.borrow().iter().all(|(t, _)| *t != target));
            }
        }
        texts
            .iter()
            .filter_map(|node| Some((node.role(), node.label()?.to_owned())))
            .collect()
    };
    let expect = |items: &[(Role, &str)]| -> Vec<(Role, String)> {
        items.iter().map(|(r, t)| (*r, (*t).to_owned())).collect()
    };
    let mut panel = Panel::new(fixture::catalog());
    let example = expect(&[
        (Role::Heading, "Text"),
        (Role::Label, "Adjust the sample text."),
        (Role::Label, "Information"),
        (Role::Label, "Changes affect this example."),
        (Role::Heading, "Display"),
        (Role::Label, "Choose a palette."),
    ]);
    assert_eq!(read(&panel), example);

    // An open list covers all of it.
    let menu = {
        let view = panel.present();
        visible_rows(&view)
            .map(|row| Target::Control(row.id))
            .find(|t| trigger(&view, *t))
            .expect("palette")
    };
    act(&mut panel, menu, Input::Activate);
    assert!(read(&panel).is_empty());
    let focus = panel.present().focus;
    act(&mut panel, focus, Input::Escape);
    assert_eq!(read(&panel), example);

    // Results name their page, and an empty page says why.
    act(
        &mut panel,
        Target::Search,
        Input::Search("Information".into()),
    );
    let found = read(&panel);
    assert_eq!(found[0], (Role::Heading, "Example".to_owned()));
    let named = found.iter().filter(|(_, text)| text == "Information");
    assert_eq!(named.count(), 1);
    act(&mut panel, Target::Search, Input::Search("zzzz".into()));
    assert_eq!(read(&panel), expect(&[(Role::Label, labels::NO_RESULTS)]));
    act(
        &mut panel,
        Target::Page(Destination::Changed),
        Input::Activate,
    );
    assert_eq!(read(&panel), expect(&[(Role::Label, labels::DEFAULTS)]));
}

#[test]
fn an_unavailable_stepper_cannot_step_and_gives_its_reason() {
    let panel = Panel::new(fixture::catalog());
    let view = panel.present();
    let mut row = visible_rows(&view).next().expect("stepper").clone();
    for unavailable in [None, Some("Unavailable in this example.")] {
        row.unavailable = unavailable;
        let Control::Stepper {
            decrease, increase, ..
        } = &row.control
        else {
            panic!("stepper")
        };
        // The declared actions stay, as after a change of access.
        for action in [decrease, increase] {
            assert!(action.is_some());
            assert_eq!(rows::can_step(&row, action), unavailable.is_none());
        }
        let group = accessibility::stepper(div().id("stepper"), &row, "12 pt");
        let mut node = Node::new(group.a11y_role().expect("group"));
        group.write_a11y_info(&mut node);
        assert_eq!(node.role(), Role::Group);
        assert_eq!(node.label(), Some("Size, 12 pt"));
        assert_eq!(node.description(), unavailable);
    }
}

#[test]
fn unavailable_options_keep_their_name_role_and_reason() {
    let mut panel = Panel::new(fixture::catalog());
    let mut seen = 0;
    for folded in [false, true] {
        panel.set_layout(false, folded);
        let rows: Vec<_> = visible_rows(&panel.present()).cloned().collect();
        for row in rows {
            let (Control::Choice(options) | Control::Menu(options)) = &row.control else {
                continue;
            };
            let option = options
                .iter()
                .find(|o| o.unavailable.is_some())
                .expect("fixture has an unavailable option");
            let menu = panel.present().is_menu(&row);
            if menu {
                act(&mut panel, Target::Control(row.id), Input::Activate);
            }
            let target = Target::Choice(row.id, option.id);
            assert!(panel.present().offer(target).is_none());
            let faces = compose(&panel, false);
            let (_, node) = faces.iter().find(|(t, _)| *t == target).expect("visible");
            assert_eq!(
                node.role(),
                if menu {
                    Role::ListBoxOption
                } else {
                    Role::RadioButton
                }
            );
            let name = labels::select(row.name, option.label);
            assert_eq!(node.label(), Some(name.as_str()));
            assert_eq!(node.description(), option.unavailable);
            assert_eq!(
                rows::explanations(&row),
                [option.unavailable.expect("reason")]
            );
            if menu {
                let focus = panel.present().focus;
                act(&mut panel, focus, Input::Escape);
            }
            seen += 1;
        }
    }
    assert_eq!(seen, 4);
}

#[test]
fn groups_are_blocks_and_reveal_counts_them() {
    let mut panel = Panel::new(fixture::catalog());
    let fit = Layout::fit(820., 660.);
    let view = panel.present();
    let list = scene::blocks(&view, fit);
    assert!(matches!(
        list[..3],
        [Block::Heading(..), Block::Explanation(..), Block::Row(_)]
    ));
    let headings = list.iter().filter(|b| matches!(b, Block::Heading(..)));
    assert_eq!(headings.count(), 2);
    for row in visible_rows(&view) {
        let index = scene::focused(&list, Target::Control(row.id)).expect("row");
        assert!(matches!(list[index], Block::Row(found) if found.id == row.id));
    }
    assert_eq!(
        scene::focused(
            &list,
            Target::Increase(visible_rows(&view).next().expect("row").id)
        ),
        Some(2)
    );
    assert_eq!(scene::focused(&list, Target::Reload), None);

    // Production pages declare no headings, so nothing is added to them.
    let pages: Vec<_> = view.navigation[1..4]
        .iter()
        .map(|n| n.destination)
        .collect();
    for page in pages {
        act(&mut panel, Target::Page(page), Input::Activate);
        let view = panel.present();
        let list = scene::blocks(&view, fit);
        assert!(matches!(list[0], Block::Preview(..)));
        assert!(list[1..].iter().all(|b| matches!(b, Block::Row(_))));
    }
}

#[test]
fn page_icons_follow_their_role_after_a_page_is_inserted() {
    let icons = |panel: &Panel| -> Vec<_> {
        let view = panel.present();
        view.navigation
            .iter()
            .map(|n| menu::page_icon(n.icon))
            .collect()
    };
    let shipped = [Icon::Light, Icon::TextDetails, Icon::Folder, Icon::Reset];
    let production = Catalog::new(Settings::default(), Access::Editable);
    assert_eq!(icons(&Panel::new(production)), shipped);
    let inserted = icons(&Panel::new(fixture::catalog()));
    assert_eq!(inserted[0], Icon::Settings);
    assert_eq!(inserted[1..], shipped);
}

#[test]
fn settled_rows_request_no_frames_for_small_and_large_lists() {
    let panel = Panel::new(fixture::catalog());
    let view = panel.present();
    let sample: Vec<&Row> = visible_rows(&view).collect();
    for count in [6, 100] {
        // Repeated labels are measured once, whatever the number of rows.
        let rows = || sample.iter().copied().cycle().take(count);
        let mut shaped = 0;
        layout::Widths::measure(rows(), |_| {
            shaped += 1;
            1.
        });
        let mut labels: Vec<_> = rows()
            .flat_map(|row| {
                let options = match &row.control {
                    Control::Choice(options) | Control::Menu(options) => options.as_slice(),
                    _ => &[],
                };
                options.iter().map(|o| o.label).chain([row.name])
            })
            .collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(shaped, labels.len());
    }
    let widths = layout::Widths::measure(visible_rows(&view), |_| 10.);
    let mut motion = motion::rows::Rows::default();
    let start = Instant::now();
    for ms in [0, 16, 400] {
        let clock = motion::Clock::new(start + Duration::from_millis(ms), false);
        motion.advance(&view, &widths, &clock);
        assert!(!clock.needs_frame());
    }
}

#[test]
fn recovery_offers_reload_for_every_settled_issue() {
    for issue in [
        ProfileIssue::Startup,
        ProfileIssue::Retained,
        ProfileIssue::Protected,
        ProfileIssue::Stale,
        ProfileIssue::Busy,
        ProfileIssue::Save,
    ] {
        let state = Snapshot {
            revision: 1,
            values: Settings::default(),
            access: Access::ReadOnly,
            issue: Some(issue),
            pending: false,
        };
        let panel = Panel::new(state.catalog(style(false)));
        assert!(panel.present().offer(Target::Reload).is_some());
        check(&panel);
        let pending = Snapshot {
            pending: true,
            ..state
        };
        let panel = Panel::new(pending.catalog(style(false)));
        assert!(panel.present().offer(Target::Reload).is_none());
    }
}

#[test]
fn rail_highlight_separates_from_both_card_colors() {
    for scheme in [crate::ColorScheme::Light, crate::ColorScheme::Dark] {
        let p = Palette::for_scheme(scheme);
        let card = rgb(p.card);
        let highlight = rail_fill(p);
        let luma = |c: gpui::Rgba| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        assert!((luma(card) - luma(highlight)).abs() > 0.075);
    }
}
