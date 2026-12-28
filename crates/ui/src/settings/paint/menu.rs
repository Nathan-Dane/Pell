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
        Some(Target::Control(id)) => v
            .sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.rows)
            .find(|r| r.id == id)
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

impl Frame<'_> {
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
            .when(self.view.offer(t).is_some(), |b| {
                b.aria_expanded(false).when(t == Target::Selector, |b| {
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
                    move |bounds, _, _| {
                        let mut anchors = slot.borrow_mut();
                        anchors.retain(|(target, _)| *target != t);
                        anchors.push((t, bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }
    pub(super) fn list(&self, w: &Window, cx: &Context<SettingsPanel>) -> Div {
        let items = options(&self.view);
        let touch = self.ui.style.touch;
        let (x, y, width, height) = self.fit.menu(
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
        let mut menu = modal::menu_card("settings-menu", self.p)
            .absolute()
            .left(px(x))
            .top(px(y - 44.
                + if self.ui.style.reduced_motion {
                    0.
                } else {
                    (1. - t) * if touch { 16. } else { 4. }
                }))
            .w(px(width))
            .h(px(height))
            .occlude()
            .capture_any_mouse_down(cx.listener(SettingsPanel::down))
            .role(Role::ListBox)
            .aria_label(
                self.view
                    .sections
                    .iter()
                    .flat_map(|s| &s.groups)
                    .flat_map(|g| &g.rows)
                    .find(|r| self.view.popup == Some(Target::Control(r.id)))
                    .map_or(labels::PAGE, |r| r.name),
            )
            .track_scroll(&self.ui.menu_scroll)
            .opacity(t);
        for (i, (target, name, selected)) in items.into_iter().enumerate() {
            let active = self.view.focus == target;
            if active && self.ui.focus_due {
                self.ui.menu_scroll.scroll_to_item(i)
            }
            let choice = self.view.offer(target).expect("enabled menu choice");
            menu = menu.child(
                self.button(target, cx)
                    .role(Role::ListBoxOption)
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |ui, e: &gpui::MouseUpEvent, w, cx| {
                            if ui.pointer.take_drag(e.position, Layout::current(w)) {
                                ui.send(&choice, Input::Activate, w, cx)
                            }
                        }),
                    )
                    .aria_selected(selected)
                    .justify_between()
                    .px(px(8.))
                    .flex_none()
                    .h(px(if touch { 46. } else { 34. }))
                    .when(active, |b| b.bg(rgb(self.p.selected)))
                    .hover(|b| b.bg(rgb(self.p.hover)))
                    .when_some(
                        if let Target::Page(dest) = target {
                            Some(category_icon(dest, i))
                        } else {
                            None
                        },
                        |b, i| b.child(icon::lead(i, self.p.quiet)),
                    )
                    .child(div().flex_1().child(name))
                    .when(selected, |b| b.child(controls::check(self.p))),
            );
        }
        let offer = self
            .view
            .offer(self.view.focus)
            .expect("open list has focus");
        div()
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
    bounds: (f32, f32, f32, f32),
    items: Vec<(&'static str, bool)>,
}
impl RetiredList {
    pub(in crate::settings) fn capture(
        ui: &SettingsPanel,
        v: &Presentation<'_>,
        owner: Target,
    ) -> Option<Self> {
        let items = options(v);
        let anchor = ui
            .anchors
            .borrow()
            .iter()
            .find(|(t, _)| *t == owner)
            .map(|(_, b)| *b);
        let bounds = ui.layout?.menu(anchor, items.len(), ui.style.touch);
        Some(Self {
            start: Instant::now(),
            bounds,
            items: items
                .into_iter()
                .map(|(_, label, on)| (label, on))
                .collect(),
        })
    }
    pub(super) fn paint(&self, w: &Window, style: Appearance) -> Option<Div> {
        let t = progress(self.start, if style.reduced_motion { 60. } else { 90. }, w);
        if t >= 1. {
            return None;
        }
        let (x, y, width, height) = self.bounds;
        let p = style.palette;
        Some(
            surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Menu))
                .absolute()
                .left(px(x))
                .top(px(y - 44.))
                .w(px(width))
                .h(px(height))
                .p(px(8.))
                .overflow_hidden()
                .opacity(1. - t)
                .children(self.items.iter().map(|&(name, on)| {
                    line()
                        .justify_between()
                        .px(px(8.))
                        .h(px(if style.touch { 46. } else { 34. }))
                        .child(gpui::Text::new_inaccessible(name.into()))
                        .when(on, |d| d.child(controls::check(p)))
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
