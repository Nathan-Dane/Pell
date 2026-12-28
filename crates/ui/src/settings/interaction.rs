use super::*;

/// A click retains its original offer. A drag belongs only to the initial
/// press that opened the list, through the bubble phase of its release.
#[derive(Default)]
pub(super) struct Pointer {
    pub press: Option<Offer>,
    pub opening: bool,
}
impl Pointer {
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    pub fn click(&mut self, target: Target) -> Option<Offer> {
        self.press.take().filter(|o| o.target() == target)
    }
    pub fn take_drag(&mut self) -> bool {
        std::mem::take(&mut self.opening)
    }
}

fn sync(panel: &mut Panel, armed: &mut bool, native: Option<Target>) -> bool {
    if native != Some(Target::ResetAll) {
        *armed = false;
    }
    let Some(t) = native else { return false };
    let v = panel.present();
    let Some(o) = v.offer(t) else {
        *armed = false;
        return false;
    };
    if t == v.focus {
        return true;
    }
    *armed = false;
    panel.dispatch(&o, Input::Focus).is_some()
}

impl SettingsPanel {
    pub(super) fn down(
        &mut self,
        _: &gpui::MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer.clear();
        if std::mem::take(&mut self.cue) {
            self.hint = None;
            cx.notify()
        }
    }

    pub(super) fn release(
        &mut self,
        e: &gpui::MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.button == MouseButton::Left {
            // Let the option consume this release first, including press-drag-release.
            cx.defer_in(w, |ui, _, _| ui.pointer.clear());
        }
    }

    pub(super) fn watch_handles(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let handles = self.handles.borrow();
        for (t, h) in &handles[self.watched..] {
            cx.on_focus(h, w, Self::native_focus).detach();
            if *t == Target::ResetAll {
                cx.on_blur(h, w, |ui, _, cx| {
                    if std::mem::take(&mut ui.armed) {
                        ui.panel.resized();
                        ui.pointer.clear();
                        cx.notify()
                    }
                })
                .detach();
            }
        }
        self.watched = handles.len();
    }

    pub(super) fn handle_reset_focused(&self, w: &Window) -> bool {
        self.handles
            .borrow()
            .iter()
            .any(|(t, h)| *t == Target::ResetAll && h.is_focused(w))
    }

    pub(super) fn focus_matches(&self, w: &Window, cx: &Context<Self>) -> bool {
        if self.on_reload {
            return self.reload.is_focused(w);
        }
        self.handle(self.panel.present().focus, cx).is_focused(w)
    }

    pub(super) fn native_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing.is_some() || self.focus_matches(w, cx) {
            return;
        }
        let reload = self.reload.is_focused(w) && self.state.failure.is_some();
        let native = if self.search.read(cx).focus().is_focused(w) {
            Some(Target::Search)
        } else {
            self.handles
                .borrow()
                .iter()
                .find(|(_, h)| h.is_focused(w))
                .map(|(t, _)| *t)
        };
        self.on_reload = reload;
        self.pointer.clear();
        self.hint = None;
        let accepted = sync(&mut self.panel, &mut self.armed, native);
        self.focus_due = accepted || reload;
        cx.notify();
    }
}

pub(super) fn navigation(v: &Presentation<'_>, key: &str) -> Option<(Offer, Input)> {
    if v.popup.is_some() {
        return None;
    }
    let rows = || {
        v.sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.rows)
    };
    if matches!(
        (v.focus, key),
        (Target::Search, "down") | (Target::Page(_), "right")
    ) {
        return rows().find_map(|r| {
            let t = match &r.control {
                Control::Choice(opts) if !v.is_menu(r) => {
                    Target::Choice(r.id, opts.iter().find(|o| o.selected)?.id)
                }
                _ => Target::Control(r.id),
            };
            v.offer(t).map(|o| (o, Input::Focus))
        });
    }
    let target = match v.focus {
        Target::Page(dest) => {
            let i = v.navigation.iter().position(|n| n.destination == dest)?;
            let next = match key {
                "home" => 0,
                "end" => v.navigation.len() - 1,
                "up" => i.saturating_sub(1),
                "down" => (i + 1).min(v.navigation.len() - 1),
                _ => return None,
            };
            Target::Page(v.navigation[next].destination)
        }
        Target::Choice(id, option) => {
            let row = rows().find(|r| r.id == id)?;
            let Control::Choice(opts) = &row.control else {
                return None;
            };
            let i = opts.iter().position(|o| o.id == option)?;
            let next = match key {
                "home" => 0,
                "end" => opts.len() - 1,
                "up" | "left" => (i + opts.len() - 1) % opts.len(),
                "down" | "right" => (i + 1) % opts.len(),
                _ => return None,
            };
            Target::Choice(id, opts[next].id)
        }
        _ => return None,
    };
    v.offer(target).map(|o| (o, Input::Activate))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaving_confirmation_for_close_retires_the_armed_offer() {
        let settings = Settings {
            folders_first: true,
            status_counts: pell_views::preferences::StatusCounts::Hidden,
            ..Default::default()
        };
        let mut panel = Panel::new(Catalog::new(settings, Access::Editable));
        let page = panel
            .present()
            .offer(Target::Page(Destination::Changed))
            .expect("Changed");
        panel.dispatch(&page, Input::Activate);
        let reset = panel
            .present()
            .offer(Target::ResetAll)
            .expect("two changes");
        let mut armed = panel.dispatch(&reset, Input::Activate) == Some(Effect::ResetAll);
        assert!(armed);
        let old = panel.present().offer(Target::ResetAll).expect("armed");
        assert!(sync(&mut panel, &mut armed, Some(Target::Close)));
        assert!(!armed);
        assert_eq!(panel.dispatch(&old, Input::Activate), None);
        let v = panel.present();
        assert_eq!(v.focus, Target::Close);
        let close = v.offer(v.focus).expect("native close");
        assert_eq!(panel.dispatch(&close, Input::Activate), Some(Effect::Close));
    }
    #[test]
    fn opening_release_then_padding_press_cannot_choose_an_option() {
        let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        panel.set_layout(true, true);
        let selector = panel.present().offer(Target::Selector).expect("selector");
        panel.dispatch(&selector, Input::Activate);
        let target = Target::Page(Destination::Changed);
        let option = panel.present().offer(target).expect("Changed option");
        let mut p = Pointer {
            opening: true,
            press: None,
        };
        p.clear(); // released over the trigger
        assert!(!p.take_drag());
        p.press = Some(option.clone());
        p.clear(); // fresh down on padding, even if the previous up was lost
        assert!(p.click(target).is_none());
        assert_ne!(panel.present().selected, Destination::Changed);
        assert!(!p.take_drag());
        assert!(p.press.is_none());
        p.opening = true;
        assert!(p.take_drag());
        panel.dispatch(&option, Input::Activate);
        assert_eq!(panel.present().selected, Destination::Changed);
        assert!(!p.take_drag());
    }
    #[test]
    fn page_keys_select_and_segment_arrows_propose() {
        let mut p = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        let v = p.present();
        let first = v.offer(Target::Page(v.selected)).expect("first");
        p.dispatch(&first, Input::Focus);
        for key in ["end", "home", "right"] {
            let (o, input) = navigation(&p.present(), key).expect("navigation");
            p.dispatch(&o, input);
            if key == "end" {
                assert_eq!(p.present().selected, Destination::Changed);
            }
        }
        let (o, input) = navigation(&p.present(), "down").expect("next theme");
        assert!(
            matches!(p.dispatch(&o,input),Some(Effect::Propose(s)) if s.theme==pell_views::preferences::ThemeChoice::Light)
        );
    }
}
