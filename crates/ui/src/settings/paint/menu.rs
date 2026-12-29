use super::*;
pub(in crate::settings) fn trigger(view: &Presentation<'_>, t: Target) -> bool {
    t == Target::Selector
        || view
            .sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.rows)
            .any(|row| t == Target::Control(row.id) && view.is_menu(row))
}
fn popup_row<'a>(v: &'a Presentation<'_>) -> Option<&'a Row> {
    v.sections
        .iter()
        .flat_map(|s| &s.groups)
        .flat_map(|g| &g.rows)
        .copied()
        .find(|r| v.popup == Some(Target::Control(r.id)))
}

#[derive(Clone, Copy)]
struct OptionFace {
    name: &'static str,
    icon: Option<Icon>,
    selected: bool,
    active: bool,
    check: bool,
}

impl OptionFace {
    fn new(
        v: &Presentation<'_>,
        index: usize,
        (target, name, selected): (Target, &'static str, bool),
    ) -> Self {
        // Counts is the dedicated menu. Folded segments and the page picker
        // keep their usual selection marks.
        let counts = popup_row(v).is_some_and(|r| matches!(r.control, Control::Menu(_)));
        Self {
            name,
            selected,
            active: v.focus == target,
            check: selected && !counts,
            icon: if let Target::Page(dest) = target {
                Some(category_icon(dest, index))
            } else {
                None
            },
        }
    }

    fn content(self, p: Palette) -> Div {
        line()
            .flex_1()
            .when(self.selected && !self.check, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.accent))
            })
            .when_some(self.icon, |b, i| b.child(icon::lead(i, p.quiet)))
            .child(
                div()
                    .flex_1()
                    .child(gpui::Text::new_inaccessible(self.name.into())),
            )
            .when(self.check, |b| b.child(controls::check(p)))
    }
}

fn options(v: &Presentation<'_>) -> Vec<(Target, &'static str, bool)> {
    match v.popup {
        Some(Target::Selector) => v
            .navigation
            .iter()
            .map(|n| {
                (
                    Target::Page(n.destination),
                    accessibility::compact(n.destination, n.name),
                    n.destination == v.selected,
                )
            })
            .collect(),
        Some(Target::Control(id)) => popup_row(v)
            .and_then(|r| match &r.control {
                Control::Menu(opts) | Control::Choice(opts) => Some(
                    opts.iter()
                        .map(|c| (Target::Choice(id, c.id), c.label, c.selected))
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default(),
        _ => vec![],
    }
}
pub(in crate::settings) fn jump(v: &Presentation<'_>, key: &str) -> Option<Target> {
    let items = options(v);
    let current = items.iter().position(|i| i.0 == v.focus)?;
    let entry = match key {
        "home" | "pageup" => items.first(),
        "end" | "pagedown" => items.last(),
        _ if key.chars().count() == 1 => items
            .iter()
            .cycle()
            .skip(current + 1)
            .take(items.len())
            .find(|i| i.1.to_lowercase().starts_with(&key.to_lowercase())),
        _ => None,
    };
    entry.map(|i| i.0)
}

// Retain the geometry actually shown, even if dismissal interrupts opening.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::settings) struct ListFrame {
    bounds: (f32, f32, f32, f32),
    opacity: f32,
}

impl ListFrame {
    fn opening(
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

    fn fading(self, t: f32) -> Self {
        Self {
            opacity: self.opacity * (1. - t),
            ..self
        }
    }
}

impl Frame<'_> {
    // When the list opens, the trigger is hidden with the rest of the card.
    // Expose Collapse on the visible list and use the same offer as Escape.
    fn disclosure(
        &self,
        face: Stateful<Div>,
        offer: Offer,
        expanded: bool,
        cx: &Context<SettingsPanel>,
    ) -> Stateful<Div> {
        use gpui::accesskit::Action;
        let owner = cx.weak_entity();
        let fit = self.fit;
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

    pub(super) fn dropdown(
        &self,
        t: Target,
        label: &'static str,
        width: f32,
        cx: &Context<SettingsPanel>,
    ) -> Div {
        let b = self
            .button(t, cx)
            .relative()
            .w_full()
            .justify_between()
            .px(px(if label.is_empty() { 0. } else { 7. }))
            .when(t != Target::Selector, |b| b.bg(rgb(self.p.hover)))
            .when_some(self.view.offer(t), |b, offer| {
                self.disclosure(b, offer, false, cx)
                    .when(t == Target::Selector, |b| {
                        b.aria_description(self.view.title)
                    })
            })
            .when_some(
                self.view
                    .sections
                    .iter()
                    .flat_map(|s| &s.groups)
                    .flat_map(|g| &g.rows)
                    .find(|row| t == Target::Control(row.id))
                    .and_then(|r| r.unavailable.or(r.help)),
                |b, h| b.aria_description(h),
            )
            .child(div().min_w_0().py(px(4.)).child(label))
            .child(icon::lead(Icon::ChevronDown, self.p.quiet));
        let slot = self.ui.anchors.clone();
        let open = self.view.popup == Some(t);
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .rounded(px(8.))
            .when(self.high_contrast(), |b| {
                b.border_1().border_color(rgb(self.p.ink))
            })
            .child(b)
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
    pub(super) fn list(&self, w: &Window, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let items = options(&self.view);
        let touch = self.ui.style.touch;
        let bounds = layout::menu(
            self.fit,
            self.ui
                .anchors
                .borrow()
                .iter()
                .find(|(t, _)| Some(*t) == self.view.popup)
                .map(|(_, b)| *b),
            items.len(),
            touch,
        );
        let t = self.ui.list.map_or(1., |s| {
            progress(
                s,
                if self.ui.style.reduced_motion {
                    80.
                } else {
                    150.
                },
                w,
            )
        });
        let shown = ListFrame::opening(bounds, t, touch, self.ui.style.reduced_motion);
        self.ui.list_frame.set(Some(shown));
        let (x, y, width, height) = shown.bounds;
        let clearance = self.fit.clearance;
        let mut menu = modal::menu_card("settings-menu", self.p)
            .absolute()
            .left(px(x))
            .top(px(y - clearance))
            .w(px(width))
            .h(px(height))
            .occlude()
            .capture_any_mouse_down(cx.listener(SettingsPanel::down))
            .role(Role::ListBox)
            .aria_label(popup_row(&self.view).map_or(labels::PAGE, |r| r.name))
            .track_scroll(&self.ui.menu_scroll)
            .opacity(shown.opacity);
        for (i, (target, name, selected)) in items.into_iter().enumerate() {
            let face = OptionFace::new(&self.view, i, (target, name, selected));
            if face.active && self.ui.focus_due {
                self.ui.menu_scroll.scroll_to_item(i)
            }
            let choice = self.view.offer(target).expect("enabled menu choice");
            menu = menu.child(
                self.button(target, cx)
                    .role(Role::ListBoxOption)
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |ui, e: &gpui::MouseUpEvent, w, cx| {
                            if ui
                                .pointer
                                .take_drag(e.position, shell::layout(w, ui.style.caption))
                            {
                                ui.send(&choice, Input::Activate, w, cx)
                            }
                        }),
                    )
                    .aria_selected(selected)
                    .px(px(8.))
                    .flex_none()
                    .h(px(layout::item_height(touch)))
                    .when(face.active, |b| b.bg(rgb(self.p.selected)))
                    .hover(|b| b.bg(rgb(self.p.hover)))
                    .child(face.content(self.p)),
            );
        }
        let offer = self
            .view
            .offer(self.view.focus)
            .expect("open list has focus");
        let menu = self.disclosure(menu, offer.clone(), true, cx);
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
                    ui.send(&offer, Input::Escape, w, cx)
                }),
            ))
            .child(menu)
    }
}
/// Only paint survives dismissal. In particular no offer or focus handle
/// outlives the displayed list.
pub(in crate::settings) struct RetiredList {
    start: Instant,
    shown: ListFrame,
    items: Vec<OptionFace>,
    scroll: Pixels,
}
impl RetiredList {
    pub(in crate::settings) fn capture(ui: &SettingsPanel, v: &Presentation<'_>) -> Option<Self> {
        let shown = ui.list_frame.get()?;
        let items = options(v);
        Some(Self {
            start: Instant::now(),
            shown,
            scroll: ui.menu_scroll.offset().y,
            items: items
                .into_iter()
                .enumerate()
                .map(|(i, item)| OptionFace::new(v, i, item))
                .collect(),
        })
    }
    pub(super) fn paint(&self, w: &Window, style: Appearance, clearance: f32) -> Option<Div> {
        let t = progress(self.start, if style.reduced_motion { 60. } else { 90. }, w);
        if t >= 1. {
            return None;
        }
        let frame = self.shown.fading(t);
        let (x, y, width, height) = frame.bounds;
        let p = style.palette;
        Some(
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
                .opacity(frame.opacity)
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
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn early_escape_fades_from_the_displayed_list_position_and_opacity() {
        for (touch, reduced, top) in [
            (false, false, 103.),
            (true, false, 112.),
            (true, true, 100.),
        ] {
            let shown = ListFrame::opening((8., 100., 228., 112.), 0.25, touch, reduced);
            assert_eq!(shown.bounds.1, top);
            assert_eq!(shown.fading(0.), shown);
            assert_eq!(shown.fading(0.5).bounds, shown.bounds);
            assert_eq!(shown.fading(0.5).opacity, 0.125);
            assert_eq!(shown.fading(1.).opacity, 0.);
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
        let faces: Vec<_> = options(&v)
            .into_iter()
            .enumerate()
            .map(|(i, item)| OptionFace::new(&v, i, item))
            .collect();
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
        let (_, visible, _) = options(&view)
            .into_iter()
            .find(|(t, _, _)| *t == changed)
            .expect("Changed");
        assert_eq!(visible, labels::CHANGED_SHORT);
        assert_eq!(view.label(changed), Some(labels::CHANGED));
    }
}
