use super::*;

/// A click retains its original offer. A drag belongs only to the initial
/// press that opened the list, through the bubble phase of its release.
#[derive(Default)]
pub(super) enum Pointer {
    #[default]
    Idle,
    Press(Offer),
    Opening {
        origin: gpui::Point<Pixels>,
        layout: Layout,
    },
}
impl Pointer {
    pub fn clear(&mut self) {
        *self = Self::Idle
    }
    pub fn opening(origin: gpui::Point<Pixels>, layout: Layout, touch: bool) -> Self {
        // A sheet may cover its own trigger. Picking requires a new press.
        if layout.sheet(touch) {
            Self::Idle
        } else {
            Self::Opening { origin, layout }
        }
    }
    pub fn click(&mut self, target: Target) -> Option<Offer> {
        match std::mem::take(self) {
            Self::Press(o) if o.target() == target => Some(o),
            _ => None,
        }
    }
    pub fn take_drag(&mut self, position: gpui::Point<Pixels>, current: Layout) -> bool {
        // A regular option click still needs its press in the click callback.
        let Self::Opening { origin, layout } = *self else {
            return false;
        };
        self.clear();
        // Match GPUI's two-pixel drag threshold, excluding pointer jitter.
        layout == current && (position - origin).magnitude() > 2.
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
        self.cancel_press();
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
        self.cancel_press();
        self.hint = None;
        let accepted = sync(&mut self.panel, &mut self.armed, native);
        self.focus_due = accepted || reload;
        cx.notify();
    }
}

pub(super) enum KeyAction {
    Consume,
    Send(Offer, Input),
}

/// Resolve repeats after mapping keys, since an arrow can become a write
/// following a focus change or the removal of a Changed row.
pub(super) fn key_action(
    v: &Presentation<'_>,
    key: &str,
    typing: bool,
    reverse: bool,
    held: bool,
) -> Option<KeyAction> {
    let (offer, input) = if let Some(action) = navigation(v, key) {
        action
    } else {
        let mut dest = v.focus;
        let input = match key {
            "tab" => Input::Travel(if reverse {
                Travel::Previous
            } else {
                Travel::Next
            }),
            "escape" => Input::Escape,
            "up" | "down" if paint::trigger(v, dest) => Input::Activate,
            "down" => Input::Travel(Travel::Down),
            "up" if !typing => Input::Travel(Travel::Up),
            "left" if !typing => Input::Travel(Travel::Left),
            "right" if !typing => Input::Travel(Travel::Right),
            "enter" | "space" if !typing => Input::Activate,
            _ if v.popup.is_some() => {
                dest = paint::jump(v, key)?;
                Input::Focus
            }
            _ => return None,
        };
        (v.offer(dest)?, input)
    };
    let page_travel =
        matches!(offer.target(), Target::Page(_)) && matches!(key, "up" | "down" | "home" | "end");
    if held && matches!(input, Input::Activate | Input::Escape) && !page_travel {
        Some(KeyAction::Consume)
    } else {
        Some(KeyAction::Send(offer, input))
    }
}

fn navigation(v: &Presentation<'_>, key: &str) -> Option<(Offer, Input)> {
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
        let fit = Layout::fit(480., 600.);
        let start = gpui::point(px(100.), px(90.));
        let end = gpui::point(px(100.), px(225.));
        let mut p = Pointer::opening(start, fit, false);
        p.clear(); // released over the trigger
        assert!(!p.take_drag(end, fit));
        p = Pointer::Press(option.clone());
        p.clear(); // fresh down on padding, even if the previous up was lost
        assert!(p.click(target).is_none());
        assert_ne!(panel.present().selected, Destination::Changed);
        assert!(!p.take_drag(end, fit));
        for position in [start, gpui::point(px(101.), px(91.))] {
            p = Pointer::opening(start, fit, false);
            assert!(!p.take_drag(position, fit));
            assert!(!p.take_drag(end, fit));
        }
        p = Pointer::opening(start, fit, false);
        assert!(!p.take_drag(end, Layout::fit(480., 550.)));
        assert!(!p.take_drag(end, fit));
        p = Pointer::opening(start, fit, false);
        assert!(p.take_drag(end, fit));
        panel.dispatch(&option, Input::Activate);
        assert_eq!(panel.present().selected, Destination::Changed);
        assert!(!p.take_drag(end, fit));
    }

    #[test]
    fn counts_sheet_covering_trigger_requires_a_separate_click() {
        use pell_views::preferences::StatusCounts;
        let values = Settings {
            status_counts: StatusCounts::Hidden,
            ..Default::default()
        };
        let mut panel = Panel::new(Catalog::new(values, Access::Editable));
        let page = panel
            .present()
            .offer(Target::Page(Destination::Changed))
            .expect("Changed");
        panel.dispatch(&page, Input::Activate);
        panel.set_layout(true, true);
        let v = panel.present();
        let row = v.sections[0].groups[0].rows[0];
        let Control::Menu(opts) = &row.control else {
            panic!("counts menu")
        };
        let target = Target::Choice(row.id, opts[0].id);
        let button = v.offer(Target::Control(row.id)).expect("counts");
        panel.dispatch(&button, Input::Activate);
        let option = panel.present().offer(target).expect("words and characters");
        let fit = Layout::fit(320., 450.);
        let (_, top, _, _) = layout::menu(fit, None, 3, true);
        let start = gpui::point(px(220.), px(top + 28.));
        for release in [start, gpui::point(px(220.), px(top + 74.))] {
            let mut p = Pointer::opening(start, fit, true);
            assert!(!p.take_drag(release, fit));
            assert!(p.click(target).is_none());
        }
        let mut stale = Pointer::Press(option);
        panel.resized();
        let stale_click = stale.click(target).expect("old press");
        assert_eq!(panel.dispatch(&stale_click, Input::Activate), None);
        let fresh = panel.present().offer(target).expect("resized choice");
        let mut p = Pointer::Press(fresh);
        assert!(!p.take_drag(start, fit));
        let click = p.click(target).expect("separate click");
        assert!(
            matches!(panel.dispatch(&click,Input::Activate),Some(Effect::Propose(s)) if s.status_counts==StatusCounts::WordsAndCharacters)
        );
        assert!(p.click(target).is_none());
    }

    fn key<'a>(panel: &'a mut Panel, name: &str, held: bool) -> Option<Effect<'a, Settings>> {
        let v = panel.present();
        match key_action(&v, name, v.focus == Target::Search, false, held).expect("handled key") {
            KeyAction::Consume => None,
            KeyAction::Send(o, input) => panel.dispatch(&o, input),
        }
    }

    #[test]
    fn down_from_search_cannot_repeat_into_a_theme_change() {
        use pell_views::preferences::ThemeChoice;
        let mut p = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        assert_eq!(key(&mut p, "down", false), Some(Effect::Refresh));
        let theme = p.present().focus;
        assert!(matches!(theme, Target::Choice(..)));
        for held in [
            "down", "right", "up", "left", "home", "end", "enter", "space",
        ] {
            assert_eq!(key(&mut p, held, true), None);
        }
        assert_eq!(p.present().focus, theme);
        assert!(
            matches!(key(&mut p,"down",false),Some(Effect::Propose(s)) if s.theme==ThemeChoice::Light)
        );
    }

    #[test]
    fn held_left_cannot_follow_a_removed_theme_into_contrast() {
        use pell_views::preferences::{ContrastChoice, ThemeChoice};
        let values = Settings {
            theme: ThemeChoice::Light,
            contrast: ContrastChoice::AlwaysOn,
            ..Default::default()
        };
        let mut p = Panel::new(Catalog::new(values, Access::Editable));
        let page = p
            .present()
            .offer(Target::Page(Destination::Changed))
            .expect("Changed");
        p.dispatch(&page, Input::Activate);
        assert_eq!(key(&mut p, "right", false), Some(Effect::Refresh));
        let contrast = p.present().sections[0].groups[0].rows[1].id;
        let Some(Effect::Propose(next)) = key(&mut p, "left", false) else {
            panic!("theme proposal")
        };
        let next = *next;
        assert_eq!(next.theme, ThemeChoice::FollowSystem);
        assert_eq!(next.contrast, ContrastChoice::AlwaysOn);
        p.replace_pending(Catalog::new(values, Access::ReadOnly));
        p.replace(Catalog::new(next, Access::Editable));
        let focused = p.present().focus;
        assert!(matches!(focused,Target::Choice(id,_) if id==contrast));
        assert_eq!(key(&mut p, "left", true), None);
        assert_eq!(p.present().focus, focused);
        assert!(
            matches!(key(&mut p,"left",false),Some(Effect::Propose(s)) if s.contrast==ContrastChoice::FollowSystem)
        );
    }

    #[test]
    fn page_keys_select_and_segment_arrows_propose() {
        let mut p = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        let v = p.present();
        let first = v.offer(Target::Page(v.selected)).expect("first");
        p.dispatch(&first, Input::Focus);
        for key in ["end", "home", "right"] {
            let action = key_action(&p.present(), key, false, false, true).expect("navigation");
            let KeyAction::Send(o, input) = action else {
                panic!("safe navigation repeats")
            };
            p.dispatch(&o, input);
            if key == "end" {
                assert_eq!(p.present().selected, Destination::Changed);
            }
        }
        assert!(matches!(key(&mut p, "down", false),
            Some(Effect::Propose(s)) if s.theme == pell_views::preferences::ThemeChoice::Light));
    }
}
