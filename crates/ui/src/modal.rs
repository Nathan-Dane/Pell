//! Shared modal surfaces and action guards across redraws and focus changes.
use super::{Host, Palette, surfaces};
use crate::gallery::patterns::Key;
use gpui::{
    ClickEvent, Context, Div, FocusHandle, KeyDownEvent, KeyboardButton, MouseButton, Stateful,
    Window, div, prelude::*, px,
};
use pell_design::appearance::{BorderRole, MENU_GROUP_GAP, SurfaceRecipe, SurfaceRole};
use pell_views::{
    operations::{FileMenu, FileScope},
    presentation::sidebar::RowKey,
};
use std::rc::Rc;

pub(super) mod decision;
pub(super) mod filename;
pub(super) mod panel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Escape {
    Fresh,
    Held,
}

impl Escape {
    pub(super) fn from_event(event: &KeyDownEvent) -> Option<Self> {
        (event.keystroke.key == "escape").then_some(if event.is_held {
            Self::Held
        } else {
            Self::Fresh
        })
    }
}

/// Callers bound the scroll height and place dialog semantics on the appropriate node.
pub(super) fn menu_card(id: impl Into<gpui::ElementId>, p: Palette) -> Stateful<Div> {
    let recipe = surfaces::recipe(p, SurfaceRole::Menu);
    // The painted contour occupies the outermost pixel of this total inset.
    scrollable_card(id, recipe).p(px(recipe.geometry.inset))
}

pub(super) fn decision_card(id: impl Into<gpui::ElementId>, p: Palette) -> Stateful<Div> {
    scrollable_card(id, surfaces::recipe(p, SurfaceRole::Dialog))
}

pub(super) fn menu_rule(p: Palette) -> Div {
    let rule = div()
        .flex_none()
        .h(px(1.))
        .mx(px(7.))
        .my(px((MENU_GROUP_GAP - 1.) / 2.));
    rule.when_some(p.theme.border(BorderRole::Divider), |el, stroke| {
        el.bg(surfaces::color(stroke.color))
    })
}

fn scrollable_card(id: impl Into<gpui::ElementId>, recipe: SurfaceRecipe) -> Stateful<Div> {
    surfaces::paint(div().id(id), recipe)
        .overflow_y_scroll()
        .flex()
        .flex_col()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    File(FileScope, &'static str),
    FileMenu(FileScope, FileMenu, &'static str),
    Desktop(u64, usize),
    Sidebar(u64, usize),
    /// The Files button, bound to the form of the sidebar it would change.
    Files(u64),
    /// A folder's row in the Files tree, by identity.
    Folder(u64, RowKey),
    FolderOptions(u64, RowKey),
    Gallery(u64, Key),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Press {
    target: Target,
    button: Option<KeyboardButton>,
}

impl Press {
    pub(super) fn target(self) -> Target {
        self.target
    }
}

impl Target {
    pub(super) fn current(self, host: &Host) -> bool {
        match self {
            Self::File(scope, _) | Self::FileMenu(scope, _, _) => host.file_scope() == scope,
            Self::Desktop(epoch, _) => host.desktop_current(epoch),
            Self::Sidebar(epoch, slot) => host.sidebar_slot_current(epoch, slot),
            Self::Files(epoch) | Self::Folder(epoch, _) | Self::FolderOptions(epoch, _) => {
                host.sidebar_current(epoch)
            }
            Self::Gallery(serial, _) => host.patterns.as_ref().is_some_and(|g| g.serial == serial),
        }
    }

    fn pointer(self) -> Press {
        Press {
            target: self,
            button: None,
        }
    }

    fn key_down(self, pending: &mut Option<Press>, event: &KeyDownEvent, active: bool) {
        if !active || event.keystroke.modifiers.modified() {
            *pending = None;
            return;
        }
        if event.is_held {
            return;
        }
        let button = match event.keystroke.key.as_str() {
            "space" => KeyboardButton::Space,
            "enter" => KeyboardButton::Enter,
            _ => {
                *pending = None;
                return;
            }
        };
        *pending = Some(Press {
            target: self,
            button: Some(button),
        });
    }

    fn accepts(self, pending: &mut Option<Press>, event: &ClickEvent, focused: bool) -> bool {
        let pressed = pending.take();
        let button = match event {
            ClickEvent::Mouse(click) if click.up.button == MouseButton::Left => None,
            ClickEvent::Mouse(_) => return false,
            ClickEvent::Keyboard(click) => Some(click.button),
            ClickEvent::Touch(_) => return true,
        };
        focused
            && pressed
                == Some(Press {
                    target: self,
                    button,
                })
    }
}

impl Host {
    pub(super) fn file_menu_action(
        &self,
        row: Stateful<Div>,
        menu: FileMenu,
        key: &'static str,
        focus: &FocusHandle,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let target = Target::FileMenu(self.file_scope(), menu, key);
        let host = cx.weak_entity();
        let activate = Rc::new(activate);
        let accessible = Rc::clone(&activate);
        let row = row.on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| {
                if target.current(host) {
                    host.modal_press = None;
                    accessible(host, window, cx);
                }
            });
        });
        self.guarded_action(row, target, focus, cx, move |host, window, cx| {
            activate(host, window, cx);
        })
    }

    pub(super) fn modal_action(
        &self,
        button: Stateful<Div>,
        key: &'static str,
        focus: &FocusHandle,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.guarded_action(
            button,
            Target::File(self.file_scope(), key),
            focus,
            cx,
            activate,
        )
    }

    pub(super) fn guarded_action(
        &self,
        button: Stateful<Div>,
        target: Target,
        focus: &FocusHandle,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.guarded_action_when(button, target, focus, cx, |_| true, activate)
    }

    /// Guard a button that a pointer can press without taking focus from the
    /// text. The keyboard still needs focus on it. Report which one was used.
    pub(super) fn guarded_toggle(
        &self,
        button: Stateful<Div>,
        target: Target,
        focus: &FocusHandle,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let keyboard = focus.clone();
        let focus = focus.clone();
        button
            .track_focus(&focus)
            .capture_any_mouse_down(cx.listener(
                move |host, event: &gpui::MouseDownEvent, window, _| {
                    window.prevent_default();
                    host.modal_press = (event.button == MouseButton::Left && target.current(host))
                        .then_some(target.pointer());
                },
            ))
            .capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, _| {
                let active = window.is_window_active()
                    && keyboard.is_focused(window)
                    && target.current(host);
                target.key_down(&mut host.modal_press, event, active);
            }))
            .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
                let keyboard = event.is_keyboard();
                let ready = !keyboard || (window.is_window_active() && focus.is_focused(window));
                if target.current(host) && target.accepts(&mut host.modal_press, event, ready) {
                    activate(host, keyboard, window, cx);
                }
            }))
    }

    /// Guard a pointer target whose surrounding surface handles the keys.
    pub(super) fn guarded_row(
        &self,
        part: Stateful<Div>,
        target: Target,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        part.capture_any_mouse_down(
            cx.listener(move |host, event: &gpui::MouseDownEvent, _, _| {
                host.modal_press = (event.button == MouseButton::Left && target.current(host))
                    .then_some(target.pointer());
            }),
        )
        .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
            if target.current(host) && target.accepts(&mut host.modal_press, event, true) {
                activate(host, window, cx);
            }
        }))
    }

    pub(super) fn guarded_action_when(
        &self,
        button: Stateful<Div>,
        target: Target,
        focus: &FocusHandle,
        cx: &Context<Self>,
        available: impl Fn(&Self) -> bool + Copy + 'static,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let current = move |host: &Host| target.current(host) && available(host);
        let host = cx.weak_entity();
        let destination = focus.clone();
        let keyboard = focus.clone();
        let focus = focus.clone();
        button
            .track_focus(&focus)
            .capture_any_mouse_down(
                cx.listener(move |host, event: &gpui::MouseDownEvent, _, _| {
                    host.modal_press = (event.button == MouseButton::Left && current(host))
                        .then_some(target.pointer());
                }),
            )
            .capture_key_down(cx.listener(move |host, event: &KeyDownEvent, window, _| {
                let active =
                    window.is_window_active() && keyboard.is_focused(window) && current(host);
                target.key_down(&mut host.modal_press, event, active);
            }))
            .on_a11y_action(gpui::accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if current(host) && !destination.is_focused(window) {
                        host.modal_press = None;
                        window.focus(&destination, cx);
                    }
                });
            })
            .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
                if current(host)
                    && (!event.is_keyboard() || window.is_window_active())
                    && target.accepts(&mut host.modal_press, event, focus.is_focused(window))
                {
                    activate(host, window, cx);
                }
            }))
    }
}

#[test]
fn modal_escape_distinguishes_a_repeat_from_a_second_press() {
    let mut event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("escape").expect("escape"),
        is_held: false,
        prefer_character_input: false,
    };
    // A fresh Escape dismisses the active layer.
    assert_eq!(Escape::from_event(&event), Some(Escape::Fresh));
    event.is_held = true;
    // The returned-to menu or confirmation consumes repeats from that press.
    assert_eq!(Escape::from_event(&event), Some(Escape::Held));
    event.is_held = false;
    assert_eq!(Escape::from_event(&event), Some(Escape::Fresh));
    event.keystroke = gpui::Keystroke::parse("tab").expect("tab");
    assert_eq!(Escape::from_event(&event), None);
}

#[test]
fn gallery_retry_rejects_the_previous_press_in_the_same_slot() {
    let key = Key::Choice(pell_views::patterns::Action::SaveAs);
    let mut pending = Some(Target::Gallery(1, key).pointer());
    let retry = Target::Gallery(2, key);
    let click = ClickEvent::Mouse(Default::default());
    assert!(!retry.accepts(&mut pending, &click, true));
    assert!(retry.accepts(&mut Some(retry.pointer()), &click, true));

    let press = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("enter"),
        is_held: false,
        prefer_character_input: false,
    };
    let release = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
        button: KeyboardButton::Enter,
        ..Default::default()
    });
    Target::Gallery(1, key).key_down(&mut pending, &press, true);
    assert!(!retry.accepts(&mut pending, &release, true));
    retry.key_down(&mut pending, &press, true);
    assert!(retry.accepts(&mut pending, &release, true));
}

#[test]
fn modal_release_requires_the_original_focused_action() {
    let save = Target::File(FileScope::Panel(1, None), "save");
    let other = Target::File(FileScope::Panel(1, None), "new");
    let next = Target::File(FileScope::Panel(2, None), "save");
    let click = ClickEvent::Mouse(Default::default());
    let mut held = Some(save.pointer());
    assert!(!other.accepts(&mut held, &click, true));
    assert!(!next.accepts(&mut Some(save.pointer()), &click, true));
    assert!(!save.accepts(&mut Some(save.pointer()), &click, false));
    assert!(!save.accepts(&mut None, &click, true));
    held = Some(save.pointer());
    assert!(save.accepts(&mut held, &click, true));
    assert!(!save.accepts(&mut held, &click, true));
}

#[test]
fn a_sidebar_press_ends_with_the_surface_it_began_on() {
    let click = ClickEvent::Mouse(Default::default());
    let dock = Target::Sidebar(1, 0);
    // The same control in the sheet that replaced the dock.
    let sheet = Target::Sidebar(2, 0);
    assert!(!sheet.accepts(&mut Some(dock.pointer()), &click, true));
    // A header control in the same position is another target.
    assert!(!Target::Desktop(1, 0).accepts(&mut Some(dock.pointer()), &click, true));
    assert!(dock.accepts(&mut Some(dock.pointer()), &click, true));
    assert!(dock.pointer().target() == dock);
}

#[test]
fn a_folder_press_belongs_to_its_entry_and_its_part_of_the_row() {
    use pell_views::{
        presentation::sidebar::{Move, RowKey},
        window::browser::Browser,
    };
    use std::fs;

    let temporary = std::env::temp_dir()
        .canonicalize()
        .expect("temporary folder");
    let root = temporary.join(format!("pell-row-press-{}", std::process::id()));
    for folder in ["first", "second"] {
        fs::create_dir_all(root.join(folder)).expect("folder");
    }
    let mut browser = Browser::default();
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some(root.clone())));
    while let Some(work) = browser.next_work() {
        browser.deliver(work.run());
    }
    fs::remove_dir_all(&root).expect("clean up");
    let keys: Vec<RowKey> = browser.rows(0..2).map(|row| row.target.key()).collect();
    let [first, second] = keys[..] else {
        panic!("two folders")
    };

    let click = ClickEvent::Mouse(Default::default());
    let pressed = Target::Folder(1, first).pointer();
    // The rows moved, or the sidebar changed form, before the release.
    for other in [
        Target::Folder(1, second),
        Target::Folder(2, first),
        Target::FolderOptions(1, first),
    ] {
        assert!(!other.accepts(&mut Some(pressed), &click, true));
    }
    // The same folder keeps its press while focus and rows change around it.
    browser.move_focus(Move::Last);
    let key = browser.row(0).expect("first folder").target.key();
    assert!(Target::Folder(1, key).accepts(&mut Some(pressed), &click, true));
}

#[test]
fn files_ignores_a_press_held_while_the_sidebar_changes_form() {
    let click = ClickEvent::Mouse(Default::default());
    let (before, after) = (Target::Files(1), Target::Files(2));
    assert!(!after.accepts(&mut Some(before.pointer()), &click, true));
    assert!(after.accepts(&mut Some(after.pointer()), &click, true));

    let press = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("enter"),
        is_held: false,
        prefer_character_input: false,
    };
    let release = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
        button: KeyboardButton::Enter,
        ..Default::default()
    });
    let mut pending = None;
    before.key_down(&mut pending, &press, true);
    // Repeats after the change belong to the old press.
    let repeat = KeyDownEvent {
        is_held: true,
        ..press
    };
    after.key_down(&mut pending, &repeat, true);
    assert!(!after.accepts(&mut pending, &release, true));
}

#[test]
fn file_menu_release_requires_a_fresh_press_in_the_current_anchor() {
    let scope = FileScope::Panel(1, None);
    let file = Target::FileMenu(scope, FileMenu::File, "save");
    let fallback = Target::FileMenu(scope, FileMenu::LeadingFallback, "save");
    let click = ClickEvent::Mouse(Default::default());
    assert!(!fallback.accepts(&mut Some(file.pointer()), &click, true));

    let mut pending = None;
    let mut event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("enter"),
        is_held: true,
        prefer_character_input: false,
    };
    let release = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
        button: KeyboardButton::Enter,
        ..Default::default()
    });
    fallback.key_down(&mut pending, &event, true);
    assert!(!fallback.accepts(&mut pending, &release, true));
    event.is_held = false;
    fallback.key_down(&mut pending, &event, true);
    assert!(fallback.accepts(&mut pending, &release, true));
}

#[test]
fn modal_release_cannot_rearm_after_deactivation() {
    let target = Target::File(FileScope::Panel(1, None), "new");
    let click = |button| {
        ClickEvent::Keyboard(gpui::KeyboardClickEvent {
            button,
            ..Default::default()
        })
    };
    let mut event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("space").expect("space"),
        is_held: false,
        prefer_character_input: false,
    };
    let mut pending = None;
    let space = click(KeyboardButton::Space);
    target.key_down(&mut pending, &event, false);
    assert!(!target.accepts(&mut pending, &space, true));
    target.key_down(&mut pending, &event, true);
    assert!(pending.is_some());
    // Deactivation retires the press even when logical focus survives.
    pending = None;
    event.is_held = true;
    target.key_down(&mut pending, &event, true);
    assert!(!target.accepts(&mut pending, &space, true));
    event.is_held = false;
    target.key_down(&mut pending, &event, true);
    assert!(!target.accepts(&mut pending, &click(KeyboardButton::Enter), true));
    target.key_down(&mut pending, &event, true);
    event.is_held = true;
    target.key_down(&mut pending, &event, true);
    assert!(target.accepts(&mut pending, &space, true));
    assert!(!target.accepts(&mut pending, &space, true));
}

#[test]
fn launch_controls_require_a_fresh_press_in_the_drawn_epoch() {
    let old = Target::Desktop(1, 0);
    let cancel = Target::Desktop(2, 0);
    let proceed = Target::Desktop(2, 1);
    let mut pending = Some(old.pointer());
    assert!(!cancel.accepts(&mut pending, &ClickEvent::Mouse(Default::default()), true));
    let event = KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("enter"),
        is_held: false,
        prefer_character_input: false,
    };
    let release = ClickEvent::Keyboard(gpui::KeyboardClickEvent {
        button: KeyboardButton::Enter,
        ..Default::default()
    });
    old.key_down(&mut pending, &event, true);
    assert!(!proceed.accepts(&mut pending, &release, true));
    proceed.key_down(&mut pending, &event, false);
    assert!(!proceed.accepts(&mut pending, &release, true));
    proceed.key_down(&mut pending, &event, true);
    assert!(proceed.accepts(&mut pending, &release, true));
}

#[test]
fn modal_backdrop_requires_its_own_press_in_the_current_panel() {
    let backdrop = Target::Gallery(2, Key::PanelBackdrop);
    let click = ClickEvent::Mouse(Default::default());
    for start in [
        Target::Gallery(1, Key::PanelBackdrop),
        Target::Gallery(2, Key::PanelBack),
        Target::Gallery(2, Key::PanelMenu),
    ] {
        assert!(!backdrop.accepts(&mut Some(start.pointer()), &click, true));
    }
    let mut pending = Some(backdrop.pointer());
    assert!(backdrop.accepts(&mut pending, &click, true));
    assert!(!backdrop.accepts(&mut pending, &click, true));
}
