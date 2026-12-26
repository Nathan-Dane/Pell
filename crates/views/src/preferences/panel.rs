use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    Category(PageId),
    Changed,
}

/// Stable focus identity only. Dispatch the offer from the displayed frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Search,
    Clear,
    Selector,
    Page(Destination),
    Help(RowId),
    Reset(RowId),
    Choice(RowId, OptionId),
    Control(RowId),
    Decrease(RowId),
    Increase(RowId),
    ResetAll,
    Close,
}

#[derive(Clone, Debug)]
pub struct Offer {
    generation: Arc<()>,
    target: Target,
}

impl Offer {
    pub fn target(&self) -> Target {
        self.target
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Travel {
    Next,
    Previous,
    Up,
    Down,
    Left,
    Right,
}

pub enum Event {
    Focus,
    Travel(Travel),
    Activate,
    /// Committed input only. Composition and its cancellation belong to the host.
    Search(String),
    Escape,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect<'a, T> {
    Refresh,
    ScrollToTop,
    Close,
    /// Resolve immediately through the checked host path. Replace the catalog
    /// on any change to values or capabilities, including pending writes.
    Propose(&'a T),
    ResetAll,
}

pub struct Navigation {
    pub destination: Destination,
    pub name: &'static str,
    pub changed: usize,
}

pub struct Section<'a> {
    pub page: PageId,
    pub name: &'static str,
    pub groups: Vec<VisibleGroup<'a>>,
}

pub struct VisibleGroup<'a> {
    pub id: GroupId,
    pub name: &'static str,
    pub rows: Vec<&'a Row>,
}

/// Use the same ordered destinations in the sidebar and the narrow selector.
/// Changed is always last. Only active controls have offers, including while
/// a menu is open. Row actions supply labels, never authority to bypass dispatch.
pub struct Presentation<'a> {
    pub navigation: Vec<Navigation>,
    pub selected: Destination,
    pub narrow: bool,
    pub query: &'a str,
    pub title: &'static str,
    pub sections: Vec<Section<'a>>,
    pub count: usize,
    pub empty: Option<&'static str>,
    pub focus: Target,
    pub popup: Option<Target>,
    stops: Vec<Stop<'a>>,
    generation: Arc<()>,
}

struct Stop<'a> {
    target: Target,
    label: Cow<'a, str>,
    action: Option<&'a Action>,
    primary: bool,
}

impl Presentation<'_> {
    fn row(&self, id: RowId) -> Option<&Row> {
        self.sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.rows)
            .copied()
            .find(|row| row.id == id)
    }

    pub fn offer(&self, target: Target) -> Option<Offer> {
        self.stops
            .iter()
            .any(|s| s.target == target)
            .then(|| Offer {
                generation: self.generation.clone(),
                target,
            })
    }

    pub fn label(&self, target: Target) -> Option<&str> {
        self.stops
            .iter()
            .find(|s| s.target == target)
            .map(|s| s.label.as_ref())
    }
}

// Retained across pending frames, never used to authorize an action.
#[derive(Clone, Copy)]
struct ChangeFocus {
    row: RowId,
    position: usize,
}

pub struct Panel<T = Settings> {
    catalog: Catalog<T>,
    generation: Arc<()>,
    selected: Destination,
    narrow: bool,
    query: String,
    focus: Target,
    change_focus: Option<ChangeFocus>,
    popup: Option<Target>,
}

fn pages<T>(catalog: &Catalog<T>) -> impl Iterator<Item = &Page> {
    catalog
        .pages()
        .iter()
        .filter(|p| p.groups.iter().any(|g| !g.rows.is_empty()))
}

fn initial<T>(catalog: &Catalog<T>) -> Destination {
    pages(catalog)
        .next()
        .map_or(Destination::Changed, |p| Destination::Category(p.id))
}

impl<T> Panel<T> {
    pub fn new(catalog: Catalog<T>) -> Self {
        Self {
            selected: initial(&catalog),
            catalog,
            generation: Arc::new(()),
            narrow: false,
            query: String::new(),
            focus: Target::Search,
            change_focus: None,
            popup: None,
        }
    }

    pub fn replace(&mut self, catalog: Catalog<T>) {
        // Every control in a row shares its position, including choices
        // that are not selected yet. Keep the actual target for focus.
        let old = self.present();
        let row = self.focus.row();
        let anchor = old
            .row_stops()
            .enumerate()
            .find(|(_, target)| target.row() == row);
        self.catalog = catalog;
        if let Destination::Category(id) = self.selected
            && !pages(&self.catalog).any(|p| p.id == id)
        {
            self.selected = initial(&self.catalog);
        }
        if self.popup == Some(Target::Selector) {
            self.focus = Target::Selector;
        }
        self.popup = None;
        self.generation = Arc::new(());
        let change_focus = self.change_focus.take();
        let next = self.present();
        if let Some(change) = change_focus {
            // Changed may already hide the proposed default. Check availability
            // in the whole catalog before retiring the original position.
            let mut rows = self
                .catalog
                .pages()
                .iter()
                .flat_map(|page| &page.groups)
                .flat_map(|group| &group.rows);
            let withdrawn = match rows.clone().find(|row| row.id == change.row) {
                Some(row) => row.unavailable.is_some(),
                None => rows.all(|row| row.unavailable.is_some()),
            };
            let focus = next
                .row_stops()
                .find(|target| target.row() == Some(change.row))
                .or_else(|| next.row_at(change.position))
                .unwrap_or_else(|| self.page_focus());
            self.focus = focus;
            if withdrawn {
                self.change_focus = Some(change);
            }
            return;
        }
        let offered = next.offer(self.focus).is_some();
        // A repeated step may only repeat the exact direction on this row.
        // Never redirect it to Reset or to a neighboring row.
        if matches!(self.focus, Target::Increase(_) | Target::Decrease(_)) {
            if !offered {
                self.focus = self.page_focus();
            }
            return;
        }
        let control = row.and_then(|id| next.primary(id));
        let follow_value = matches!(self.focus, Target::Reset(_))
            || anchor.is_some_and(|(_, target)| target == self.focus);
        self.focus = match control {
            Some(current) if follow_value || !offered => current,
            _ if offered => self.focus,
            _ => anchor
                .map_or_else(|| next.row_stops().next_back(), |(i, _)| next.row_at(i))
                .unwrap_or_else(|| self.page_focus()),
        };
    }

    fn page_focus(&self) -> Target {
        if self.narrow {
            Target::Selector
        } else {
            Target::Page(self.selected)
        }
    }

    pub fn set_narrow(&mut self, narrow: bool) {
        if self.narrow == narrow {
            return;
        }
        self.narrow = narrow;
        self.generation = Arc::new(());
        if self.popup == Some(Target::Selector) {
            self.popup = None;
        }
        if matches!(self.focus, Target::Page(_) | Target::Selector) {
            self.focus = self.page_focus();
        }
    }

    pub fn present(&self) -> Presentation<'_> {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let searching = !words.is_empty();
        let mut navigation = Vec::new();
        let mut sections = Vec::new();
        let mut changed = 0;
        let mut count = 0;
        let mut can_reset = true;
        let mut title = en::CHANGED;
        for page in pages(&self.catalog) {
            let destination = Destination::Category(page.id);
            let active = destination == self.selected;
            if active {
                title = page.name;
            }
            let mut overrides = 0;
            let mut groups = Vec::new();
            for group in &page.groups {
                let mut rows = Vec::new();
                for row in &group.rows {
                    if row.changed {
                        overrides += 1;
                        can_reset &= row.reset.is_some() && row.unavailable.is_none();
                    }
                    let visible = if searching {
                        matches_query(page, group, row, &words)
                    } else {
                        active || (self.selected == Destination::Changed && row.changed)
                    };
                    if visible {
                        rows.push(row);
                        count += 1;
                    }
                }
                if !rows.is_empty() {
                    groups.push(VisibleGroup {
                        id: group.id,
                        name: group.name,
                        rows,
                    });
                }
            }
            if !groups.is_empty() {
                sections.push(Section {
                    page: page.id,
                    name: page.name,
                    groups,
                });
            }
            changed += overrides;
            navigation.push(Navigation {
                destination,
                name: page.name,
                changed: overrides,
            });
        }
        navigation.push(Navigation {
            destination: Destination::Changed,
            name: en::CHANGED,
            changed,
        });
        let reset_all =
            !searching && self.selected == Destination::Changed && changed > 1 && can_reset;
        let stops = focus::stops(self, &navigation, &sections, reset_all);
        Presentation {
            navigation,
            selected: self.selected,
            narrow: self.narrow,
            query: &self.query,
            title: if searching { en::RESULTS } else { title },
            sections,
            count,
            empty: (count == 0).then_some(if searching {
                en::NO_RESULTS
            } else {
                en::DEFAULTS
            }),
            focus: self.focus,
            popup: self.popup,
            stops,
            generation: self.generation.clone(),
        }
    }
}

fn matches_query(page: &Page, group: &Group, row: &Row, words: &[&str]) -> bool {
    let mut labels = vec![page.name, group.name, row.name];
    labels.extend_from_slice(row.aliases);
    match &row.control {
        Control::Choice(options) | Control::Menu(options) => {
            labels.extend(options.iter().map(|o| o.label))
        }
        Control::Description { text, .. } => labels.push(text),
        Control::Stepper { unit, .. } => labels.push(unit),
        Control::Switch { .. } => {}
    }
    let text = labels.join(" ").to_lowercase();
    words.iter().all(|word| text.contains(word))
}

mod focus;

#[cfg(test)]
impl Presentation<'_> {
    pub(super) fn offered_targets(&self) -> impl Iterator<Item = Target> + '_ {
        self.stops.iter().map(|stop| stop.target)
    }
}
