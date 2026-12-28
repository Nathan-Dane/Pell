//! Exercise the full-window shell with existing gallery content.
use super::{Key, card::scroll_body, reveal_control};
use crate::{
    ButtonKind, Host, Palette, button,
    chrome::Chrome,
    controls::keyboard_cue,
    gallery::{controls_scroll_insets, markdown},
    icon::{Icon, IconSize, text_icon},
    modal::{Escape, Target, panel::Panel},
};
use gpui::{
    Context, Div, KeyDownEvent, Pixels, ScrollHandle, Stateful, Window, accesskit::Action, div,
    prelude::*, px,
};
use pell_design::placement::ModalPanel;
use pell_platform::Caption;
use pell_views::presentation::{gallery_library::en::BACK_TO_CONTROLS, gallery_markdown::TITLE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Navigation {
    Sidebar,
    Compact,
    Expanded,
}

impl Navigation {
    fn fit(self, layout: ModalPanel) -> Self {
        match (layout.sidebar, self) {
            (Some(_), _) => Self::Sidebar,
            (None, Self::Sidebar) => Self::Compact,
            (None, other) => other,
        }
    }

    pub(super) fn focus(self) -> Key {
        match self {
            Self::Sidebar | Self::Expanded => Key::PanelBack,
            Self::Compact => Key::PanelMenu,
        }
    }

    fn menu_action(self) -> Option<(Action, Self)> {
        match self {
            Self::Sidebar => None,
            Self::Compact => Some((Action::Expand, Self::Expanded)),
            Self::Expanded => Some((Action::Collapse, Self::Compact)),
        }
    }

    fn dismiss(self) -> Option<Self> {
        (self == Self::Expanded).then_some(Self::Compact)
    }
}

fn placement(window: &Window) -> ModalPanel {
    let size = window.viewport_size();
    ModalPanel::fit(size.width.into(), size.height.into())
}

fn navigation_padding(
    layout: ModalPanel,
    height: Pixels,
    caption: Caption,
    chrome: Chrome,
) -> Pixels {
    let (client_top, _) = controls_scroll_insets(caption, chrome);
    let panel_top = (height - px(layout.height)) / 2.;
    // The navigation island already contributes both a margin and padding.
    (client_top - panel_top - px(2. * layout.inset)).max(px(0.))
}

impl Host {
    pub(crate) fn showing_gallery_panel(&self) -> bool {
        self.patterns.as_ref().is_some_and(|g| g.panel.is_some())
    }

    fn set_gallery_panel(
        &mut self,
        next: Option<Navigation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let gallery = self.patterns.as_mut().expect("Controls gallery");
        if gallery.panel.is_none() {
            gallery.scroll = ScrollHandle::new();
        }
        gallery.panel = next;
        gallery.serial += 1;
        gallery.last_focus = None;
        self.modal_press = None;
        let key = next.map_or(Key::PanelLauncher, Navigation::focus);
        window.focus(&gallery.handles[&key], cx);
        cx.notify();
    }

    fn sample_button(
        &self,
        p: Palette,
        key: Key,
        label: &'static str,
        cx: &Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Copy + 'static,
    ) -> Stateful<Div> {
        let gallery = self.patterns.as_ref().expect("Controls gallery");
        let target = Target::Gallery(gallery.serial, key);
        let focus = &gallery.handles[&key];
        let kind = ButtonKind::Normal;
        let host = cx.weak_entity();
        let accessible = move |_: Option<&gpui::accesskit::ActionData>,
                               window: &mut Window,
                               cx: &mut gpui::App| {
            let _ = host.update(cx, |host, cx| {
                if target.current(host) {
                    host.tab_navigation = true;
                    action(host, window, cx);
                }
            });
        };
        let menu = gallery.panel.filter(|_| key == Key::PanelMenu);
        let face = button(false, cx, p, (label, gallery.serial), label, kind)
            .when_some(
                menu.and_then(Navigation::menu_action),
                |face, (intent, _)| face.on_a11y_action(intent, accessible.clone()),
            )
            .on_a11y_action(Action::Click, accessible)
            .child(label);
        let face = keyboard_cue(face, self.tab_navigation, p, kind, focus);
        self.pattern_action(face, target, focus, cx, action)
    }

    pub(in crate::gallery) fn gallery_panel_launcher(
        &self,
        p: Palette,
        reveal: Option<Key>,
        cx: &Context<Self>,
    ) -> Div {
        let launch = self.sample_button(p, Key::PanelLauncher, TITLE, cx, |host, window, cx| {
            host.set_gallery_panel(Some(Navigation::Sidebar.fit(placement(window))), window, cx);
        });
        div()
            .flex()
            .flex_none()
            .child(launch)
            .when(reveal == Some(Key::PanelLauncher), |row| {
                reveal_control(
                    row,
                    0,
                    &self
                        .patterns
                        .as_ref()
                        .expect("Controls gallery")
                        .launch_scroll,
                )
            })
    }

    pub(crate) fn gallery_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let layout = placement(window);
        let gallery = self.patterns.as_ref().expect("Controls gallery");
        let previous = gallery.panel.expect("open panel");
        let nav = previous.fit(layout);
        if nav != previous {
            self.set_gallery_panel(Some(nav), window, cx);
        }
        let gallery = self.patterns.as_ref().expect("Controls gallery");
        let serial = gallery.serial;
        let scroll = gallery.scroll.clone();
        let clearance = navigation_padding(
            layout,
            window.viewport_size().height,
            self.caption,
            self.chrome(window),
        );
        let mut navigation = div().flex().flex_col().gap_2().pt(clearance);
        if let Some((_, next)) = nav.menu_action() {
            let expanded = nav == Navigation::Expanded;
            let menu = self.sample_button(p, Key::PanelMenu, TITLE, cx, move |host, window, cx| {
                host.set_gallery_panel(Some(next), window, cx);
            });
            navigation = navigation.child(menu.aria_expanded(expanded).child(text_icon(
                if expanded {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                },
                IconSize::Medium,
            )));
        } else {
            navigation = navigation.child(TITLE);
        }
        if nav != Navigation::Compact {
            navigation = navigation.child(self.sample_button(
                p,
                Key::PanelBack,
                BACK_TO_CONTROLS,
                cx,
                |host, window, cx| host.set_gallery_panel(None, window, cx),
            ));
        }
        let main = div()
            .id("panel-icons")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .p_5()
            .child(markdown::icons(p));
        Panel {
            layout,
            palette: p,
            label: TITLE,
            serial,
            backdrop: Target::Gallery(serial, Key::PanelBackdrop),
        }
        .render(navigation, main, self, cx, move |host, window, cx| {
            // A touch scroll can finish on the scrim without a mouse press.
            if window.is_window_active() && !window.last_input_was_touch() {
                host.set_gallery_panel(nav.dismiss(), window, cx);
            }
        })
        // Bubble so a focused control can consume Escape first.
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
            if let Some(escape) = Escape::from_event(event) {
                window.prevent_default();
                cx.stop_propagation();
                if escape == Escape::Fresh
                    && host.patterns.as_ref().is_some_and(|g| g.serial == serial)
                {
                    host.tab_navigation = true;
                    host.set_gallery_panel(nav.dismiss(), window, cx);
                }
            } else if scroll_body(&scroll, &event.keystroke) {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }
        }))
    }
}

#[test]
fn modal_resize_and_escape_retire_the_menu_before_the_dialog() {
    let narrow = ModalPanel::fit(430., 390.);
    let wide = ModalPanel::fit(732., 390.);
    assert!(Navigation::Sidebar.fit(narrow).focus() == Key::PanelMenu);
    assert_eq!(Navigation::Expanded.fit(narrow), Navigation::Expanded);
    assert_eq!(Navigation::Expanded.fit(wide), Navigation::Sidebar);
    let next = Navigation::Expanded.dismiss().expect("close menu");
    assert!(next.focus() == Key::PanelMenu);
    assert_eq!(next.dismiss(), None);
    assert_eq!(Navigation::Sidebar.dismiss(), None);
}

#[test]
fn modal_accessible_menu_actions_follow_the_visible_control_and_focus() {
    assert_eq!(Navigation::Sidebar.menu_action(), None);
    let (open, expanded) = Navigation::Compact.menu_action().expect("menu");
    assert_eq!(open, Action::Expand);
    assert!(expanded.focus() == Key::PanelBack);
    let (close, compact) = expanded.menu_action().expect("open menu");
    assert_eq!(close, Action::Collapse);
    assert_eq!(Some(compact), expanded.dismiss());
    assert!(compact.focus() == Key::PanelMenu);
}

#[test]
fn modal_compact_menu_entire_hit_target_clears_the_drag_band() {
    let layout = ModalPanel::fit(430., 390.);
    let caption = Caption::Overlay {
        right: px(140.),
        height: px(32.),
    };
    let padding = navigation_padding(layout, px(390.), caption, Chrome::layout(caption, px(430.)));
    // Eight pixels each for the outer gutter, island margin and inner padding.
    let top = px(24.) + padding;
    let bottom = top + px(pell_design::CONTROL_HEIGHT);
    assert_eq!((top, bottom), (px(51.), px(83.)));

    let mac = Caption::TrafficLights;
    let chrome = Chrome::layout(mac, px(430.));
    let padding = navigation_padding(layout, px(390.), mac, chrome);
    assert_eq!(px(24.) + padding, controls_scroll_insets(mac, chrome).0);
    let system = Caption::System;
    assert_eq!(
        navigation_padding(layout, px(390.), system, Chrome::layout(system, px(430.))),
        px(0.)
    );
}
