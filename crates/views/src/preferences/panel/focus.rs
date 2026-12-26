use super::{
    Arc, Effect, Event, Navigation, Offer, Panel, Presentation, RowId, Section, Stop, Target,
    Travel,
};
use Target::*;

impl<'a> Stop<'a> {
    fn plain(target: Target) -> Self {
        Self {
            target,
            action: None,
            primary: false,
        }
    }
}

pub(super) fn stops<'a, T>(
    panel: &Panel<T>,
    navigation: &[Navigation],
    sections: &[Section<'a>],
    reset_all: bool,
) -> Vec<Stop<'a>> {
    let mut stops = vec![Stop::plain(Search)];
    if !panel.query.is_empty() {
        stops.push(Stop::plain(Clear));
    }
    if panel.narrow && panel.popup != Some(Selector) {
        stops.push(Stop::plain(Selector));
    } else {
        if panel.narrow {
            stops.clear();
        }
        stops.extend(navigation.iter().map(|n| Stop::plain(Page(n.destination))));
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
        if row.help.is_some() {
            stops.push(Stop::plain(Help(id)));
        }
        if row.unavailable.is_some() {
            continue;
        }
        if let Some(reset) = &row.reset {
            stops.push(Stop {
                target: Reset(id),
                action: Some(reset),
                primary: false,
            });
        }
        match &row.control {
            super::Control::Choice(options) | super::Control::Menu(options) => {
                let menu = matches!(row.control, super::Control::Menu(_));
                if menu && panel.popup != Some(Control(id)) {
                    if options.iter().any(|o| o.select.is_some()) {
                        stops.push(Stop {
                            target: Control(id),
                            action: None,
                            primary: true,
                        });
                    }
                    continue;
                }
                if menu {
                    stops.clear();
                }
                for option in options {
                    if option.selected || option.select.is_some() {
                        stops.push(Stop {
                            target: Choice(id, option.id),
                            action: option.select.as_ref(),
                            primary: option.selected,
                        });
                    }
                }
                if menu {
                    return stops;
                }
            }
            super::Control::Switch { toggle, .. }
            | super::Control::Description { action: toggle, .. } => {
                if let Some(action) = toggle {
                    stops.push(Stop {
                        target: Control(id),
                        action: Some(action),
                        primary: true,
                    });
                }
            }
            super::Control::Stepper {
                decrease, increase, ..
            } => {
                if let Some(action) = decrease {
                    stops.push(Stop {
                        target: Decrease(id),
                        action: Some(action),
                        primary: true,
                    });
                }
                if let Some(action) = increase {
                    stops.push(Stop {
                        target: Increase(id),
                        action: Some(action),
                        primary: decrease.is_none(),
                    });
                }
            }
        }
    }
    if reset_all {
        stops.push(Stop::plain(ResetAll));
    }
    stops.push(Stop::plain(Close));
    stops
}

impl Target {
    pub(super) fn row(self) -> Option<RowId> {
        match self {
            Choice(id, _) | Control(id) | Decrease(id) | Increase(id) | Reset(id) | Help(id) => {
                Some(id)
            }
            _ => None,
        }
    }
}

impl Presentation<'_> {
    pub(super) fn primary(&self, id: RowId) -> Option<Target> {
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
                self.stops.iter().find(|s| s.primary).map(|s| s.target)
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
                    _ => tab || !matches!(s.target, Search | Clear | Selector | Close),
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
        match event {
            Event::Focus => {}
            Event::Travel(direction) if target == self.focus => {
                focus = view.travel(direction)?;
                if matches!(popup, Some(Help(_))) {
                    popup = None;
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
                Help(_) => popup = (popup != Some(target)).then_some(target),
                Control(id) if stop.action.is_none() => {
                    popup = Some(target);
                    focus = view
                        .sections
                        .iter()
                        .flat_map(|p| &p.groups)
                        .flat_map(|g| &g.rows)
                        .find(|r| r.id == id)
                        .and_then(|r| match &r.control {
                            super::Control::Menu(options) => options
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
                    } else if let Reset(id) = target {
                        focus = view.primary(id)?;
                    }
                    if let Some(action) = stop.action {
                        proposal = Some(action.intent.clone());
                    } else if !matches!(target, Choice(..)) {
                        return None;
                    }
                }
            },
            _ => return None,
        }
        if matches!(popup, Some(Help(id)) if focus != Help(id)) {
            popup = None;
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
