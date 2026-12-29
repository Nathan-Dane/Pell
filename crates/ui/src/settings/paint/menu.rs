use super::*;
use pell_views::preferences::PageIcon;

pub(in crate::settings) fn trigger(view: &Presentation<'_>, t: Target) -> bool {
    t == Target::Selector
        || visible_rows(view).any(|row| t == Target::Control(row.id) && view.is_menu(row))
}
fn popup_row<'a>(v: &Presentation<'a>) -> Option<&'a Row> {
    visible_rows(v).find(|r| v.popup == Some(Target::Control(r.id)))
}

/// The kit's drawing for each page role that Views declares.
pub(super) fn page_icon(icon: PageIcon) -> Icon {
    match icon {
        PageIcon::Appearance => Icon::Light,
        PageIcon::Reading => Icon::TextDetails,
        PageIcon::Files => Icon::Folder,
        PageIcon::Settings => Icon::Settings,
        PageIcon::Changed => Icon::Reset,
    }
}

/// One entry of the open list, including entries that cannot be chosen.
pub(super) struct Entry {
    pub target: Target,
    /// Why this entry is here but cannot be chosen.
    pub unavailable: Option<&'static str>,
    face: OptionFace,
}

#[derive(Clone, Copy)]
struct OptionFace {
    name: &'static str,
    icon: Option<Icon>,
    selected: bool,
    active: bool,
    check: bool,
    enabled: bool,
}

impl OptionFace {
    fn content(self, p: Palette) -> Div {
        line()
            .flex_1()
            .when(self.selected && !self.check, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.accent))
            })
            .when(!self.enabled, |d| d.text_color(rgb(p.disabled)))
            .when_some(self.icon, |b, i| b.child(icon::lead(i, p.quiet)))
            .child(
                div()
                    .flex_1()
                    .child(gpui::Text::new_inaccessible(self.name.into())),
            )
            .when(self.check, |b| {
                b.child(icon::icon(Icon::Check, icon::IconSize::Medium, p.accent))
            })
    }
}

pub(super) fn entries(v: &Presentation<'_>) -> Vec<Entry> {
    let entry = |target, name, icon, selected, check, unavailable| Entry {
        target,
        unavailable,
        face: OptionFace {
            name,
            icon,
            selected,
            active: v.focus == target,
            check: selected && check,
            enabled: v.offer(target).is_some(),
        },
    };
    if v.popup == Some(Target::Selector) {
        return v
            .navigation
            .iter()
            .map(|n| {
                let name = accessibility::compact(n.destination, n.name);
                let icon = Some(page_icon(n.icon));
                let selected = n.destination == v.selected;
                entry(
                    Target::Page(n.destination),
                    name,
                    icon,
                    selected,
                    true,
                    None,
                )
            })
            .collect();
    }
    let Some(row) = popup_row(v) else {
        return vec![];
    };
    // A dedicated menu marks its selection by color. Folded segments and the
    // page picker keep their usual selection marks.
    let (options, check) = match &row.control {
        Control::Menu(options) => (options, false),
        Control::Choice(options) => (options, true),
        Control::Switch { .. } | Control::Stepper { .. } | Control::Description { .. } => {
            return vec![];
        }
    };
    options
        .iter()
        .map(|c| {
            let target = Target::Choice(row.id, c.id);
            entry(target, c.label, None, c.selected, check, c.unavailable)
        })
        .collect()
}

/// Letters, Home and End skip entries that cannot be chosen.
pub(in crate::settings) fn jump(v: &Presentation<'_>, key: &str) -> Option<Target> {
    let mut items = entries(v);
    items.retain(|i| i.face.enabled);
    let current = items.iter().position(|i| i.target == v.focus)?;
    let entry = match key {
        "home" | "pageup" => items.first(),
        "end" | "pagedown" => items.last(),
        _ if key.chars().count() == 1 => items
            .iter()
            .cycle()
            .skip(current + 1)
            .take(items.len())
            .find(|i| i.face.name.to_lowercase().starts_with(&key.to_lowercase())),
        _ => None,
    };
    entry.map(|i| i.target)
}

// Retain the geometry actually shown, even if dismissal interrupts opening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::settings) struct ListFrame {
    bounds: (f32, f32, f32, f32),
    opacity: f32,
}

impl ListFrame {
    pub fn opening(
        (x, y, width, height): (f32, f32, f32, f32),
        opacity: f32,
        touch: bool,
        reduced: bool,
    ) -> Self {
        let travel = if reduced {
            0.
        } else if touch {
            16.
        } else {
            4.
        };
        Self {
            bounds: (x, y + (1. - opacity) * travel, width, height),
            opacity,
        }
    }
}

// When the list opens, the trigger is hidden with the rest of the card.
// Expose Collapse on the visible list and use the same offer as Escape.
pub(super) fn disclosure(
    face: Stateful<Div>,
    offer: Offer,
    expanded: bool,
    fit: Layout,
    cx: &Context<SettingsPanel>,
) -> Stateful<Div> {
    use gpui::accesskit::Action;
    let owner = cx.weak_entity();
    face.aria_expanded(expanded).on_a11y_action(
        if expanded {
            Action::Collapse
        } else {
            Action::Expand
        },
        move |_, w, cx| {
            let _ = owner.update(cx, |ui, cx| {
                if w.is_window_active()
                    && shell::layout(w, ui.style.caption) == fit
                    && ui.panel.present().popup.is_some() == expanded
                {
                    ui.cue = true;
                    ui.send(
                        &offer,
                        if expanded {
                            Input::Escape
                        } else {
                            Input::Activate
                        },
                        w,
                        cx,
                    );
                }
            });
        },
    )
}

impl Scene<'_> {
    pub(super) fn dropdown(
        &self,
        t: Target,
        label: &'static str,
        width: f32,
        help: Option<&'static str>,
    ) -> Div {
        let p = self.palette();
        let face = self
            .face(t)
            .relative()
            .w_full()
            .justify_between()
            .px(px(if label.is_empty() { 0. } else { 7. }))
            .when(t != Target::Selector, |b| b.bg(rgb(p.hover)))
            .when_some(help, |b, h| b.aria_description(h))
            .child(div().min_w_0().py(px(4.)).child(label))
            .child(icon::lead(Icon::ChevronDown, p.quiet));
        let slot = self.anchors.clone();
        let open = self.view.popup == Some(t);
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .rounded(px(8.))
            .when(self.high_contrast(), |b| {
                b.border_1().border_color(rgb(p.ink))
            })
            .child(self.ports.mount(t, face))
            .child(
                gpui::canvas(
                    move |bounds, w, _| {
                        let mut anchors = slot.borrow_mut();
                        if open && !anchors.contains(&(t, bounds)) {
                            w.request_animation_frame()
                        }
                        anchors.retain(|(target, _)| *target != t);
                        anchors.push((t, bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }

    pub(super) fn entry(&self, entry: &Entry) -> Stateful<Div> {
        let p = self.palette();
        let face = entry.face;
        self.ports.mount(
            entry.target,
            self.face(entry.target)
                .role(Role::ListBoxOption)
                .aria_selected(face.selected)
                .when_some(entry.unavailable, |b, reason| b.aria_description(reason))
                .px(px(8.))
                .flex_none()
                .min_h_0()
                .h(px(layout::item_height(self.style.touch)))
                .when(face.active, |b| b.bg(rgb(p.selected)))
                .when(face.enabled, |b| b.hover(|b| b.bg(rgb(p.hover))))
                .child(face.content(p)),
        )
    }
}

impl Frame<'_> {
    pub(super) fn list(&self, shown: ListFrame) -> Stateful<Div> {
        let (ui, view, cx) = (self.live.ui, self.scene.view, self.live.cx);
        let fit = self.scene.fit;
        let (x, y, width, height) = shown.bounds;
        let entries = entries(view);
        if ui.focus_due
            && let Some(i) = entries.iter().position(|e| e.face.active)
        {
            ui.menu_scroll.scroll_to_item(i)
        }
        let menu = modal::menu_card("settings-menu", self.scene.palette())
            .absolute()
            .left(px(x))
            .top(px(y - fit.clearance))
            .w(px(width))
            .h(px(height))
            .occlude()
            .capture_any_mouse_down(cx.listener(SettingsPanel::down))
            .role(Role::ListBox)
            .aria_label(popup_row(view).map_or(labels::PAGE, |r| r.name))
            .track_scroll(&ui.menu_scroll)
            .opacity(shown.opacity)
            .children(entries.iter().map(|e| self.scene.entry(e)));
        // Only the focused entry can close the list or collapse it.
        let offer = view.offer(view.focus);
        let menu = match &offer {
            Some(offer) => disclosure(menu, offer.clone(), true, fit, cx),
            None => menu,
        };
        // Keep the list inside a named modal while its sibling card is hidden.
        div()
            .id("settings-popup")
            .role(Role::Dialog)
            .aria_label(labels::SETTINGS)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .absolute()
            .inset_0()
            .occlude()
            .capture_any_mouse_down(cx.listener(SettingsPanel::down))
            .child(div().absolute().inset_0().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _, w, cx| {
                    cx.stop_propagation();
                    if let Some(offer) = &offer {
                        ui.send(offer, Input::Escape, w, cx)
                    }
                }),
            ))
            .child(menu)
    }
}
/// Only paint survives dismissal. In particular no offer or focus handle
/// outlives the displayed list.
pub(in crate::settings) struct RetiredList {
    fade: Option<motion::Transition<1>>,
    shown: ListFrame,
    items: Vec<OptionFace>,
    scroll: Pixels,
}
impl RetiredList {
    pub(in crate::settings) fn capture(ui: &SettingsPanel, v: &Presentation<'_>) -> Option<Self> {
        Some(Self {
            fade: None,
            shown: ui.list_frame?,
            scroll: ui.menu_scroll.offset().y,
            items: entries(v).into_iter().map(|e| e.face).collect(),
        })
    }

    /// Fade from the opacity last shown, even if opening was interrupted.
    /// Returns false once nothing is left to paint.
    pub(super) fn advance(&mut self, clock: &motion::Clock) -> bool {
        let shown = self.shown.opacity;
        let fade = self
            .fade
            .get_or_insert_with(|| motion::Transition::new([shown], [0.], clock.fade(90., 60.)));
        [self.shown.opacity] = fade.frame(clock);
        fade.moving()
    }

    pub(super) fn paint(&self, style: Appearance, clearance: f32) -> Div {
        let (x, y, width, height) = self.shown.bounds;
        let p = style.palette;
        surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Menu))
            .absolute()
            .left(px(x))
            .top(px(y - clearance))
            .w(px(width))
            .h(px(height))
            .p(px(pell_design::appearance::MENU_INSET))
            .flex()
            .flex_col()
            .overflow_hidden()
            .opacity(self.shown.opacity)
            .occlude()
            .children(self.items.iter().map(|face| {
                line()
                    .relative()
                    .top(self.scroll)
                    .flex_none()
                    .rounded(px(7.))
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .px(px(8.))
                    .h(px(layout::item_height(style.touch)))
                    .when(face.active, |d| d.bg(rgb(p.selected)))
                    .child(face.content(p))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn early_escape_fades_from_the_displayed_list_position_and_opacity() {
        use std::time::{Duration, Instant};
        for (touch, reduced, top) in [
            (false, false, 103.),
            (true, false, 112.),
            (true, true, 100.),
        ] {
            let shown = ListFrame::opening((8., 100., 228., 112.), 0.25, touch, reduced);
            assert_eq!(shown.bounds.1, top);
            let mut list = RetiredList {
                fade: None,
                shown,
                items: vec![],
                scroll: px(0.),
            };
            let start = Instant::now();
            let at = |ms| motion::Clock::new(start + Duration::from_millis(ms), reduced);
            assert!(list.advance(&at(0)));
            assert_eq!(list.shown, shown);
            assert!(list.advance(&at(20)));
            assert_eq!(list.shown.bounds, shown.bounds);
            assert!(list.shown.opacity > 0. && list.shown.opacity < 0.25);
            let end = at(90);
            assert!(!list.advance(&end) && !end.needs_frame());
            assert_eq!(list.shown.opacity, 0.);
        }
    }
    #[test]
    fn counts_selection_has_no_check_in_live_or_retired_faces() {
        let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        let reading = panel.present().navigation[1].destination;
        let page = panel
            .present()
            .offer(Target::Page(reading))
            .expect("reading");
        panel.dispatch(&page, Input::Activate);
        let v = panel.present();
        let row = v.sections[0].groups[0]
            .rows
            .iter()
            .find(|r| matches!(r.control, Control::Menu(_)))
            .expect("counts");
        let open = v.offer(Target::Control(row.id)).expect("counts dropdown");
        panel.dispatch(&open, Input::Activate);
        let v = panel.present();
        let faces: Vec<_> = entries(&v).into_iter().map(|e| e.face).collect();
        assert_eq!(faces.len(), 3);
        assert_eq!(faces.iter().filter(|face| face.selected).count(), 1);
        assert!(faces.iter().all(|face| !face.check));
    }

    #[test]
    fn narrow_and_folded_lists_share_jump_and_do_not_commit_on_tab() {
        let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        panel.set_layout(true, true);
        let selector = panel
            .present()
            .offer(Target::Selector)
            .expect("narrow selector");
        panel.dispatch(&selector, Input::Activate);
        let v = panel.present();
        assert_eq!(jump(&v, "end"), Some(Target::Page(Destination::Changed)));
        let first = v.offer(v.focus).expect("current category");
        panel.dispatch(&first, Input::Escape);
        let v = panel.present();
        let theme = v.sections[0].groups[0].rows[0];
        let target = Target::Control(theme.id);
        assert!(trigger(&v, target));
        let button = v.offer(target).expect("folded theme");
        panel.dispatch(&button, Input::Activate);
        let v = panel.present();
        let dark = jump(&v, "d").expect("dark");
        assert_eq!(Some(dark), jump(&v, "end"));
        let choice = v.offer(dark).expect("offered dark");
        panel.dispatch(&choice, Input::Focus);
        let focused = panel.present().offer(dark).expect("highlighted dark");
        assert_eq!(
            panel.dispatch(&focused, Input::Travel(Travel::Next)),
            Some(Effect::Refresh)
        );
        assert!(panel.present().popup.is_none());
        assert_eq!(panel.dispatch(&focused, Input::Activate), None);
    }

    #[test]
    fn selector_compacts_only_the_visible_changed_option() {
        let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        panel.set_layout(true, false);
        let selector = panel.present().offer(Target::Selector).expect("selector");
        panel.dispatch(&selector, Input::Activate);
        let view = panel.present();
        let changed = Target::Page(Destination::Changed);
        let visible = entries(&view)
            .into_iter()
            .find(|e| e.target == changed)
            .expect("Changed");
        assert_eq!(visible.face.name, labels::CHANGED_SHORT);
        assert_eq!(view.label(changed), Some(labels::CHANGED));
    }
}
