use super::*;
use std::borrow::Cow;
use std::collections::HashMap;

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
    pub folded: bool,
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
    pub fn is_menu(&self, row: &Row) -> bool {
        row.control.is_menu(self.folded)
    }

    /// Measure the inline choice rows even when currently folded so that a
    /// wider layout can unfold again. All visible groups fold together.
    pub fn needs_fold(&self, mut fits: impl FnMut(&Row) -> bool) -> bool {
        self.sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.rows)
            .any(|row| matches!(row.control, Control::Choice(_)) && !fits(row))
    }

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

// Keep only identities from the underlying list, never action capabilities.
struct RowFocus {
    order: Vec<RowId>,
    index: usize,
}

impl RowFocus {
    fn row(&self) -> RowId {
        self.order[self.index]
    }

    fn resolve(&self, next: &Presentation<'_>) -> Option<Target> {
        if let Some(current) = next.primary(self.row()) {
            return Some(current);
        }
        let available: HashMap<_, _> = next
            .row_stops()
            .filter_map(|target| Some((target.row()?, target)))
            .collect();
        let (before, from_row) = self.order.split_at(self.index);
        from_row
            .iter()
            .chain(before.iter().rev())
            .find_map(|id| available.get(id).copied())
    }
}

impl Presentation<'_> {
    fn row_focus(&self, row: RowId) -> Option<RowFocus> {
        // Popup stops contain only menu items. Sections still describe the list.
        let order: Vec<_> = self
            .sections
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.rows)
            .map(|row| row.id)
            .collect();
        let index = order.iter().position(|id| *id == row)?;
        Some(RowFocus { order, index })
    }
}

pub struct Panel<T = Settings> {
    catalog: Catalog<T>,
    generation: Arc<()>,
    selected: Destination,
    pending_destination: Option<Destination>,
    narrow: bool,
    folded: bool,
    query: String,
    focus: Target,
    change_focus: Option<RowFocus>,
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
            pending_destination: None,
            catalog,
            generation: Arc::new(()),
            narrow: false,
            folded: false,
            query: String::new(),
            focus: Target::Search,
            change_focus: None,
            popup: None,
        }
    }

    /// Install an ordinary refresh or the final publication result, including
    /// failures. This consumes any retained focus order even if access is denied.
    pub fn replace(&mut self, catalog: Catalog<T>) {
        self.refresh(catalog, false);
    }

    /// Install an interim catalog while publication is pending. The host calls
    /// [Self::replace] on completion. Retain the requested destination and focus
    /// order across missing pages, never offers from an earlier catalog.
    pub fn replace_pending(&mut self, catalog: Catalog<T>) {
        self.refresh(catalog, true);
    }

    fn refresh(&mut self, catalog: Catalog<T>, publication_pending: bool) {
        let retained = self.change_focus.take();
        let old = self.present();
        let row = self.focus.row();
        let follow_value = retained.is_some()
            || matches!(self.focus, Target::Reset(_))
            || row.and_then(|id| old.primary(id)) == Some(self.focus);
        let stepping =
            retained.is_none() && matches!(self.focus, Target::Increase(_) | Target::Decrease(_));
        let anchor = retained.or_else(|| row.and_then(|id| old.row_focus(id)));
        let focused_selection = self.focus == Target::Page(self.selected);
        self.catalog = catalog;
        // A temporary fallback page is not a user selection.
        if let Some(destination) = self.pending_destination.take() {
            self.selected = destination;
        }
        if let Destination::Category(id) = self.selected
            && !pages(&self.catalog).any(|p| p.id == id)
        {
            self.pending_destination = publication_pending.then_some(self.selected);
            self.selected = initial(&self.catalog);
        }
        if focused_selection {
            self.focus = self.page_focus();
        }
        if self.popup == Some(Target::Selector) {
            self.focus = Target::Selector;
        }
        self.popup = None;
        self.generation = Arc::new(());
        let next = self.present();
        let offered = next.offer(self.focus).is_some();
        // Repeating a step must never redirect to another control.
        if stepping {
            if !offered {
                self.focus = self.page_focus();
            }
            return;
        }
        if offered && !follow_value {
            return;
        }
        let Some(anchor) = anchor else {
            self.focus = self.page_focus();
            return;
        };
        self.focus = anchor.resolve(&next).unwrap_or_else(|| self.page_focus());
        if publication_pending {
            self.change_focus = Some(anchor);
        }
    }

    fn page_focus(&self) -> Target {
        if self.narrow {
            Target::Selector
        } else {
            Target::Page(self.selected)
        }
    }

    pub fn set_narrow(&mut self, narrow: bool) {
        self.set_layout(narrow, self.folded);
    }

    /// Retire the last frame even if neither layout breakpoint changed.
    pub fn resized(&mut self) {
        self.generation = Arc::new(());
    }

    pub fn set_layout(&mut self, narrow: bool, folded: bool) {
        if (self.narrow, self.folded) == (narrow, folded) {
            return;
        }
        self.narrow = narrow;
        self.folded = folded;
        self.resized();
        if let Some(owner) = self.popup.take()
            && owner != Target::Selector
        {
            self.focus = owner;
        }
        // Widening exposes the highlighted menu page as a sidebar target.
        if self.focus == Target::Selector || (narrow && matches!(self.focus, Target::Page(_))) {
            self.focus = self.page_focus();
        }
        let view = self.present();
        if view.offer(self.focus).is_none() {
            self.focus = self
                .focus
                .row()
                .and_then(|id| view.primary(id))
                .unwrap_or_else(|| self.page_focus());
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
        // An explicit catalog proposal can also reset a visible override
        // whose control is temporarily held by increased contrast.
        let reset_all = !searching
            && self.selected == Destination::Changed
            && changed > 1
            && (self.catalog.reset_all.is_some() || can_reset);
        let stops = focus::stops(self, &navigation, &sections, reset_all);
        Presentation {
            navigation,
            selected: self.selected,
            narrow: self.narrow,
            folded: self.folded,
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

impl Control {
    fn is_menu(&self, folded: bool) -> bool {
        matches!(self, Self::Menu(_)) || (folded && matches!(self, Self::Choice(_)))
    }
}

impl Panel<Settings> {
    /// Capture immediately after ResetAll for confirmation against the same
    /// stored snapshot. Hidden preferences survive the reset.
    pub fn reset_proposal(&self) -> Option<Settings> {
        self.present().offer(Target::ResetAll)?;
        self.catalog.reset_all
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
