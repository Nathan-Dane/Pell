use super::{
    Action, Arc, Cow, Destination, Effect, Event, Navigation, Offer, Panel, Presentation, RowId,
    Section, Stop, Target, Travel, en,
};
use Target::*;

impl<'a> Stop<'a> {
    fn named(target: Target, label: impl Into<Cow<'a, str>>) -> Self {
        Self {
            target,
            label: label.into(),
            action: None,
            primary: false,
        }
    }

    fn bound(target: Target, action: &'a Action) -> Self {
        Self {
            action: Some(action),
            ..Self::named(target, action.accessible_name.as_str())
        }
    }

    fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
}

pub(super) fn stops<'a, T>(
    panel: &Panel<T>,
    navigation: &[Navigation],
    sections: &[Section<'a>],
    reset_all: bool,
) -> Vec<Stop<'a>> {
    let mut stops = vec![Stop::named(Search, en::SEARCH)];
    if !panel.query.is_empty() {
        stops.push(Stop::named(Clear, en::CLEAR));
    }
    if panel.narrow && panel.popup != Some(Selector) {
        stops.push(Stop::named(Selector, en::PAGE));
    } else {
        if panel.narrow {
            stops.clear();
        }
        stops.extend(
            navigation
                .iter()
                .map(|n| Stop::named(Page(n.destination), n.name)),
        );
        if panel.narrow {
            return stops;
        }
    }
    for row in sections
        .iter()
        .flat_map(|s| &s.groups)
        .flat_map(|g| &g.rows)
    {
        let id = row.id;
        if row.unavailable.is_some() {
            continue;
        }
        if let Some(reset) = &row.reset {
            stops.push(Stop::bound(Reset(id), reset));
        }
        match &row.control {
            super::Control::Choice(options) | super::Control::Menu(options) => {
                let menu = row.control.is_menu(panel.folded);
                if menu && panel.popup != Some(Control(id)) {
                    if options
                        .iter()
                        .any(|o| o.select.is_some() && o.unavailable.is_none())
                        && let Some(current) = options.iter().find(|o| o.selected)
                    {
                        stops.push(
                            Stop::named(Control(id), en::select(row.name, current.label)).primary(),
                        );
                    }
                    continue;
                }
                if menu {
                    stops.clear();
                }
                for option in options {
                    let target = Choice(id, option.id);
                    if option.selected {
                        stops.push(
                            Stop::named(target, en::select(row.name, option.label)).primary(),
                        );
                    } else if option.unavailable.is_none()
                        && let Some(action) = &option.select
                    {
                        stops.push(Stop::bound(target, action));
                    }
                }
                if menu {
                    return stops;
                }
            }
            super::Control::Switch { toggle, .. }
            | super::Control::Description { action: toggle, .. } => {
                if let Some(action) = toggle {
                    stops.push(Stop::bound(Control(id), action).primary());
                }
            }
            super::Control::Stepper {
                decrease, increase, ..
            } => {
                if let Some(action) = decrease {
                    stops.push(Stop::bound(Decrease(id), action).primary());
                }
                if let Some(action) = increase {
                    let stop = Stop::bound(Increase(id), action);
                    stops.push(if decrease.is_none() {
                        stop.primary()
                    } else {
                        stop
                    });
                }
            }
        }
    }
    if reset_all {
        stops.push(Stop::named(ResetAll, en::RESET_ALL));
    }
    stops.push(Stop::named(Close, en::CLOSE));
    if panel.catalog.reload {
        stops.push(Stop::named(Reload, en::RELOAD));
    }
    stops
}

impl Target {
    pub(super) fn row(self) -> Option<RowId> {
        match self {
            Choice(id, _) | Control(id) | Decrease(id) | Increase(id) | Reset(id) => Some(id),
            _ => None,
        }
    }
}

impl Presentation<'_> {
    // Retain a place for reset-only rows without making Reset the default
    // action for keyboard travel from search.
    pub(super) fn row_stops(&self) -> impl DoubleEndedIterator<Item = Target> + '_ {
        self.stops
            .chunk_by(|a, b| a.target.row() == b.target.row())
            .filter_map(|row| {
                row.iter()
                    .find(|s| s.primary)
                    .or_else(|| row.iter().find(|s| matches!(s.target, Reset(_))))
                    .map(|s| s.target)
            })
    }

    pub fn first_primary(&self) -> Option<Target> {
        self.stops.iter().find(|s| s.primary).map(|s| s.target)
    }

    pub fn primary(&self, id: RowId) -> Option<Target> {
        self.stops
            .iter()
            .find(|s| s.primary && s.target.row() == Some(id))
            .map(|s| s.target)
    }

    fn travel(&self, direction: Travel) -> Option<Target> {
        use Travel::*;
        let current = self.focus;
        let menu = matches!(self.popup, Some(Selector | Control(_)));
        if current == Search && direction == Down {
            return if self.query.trim().is_empty() {
                Some(if self.narrow {
                    Selector
                } else {
                    Page(self.selected)
                })
            } else {
                self.first_primary()
            };
        }
        let tab = matches!(direction, Next | Previous);
        let horizontal = matches!(direction, Left | Right);
        let candidates: Vec<_> = self
            .stops
            .iter()
            .filter(|s| {
                if menu {
                    return !horizontal;
                }
                if horizontal {
                    return current.row().is_some()
                        && current.row() == s.target.row()
                        && matches!(s.target, Choice(..) | Increase(_) | Decrease(_));
                }
                if !tab && matches!(current, Page(_)) {
                    return matches!(s.target, Page(_));
                }
                if !tab && matches!(current, Search | Selector) {
                    return false;
                }
                match s.target {
                    Page(dest) => {
                        tab && dest
                            == match current {
                                Page(id) => id,
                                _ => self.selected,
                            }
                    }
                    Choice(..) | Decrease(_) | Increase(_)
                        if current.row() == s.target.row()
                            && matches!(current, Choice(..) | Decrease(_) | Increase(_)) =>
                    {
                        current == s.target
                    }
                    Choice(..) | Decrease(_) | Increase(_) => s.primary,
                    _ => tab || !matches!(s.target, Search | Clear | Selector | Close | Reload),
                }
            })
            .map(|s| s.target)
            .collect();
        let index = candidates.iter().position(|t| *t == current)?;
        let len = candidates.len();
        let next = if matches!(direction, Previous | Up | Left) {
            (index + len - 1) % len
        } else {
            (index + 1) % len
        };
        Some(candidates[next])
    }
}

impl<T> Panel<T> {
    /// Dispatch on the original displayed offer. Any accepted event retires
    /// that frame, even when navigation later returns to identical content.
    pub fn dispatch(&mut self, offer: &Offer, event: Event) -> Option<Effect<'_, T>> {
        if !Arc::ptr_eq(&offer.generation, &self.generation) {
            return None;
        }
        let view = self.present();
        let target = offer.target;
        let stop = view.stops.iter().find(|s| s.target == target)?;
        let mut effect = Effect::Refresh;
        let mut focus = target;
        let mut popup = self.popup;
        let mut proposal = None;
        let mut keep_focus = false;
        let mut change_focus = None;
        match event {
            Event::Focus if target == self.focus => keep_focus = true,
            Event::Focus => {}
            Event::Travel(direction) if target == self.focus => {
                if matches!(direction, Travel::Next | Travel::Previous)
                    && let Some(owner) = popup.take()
                {
                    self.popup = None;
                    self.focus = owner;
                    focus = self.present().travel(direction).unwrap_or(owner);
                } else {
                    focus = view.travel(direction)?;
                }
            }
            Event::Escape if target == self.focus => {
                if let Some(owner) = popup.take() {
                    focus = owner;
                } else if !self.query.is_empty() {
                    self.query.clear();
                    focus = Search;
                    effect = Effect::ScrollToTop;
                } else {
                    effect = Effect::Close;
                }
            }
            Event::Search(query) if target == Search => {
                self.query = query;
                popup = None;
                effect = Effect::ScrollToTop;
            }
            Event::Activate => match target {
                Close => effect = Effect::Close,
                Reload => effect = Effect::Reload,
                Clear => {
                    self.query.clear();
                    focus = Search;
                    effect = Effect::ScrollToTop;
                }
                Selector => {
                    popup = Some(Selector);
                    focus = Page(self.selected);
                }
                Page(dest) => {
                    self.selected = dest;
                    self.query.clear();
                    popup = None;
                    focus = self.page_focus();
                    effect = Effect::ScrollToTop;
                }
                Control(id) if stop.action.is_none() => {
                    popup = Some(target);
                    focus = view.row(id).and_then(|r| match &r.control {
                        super::Control::Choice(options) | super::Control::Menu(options) => options
                            .iter()
                            .find(|o| o.selected)
                            .map(|o| Choice(id, o.id)),
                        _ => None,
                    })?;
                }
                ResetAll => effect = Effect::ResetAll,
                _ => {
                    if let Some(Control(id)) = popup.take() {
                        focus = Control(id);
                    }
                    // Keep Reset itself focused until replacement. Choosing a
                    // direction now would turn Reset into a repeated step.
                    if let Some(action) = stop.action {
                        // A direct choice or toggle can also remove a Changed row.
                        if matches!(target, Reset(_))
                            || (view.selected == Destination::Changed
                                && view.query.trim().is_empty()
                                && matches!(target, Choice(..) | Control(_)))
                        {
                            change_focus = view.row_focus(action.intent.row());
                        }
                        proposal = Some(action.intent.clone());
                    } else if !matches!(target, Choice(..)) {
                        return None;
                    }
                }
            },
            _ => return None,
        }
        if !keep_focus {
            self.pending_destination = None;
            self.pending_reload_focus = false;
            self.change_focus = change_focus;
        }
        self.focus = focus;
        self.popup = popup;
        self.generation = Arc::new(());
        if let Some(intent) = proposal {
            return self.catalog.resolve(&intent).map(Effect::Propose);
        }
        Some(effect)
    }
}
