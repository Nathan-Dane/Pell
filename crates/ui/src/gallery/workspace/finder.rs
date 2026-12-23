use super::{
    Action, Destination, Key, Scene, Workspace,
    files::PanelMode,
    large::{Large, STATUS_LINE},
    result_row::WholeRow,
};
use crate::{
    ButtonKind, Host, Palette,
    field::{
        Event, TextField,
        search::{self, Fit},
    },
    icon::{IconSize, text_icon, text_lead},
    island, modal, surfaces,
};
use copy::{Document, Effect, Excerpt, Finder, Focus, Intent, Surface, files};
use gpui::{
    AnyElement, Context, Div, Entity, HighlightStyle, KeyDownEvent, Pixels, Render, Role,
    ScrollHandle, Stateful, StyledText, Window, div, prelude::*, px, relative, rgb,
};
use pell_design::{
    LABEL_SIZE,
    appearance::{HighlightTone, SurfaceRole},
    placement::{GROUP, TOP, browser::Area},
};
pub(super) use pell_views::presentation::gallery_find as copy;
use pell_views::presentation::{
    field::Field,
    gallery_documents::{DocumentId, Revision},
};
use pell_views::source::{Affinity, Anchor, Selection, Zoom};
use pell_views::tool::Tool;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

/// Below the header, where menus open too.
const ROW_TOP: f32 = TOP + GROUP + 2.;
const ROW_WIDTH: f32 = 398.;
const ROW_BUTTON: f32 = 28.;
const ROW_GAP: f32 = 2.;
/// Between the row and the results below it.
const RESULTS_GAP: f32 = 6.;
const LIST_GAP: f32 = 4.;
const LIST_HEIGHT: f32 = 220.;

/// The row as wide as the study draws it, or as wide as the document allows.
fn row_width(editor: f32) -> f32 {
    ROW_WIDTH.min((editor - 20.).max(0.))
}

/// Where the row ends. The text a reader goes to stays below this line.
fn row_bottom(inset: f32, progress: f32) -> f32 {
    ROW_TOP + 2. * inset + Fit::standard().height() + progress
}

fn list_height(client_height: Pixels, row: Pixels) -> Pixels {
    px((f32::from(client_height - row) * 0.45).clamp(0., LIST_HEIGHT))
}

/// Keep both kinds of rail clear of Find, including its expandable list.
pub(super) fn rail_top(guide: Pixels, row: Option<Pixels>, lists: bool, height: Pixels) -> Pixels {
    let bottom = row.map(|end| {
        if lists {
            end + px(LIST_GAP) + list_height(height, end)
        } else {
            end
        }
    });
    super::large::reading_top(guide, bottom)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Control {
    Reading,
    Marker,
    /// The headings at the document's edge.
    Ruler,
    /// The heading above the matches of one section.
    SectionHeading,
    Mark(usize),
    Open,
    Query,
    Previous,
    Next,
    /// The matches in this file, below the row.
    List,
    /// The matches in every file of the space.
    Results,
    /// Hides those results from their own panel.
    HideResults,
    Close,
    Escape,
    Back,
    SearchProgress,
    Hit(usize),
}

impl From<Control> for Key {
    fn from(control: Control) -> Self {
        Self::Find(control)
    }
}

fn field_handles_escape(focused: Option<Key>) -> bool {
    matches!(
        focused,
        Some(Key::FilesFilter | Key::GitMessage | Key::Find(Control::Query))
    )
}

pub(super) fn controls() -> impl Iterator<Item = Key> {
    use Control::*;
    [
        Reading,
        Ruler,
        SectionHeading,
        Open,
        Previous,
        Next,
        List,
        Results,
        HideResults,
        Close,
        Escape,
        Back,
        SearchProgress,
    ]
    .into_iter()
    .chain((0..copy::MATCH_LIMIT).flat_map(|index| [Hit(index), Mark(index)]))
    .map(Key::from)
}

/// Everything but the query that the results depend on. Binding a document
/// forgets it, since that can change the text kept for another tab.
struct Gathered {
    documents: Revision,
    files: Revision,
    text: &'static str,
}

impl Gathered {
    fn same(&self, other: &Self) -> bool {
        self.documents == other.documents
            && self.files == other.files
            && std::ptr::eq(self.text, other.text)
    }
}

pub(super) struct Search {
    pub(super) finder: Finder,
    pub(super) large: Option<Large>,
    /// How this window shows the results from every file.
    pub(super) results: PanelMode,
    local_scroll: ScrollHandle,
    results_scroll: ScrollHandle,
    pub(super) found: files::Found,
    /// What the results were gathered from.
    gathered: Option<Gathered>,
    #[cfg(test)]
    collections: usize,
    pub(super) list: bool,
    /// The reader went to a match, so the results stay out of a narrow window.
    /// The search still covers every file, and the results button shows them.
    pub(super) hidden: bool,
    /// Whether the reader went to a match since Find opened.
    pub(super) moved: bool,
    pub(super) reading: super::reading::Reading,
    pub(super) ruler: super::ruler::Browse,
    pub(super) id: Option<DocumentId>,
    retained: Option<Revision>,
    saved: HashMap<DocumentId, (copy::reading::State, bool)>,
    pub(super) wrap: bool,
    field: Option<Entity<TextField>>,
    field_target: Option<copy::Target>,
    reverse: Option<bool>,
    pub(super) wrapped: bool,
    committed: Option<Range<usize>>,
}

impl Search {
    pub(super) fn view(&self) -> copy::View<'_> {
        match &self.large {
            Some(large) => large.example.view(),
            None => self.finder.view(),
        }
    }

    pub(super) fn open_query(&self) -> Option<(Surface, String)> {
        let view = self.view();
        let surface = view.surface();
        (surface != Surface::Closed).then(|| (surface, view.query().to_owned()))
    }

    pub(super) fn restore_query(&mut self, surface: Surface, query: &str) -> Option<Effect> {
        let open = self.finder.view().open_from_reading();
        let effect = self.finder.activate(open)?;
        let target = self.finder.view().target();
        self.finder.set_query(&target, query);
        if surface == Surface::Results {
            let results = self.finder.view().results()?;
            self.finder.activate(results)
        } else {
            Some(effect)
        }
    }

    fn activate_intent(&mut self, intent: Intent) -> Option<Effect> {
        match &mut self.large {
            Some(large) => {
                let effect = large.example.activate(intent)?;
                if large.example.view().surface() == Surface::Closed {
                    large.task = None;
                }
                Some(effect)
            }
            None => self.finder.activate(intent),
        }
    }

    fn activate(&mut self, intent: Intent) -> Option<Effect> {
        self.report_viewport();
        let before = self.view().surface();
        let origin = self.view().anchor();
        let current = self.view().hits().find(|hit| hit.current);
        let current = current.map(|hit| hit.range);
        let effect = self.activate_intent(intent)?;
        self.ruler.open = None;
        let after = self.view().surface();
        if after == Surface::Results && before != after {
            // A fresh All results list starts at the first file.
            self.results_scroll = ScrollHandle::new();
        }
        if self.large.is_none()
            && before == after
            && effect.reveal.is_some_and(|offset| offset != origin)
            && self.view().back().is_some()
        {
            self.reading.remember_back(origin);
        }
        if before == Surface::Closed {
            if after != Surface::Closed {
                (self.moved, self.list, self.hidden) = (false, false, false);
                self.reading.remember_origin(origin);
            } else if effect.reveal.is_some() {
                self.committed = None;
            }
        } else if after == Surface::Closed {
            // The match keeps its highlight, since closing leaves the text still.
            if self.moved {
                self.reading.forget_origin();
                self.committed = current;
            }
        } else if effect.reveal.is_some() {
            self.moved = true;
        }
        Some(effect)
    }

    pub(super) fn highlights(&self) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
        let view = self.view();
        let committed = self
            .committed
            .clone()
            .filter(|_| view.surface() == Surface::Closed);
        view.hits()
            .map(|hit| (hit.range, hit.current))
            .chain(committed.map(|range| (range, true)))
    }

    pub(super) fn reveal_span(&self) -> Option<Range<usize>> {
        self.view().edit_span().or_else(|| {
            self.highlights()
                .find_map(|(range, current)| current.then_some(range))
        })
    }

    fn apply_effect(&mut self, effect: Effect) -> Option<Control> {
        self.wrapped = effect.wrapped;
        if let Some(offset) = effect.reveal {
            self.reading.reveal(offset);
        }
        Some(match effect.focus? {
            Focus::Reading => Control::Reading,
            Focus::More => Control::Open,
            Focus::QuickQuery | Focus::ResultsQuery => Control::Query,
        })
    }

    pub(super) fn new() -> Self {
        Self {
            finder: Finder::new(Document {
                text: "",
                outline: &[],
            }),
            large: None,
            results: PanelMode::Closed,
            local_scroll: ScrollHandle::new(),
            results_scroll: ScrollHandle::new(),
            found: files::Found::default(),
            gathered: None,
            #[cfg(test)]
            collections: 0,
            list: false,
            hidden: false,
            moved: false,
            reading: super::reading::Reading::new(),
            ruler: super::ruler::Browse::new(),
            id: None,
            retained: None,
            saved: HashMap::new(),
            wrap: true,
            field: None,
            field_target: None,
            reverse: Some(false),
            wrapped: false,
            committed: None,
        }
    }

    /// Whether Find is open on a document.
    pub(super) fn finding(&self) -> bool {
        self.id.is_some() && self.view().surface() != Surface::Closed
    }

    /// Whether the search covers every file in the space.
    pub(super) fn across(&self) -> bool {
        self.finding() && self.large.is_none() && self.view().surface() == Surface::Results
    }

    pub(super) fn match_scroll(&self) -> &ScrollHandle {
        if self.across() {
            &self.results_scroll
        } else {
            &self.local_scroll
        }
    }

    fn reset_match_scroll(&self) {
        let top = gpui::point(px(0.), px(0.));
        self.local_scroll.set_offset(top);
        self.results_scroll.set_offset(top);
    }

    fn change_query(&mut self, value: &str) -> bool {
        let Some(target) = self.field_target.as_ref() else {
            return false;
        };
        let accepted = match &mut self.large {
            Some(large) => large.example.set_query(target, value),
            None => self.finder.set_query(target, value),
        };
        if accepted {
            self.reset_match_scroll();
        }
        accepted
    }

    /// Whether the matches of this file are listed under the row.
    pub(super) fn lists(&self) -> bool {
        self.list && self.finding() && !self.across() && self.view().hits().next().is_some()
    }

    /// The current match as the open list counts it.
    pub(super) fn current(&self) -> Option<usize> {
        let view = self.view();
        let (index, hit) = view.hits().enumerate().find(|(_, hit)| hit.current)?;
        if self.across() {
            self.found.position(self.id?, &hit.range)
        } else {
            Some(index)
        }
    }

    /// What Next and Previous do. Results lead on into the other files.
    fn step(&self, forward: bool) -> Option<Action> {
        if self.across() {
            let (index, wrapped) = self.found.step(self.current(), self.id, forward)?;
            return Some(Action::Match { index, wrapped });
        }
        let view = self.view();
        let intent = if forward {
            view.next()
        } else {
            view.previous()
        };
        intent.map(Action::Find)
    }

    /// Go back to the matches in this file, which leaves the field in place.
    pub(super) fn hide_results(&mut self) -> bool {
        let Some(hide) = self.view().hide_results() else {
            return false;
        };
        self.activate_intent(hide);
        self.field_target = Some(self.view().target());
        true
    }

    // The Find row already announces the current position. Keep the file
    // count available as static text alongside the results heading.
    fn results_total(&self) -> Option<gpui::Text> {
        (self.results != PanelMode::Closed && !self.view().query().trim().is_empty()).then(|| {
            gpui::text!(
                id = "workspace-results-total",
                copy::files::total(&self.found)
            )
        })
    }

    fn summary(&self) -> (copy::Summary, bool) {
        if self.across() {
            (self.found.summary(self.current()), self.found.partial())
        } else {
            let view = self.view();
            (view.summary(), view.partial())
        }
    }

    /// Resolve a pending destination against the panels of this frame.
    pub(super) fn find_focus(&self, control: Control) -> Control {
        if self.results == PanelMode::Sheet && (control == Control::Reading || control.on_ruler()) {
            Control::Query
        } else if !control.on_ruler() || self.accepts(control) {
            control
        } else if self.accepts(Control::Ruler) {
            Control::Ruler
        } else {
            Control::Reading
        }
    }

    pub(super) fn accepts(&self, control: Control) -> bool {
        let view = self.view();
        if self.id.is_none() {
            return false;
        }
        match control {
            Control::Open => true,
            Control::Reading => self.results != PanelMode::Sheet,
            Control::Marker => self.results != PanelMode::Sheet && view.hits().next().is_some(),
            Control::Ruler => self.ruler.shown,
            Control::SectionHeading => self.ruler.shown && self.marks() > 0,
            Control::Mark(index) => self.ruler.shown && index < self.marks(),
            Control::Back => view.back().is_some(),
            Control::SearchProgress => {
                self.finding() && self.large.as_ref().is_some_and(Large::can_toggle_search)
            }
            Control::Query | Control::Close | Control::Escape => self.finding(),
            Control::Previous | Control::Next => {
                self.finding() && self.step(control == Control::Next).is_some()
            }
            Control::List => self.finding() && view.has_local_matches(),
            Control::Results => self.finding() && self.large.is_none(),
            Control::HideResults => self.results != PanelMode::Closed,
            Control::Hit(index) if self.across() => {
                self.results != PanelMode::Closed && index < self.found.total()
            }
            Control::Hit(index) => self.lists() && view.hits().nth(index).is_some(),
        }
    }

    pub(super) fn report_viewport(&mut self) {
        if let Some(offset) = self.reading.take_position() {
            match &mut self.large {
                Some(large) if !large.is_raw() => {
                    let target = large.example.begin_viewport_report();
                    large.example.record_anchor(&target, offset);
                }
                Some(_) => {}
                None => {
                    let state = self.view().reading_state();
                    self.record_reading(offset, state.selection(), state.zoom());
                }
            }
        }
    }

    fn record_reading(&mut self, offset: usize, selection: Option<Selection>, zoom: Zoom) {
        let target = self.finder.begin_viewport_report();
        self.finder.record_reading(&target, offset, selection, zoom);
    }

    pub(super) fn change_reading(&mut self, command: super::reading::Command) -> Option<Effect> {
        use super::reading::Command;
        self.report_viewport();
        let view = self.finder.view();
        let state = view.reading_state();
        let mut anchor = state.anchor();
        let mut selection = state.selection();
        let mut zoom = state.zoom();
        let layout_changed = !matches!(&command, Command::SelectPassage);
        match command {
            Command::Edit(ref target) | Command::Undo(ref target) => {
                let effect = if matches!(command, Command::Undo(_)) {
                    self.finder.undo_edit(target)
                } else {
                    self.finder.simulate_edit(target)
                }?;
                self.reading.forget_back_position();
                self.committed = None;
                self.reset_match_scroll();
                if self.finding() {
                    // Closing Find then keeps the edit in view, as with a match.
                    (self.moved, self.list, self.hidden) = (true, false, true);
                }
                return Some(effect);
            }
            Command::SelectPassage => {
                if selection.is_some() {
                    selection = None;
                } else {
                    let text = view.text();
                    anchor = text.rfind("\n\n").map_or(0, |offset| offset + 2);
                    selection = Some(Selection {
                        anchor: Anchor {
                            byte: anchor,
                            affinity: Affinity::After,
                        },
                        head: Anchor {
                            byte: text.len(),
                            affinity: Affinity::Before,
                        },
                    });
                }
            }
            Command::Wrap => self.wrap = !self.wrap,
            Command::ZoomIn => zoom = zoom.larger(),
            Command::ZoomOut => zoom = zoom.smaller(),
            Command::ResetZoom => zoom = Zoom::default(),
        }
        if layout_changed {
            self.reading.forget_back_position();
        }
        self.record_reading(anchor, selection, zoom);
        Some(Effect {
            reveal: Some(anchor),
            wrapped: self.wrapped,
            ..Effect::default()
        })
    }

    pub(super) fn bind_document(&mut self, view: &super::View<'_>, reset: bool) {
        self.gathered = None;
        if reset {
            self.saved.clear();
        } else {
            self.report_viewport();
            if self.large.is_none()
                && let Some(id) = self.id
            {
                self.retained = None;
                self.saved
                    .insert(id, (self.view().reading_state(), self.wrap));
            }
        }
        self.retain_tabs(view);
        self.id = view.active();
        let row = view
            .rows()
            .iter()
            .find(|row| Some(row.id) == self.id)
            .copied();
        let saved = self.id.and_then(|id| self.saved.remove(&id));
        self.wrap = saved.is_none_or(|(_, wrap)| wrap);
        let state = saved.map(|(state, _)| state);
        let effect = if let Some(row) = row {
            self.finder.bind_row_reading(row, state)
        } else {
            self.finder.bind_reading(
                Document {
                    text: "",
                    outline: &[],
                },
                None,
            )
        };
        self.reading = super::reading::Reading::new();
        self.ruler = super::ruler::Browse::new();
        self.apply_effect(effect);
        self.local_scroll = ScrollHandle::new();
        self.results_scroll = ScrollHandle::new();
        self.committed = None;
    }

    pub(super) fn retain_tabs(&mut self, view: &super::View<'_>) {
        // Text and reading state last until the last space closes the document.
        let revision = view.revision();
        if self.retained.as_ref() == Some(&revision) {
            return;
        }
        self.retained = Some(revision);
        if self.saved.is_empty() {
            return;
        }
        let held = view.held();
        self.saved.retain(|id, _| held.contains(id));
    }

    pub(super) fn document_text(&self, row: super::Row) -> &'static str {
        if self.id == Some(row.id) {
            self.view().text()
        } else {
            self.saved
                .get(&row.id)
                .map_or_else(|| row.body(), |(state, _)| state.text())
        }
    }

    /// Find may have reflowed the pane and then returned to the original
    /// geometry before closing. Consume its saved position even on a stable frame.
    pub(super) fn place_text(&mut self, reflow: bool) {
        if reflow {
            self.report_viewport();
            self.reading.forget_back_position();
        }
        let anchor = self.view().anchor();
        if !self.finding() && self.reading.restore_origin(anchor) {
            return;
        }
        if reflow {
            self.reading.reveal(anchor);
        }
    }

    /// Carry the open search into the document that a match is in.
    fn follow(&mut self, view: &super::View<'_>) {
        let open = self.open_query();
        let scroll = self.results_scroll.clone();
        self.bind_document(view, false);
        self.results_scroll = scroll;
        if let Some((surface, query)) = open {
            self.restore_query(surface, &query);
        }
        self.field_target = Some(self.view().target());
    }
}

impl Workspace {
    pub(super) fn bind_finder(&mut self, force: bool, window: &mut Window, cx: &mut Context<Host>) {
        let view = self.documents.view();
        let active = view.active();
        let confirming = view.close_confirmation().is_some();
        if !confirming && (force || self.search.id != active) {
            self.retire_find_field(window, cx);
            let finding = self.search.finding();
            self.search.bind_document(&self.documents.view(), force);
            if finding && !force {
                // Opening another file ends the search, as going to a match does.
                self.search.moved = true;
                self.settle_files();
            }
            self.search.large = self.sample.is_none().then(Large::default);
        } else {
            self.search.retain_tabs(&view);
            if !self.search.finding() && self.search.field.is_some() {
                self.retire_find_field(window, cx);
            }
        }
        self.refresh_results();
    }

    /// Search every file again if the query, the files or their text changed.
    /// Every frame asks, so without a change this only compares. Returns
    /// whether it searched the files.
    pub(super) fn refresh_results(&mut self) -> bool {
        let view = self.documents.view();
        if !self.search.across() || view.close_confirmation().is_some() {
            return false;
        }
        let changed = self.search_sources();
        let search = &mut self.search;
        if let Some(id) = search.id {
            search.found.scope_hits(&mut search.finder, id, changed);
        }
        changed
    }

    fn search_sources(&mut self) -> bool {
        let view = self.documents.view();
        if self.search.view().query().trim().is_empty() {
            self.search.found.requery("");
            return false;
        }
        let now = Gathered {
            documents: view.revision(),
            files: self.file_state.tree.revision(),
            text: self.search.view().text(),
        };
        if self
            .search
            .gathered
            .as_ref()
            .is_some_and(|before| before.same(&now))
        {
            return self.search.found.requery(self.search.finder.view().query());
        }
        #[cfg(test)]
        {
            self.search.collections += 1;
        }
        let rows = self.file_state.library.rows(&view);
        let mut seen = HashSet::new();
        // Tabs can hold files from other folders and notes without a file.
        let sources = self
            .file_state
            .tree
            .files(files::FILE_LIMIT + 1)
            .into_iter()
            .chain(view.rows().iter().map(|row| row.id))
            .filter(|&id| seen.insert(id))
            .filter_map(|id| rows.get(&id))
            .map(|&row| (row, self.search.document_text(row)))
            .take(files::FILE_LIMIT + 1)
            .collect::<Vec<_>>();
        let query = self.search.view().query().to_owned();
        self.search.found.update(&query, sources);
        self.search.gathered = Some(now);
        true
    }

    /// Give Files its place back once Find has closed. After the reader went to
    /// a match, nothing may cover it. Otherwise Files is as it was.
    fn settle_files(&mut self) {
        let search = &mut self.search;
        (search.list, search.hidden) = (false, false);
        if std::mem::take(&mut search.moved) {
            self.files_full = false;
            self.files_open &= !self.narrow;
        }
    }

    pub(super) fn close_find(&mut self) {
        if let Some(close) = self.search.view().close()
            && self.search.activate(close).is_some()
        {
            self.settle_files();
        }
    }

    /// Bring Files on screen. Results give up its place, and a narrow window
    /// has no room for Find as well.
    pub(super) fn show_files(&mut self) {
        if self.narrow {
            self.close_find();
        } else {
            self.search.hide_results();
        }
        self.files_open = true;
    }

    /// Open the file a result is in, if it is not on screen, and go there.
    pub(super) fn open_match(&mut self, origin: Key, index: usize) -> Option<Effect> {
        let hit = self.search.found.get(index)?;
        let view = self.documents.view();
        if view.active() != Some(hit.id) {
            let opened = match view.switch(hit.id) {
                Some(switch) => self.documents.activate(switch),
                None => self.documents.open_sample(hit.id, true),
            };
            if !opened {
                return None;
            }
            self.invalidate_file_targets();
            self.search.follow(&self.documents.view());
        }
        let view = self.search.view();
        let hit = view.hits().find(|local| local.range == hit.range)?;
        self.activate_find(origin, hit.select)
    }

    pub(super) fn retire_find_field(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        self.search.field_target = None;
        if let Some(field) = self.search.field.take() {
            field.update(cx, |field, cx| field.retire(window, cx));
        }
        self.focus.remove(&Control::Query.into());
    }

    pub(super) fn finish_find(
        &mut self,
        effect: Effect,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) {
        if self.search.view().surface() == Surface::Closed {
            self.retire_find_field(window, cx);
        }
        self.refresh_results();
        let Some(key) = self.search.apply_effect(effect) else {
            return;
        };
        if key == Control::Query {
            self.search.field_target = Some(self.search.view().target());
            if self.search.field.is_none() {
                let value = self.search.view().query().to_owned();
                let model = Field::new(&value, copy::QUERY_BYTES).expect("bounded Find query");
                let field = cx.new(|cx| search::input(model, window, cx));
                cx.subscribe_in(&field, window, |host, emitter, event, window, cx| {
                    host.find_field_event(emitter, event, window, cx);
                })
                .detach();
                self.focus
                    .insert(key.into(), field.read(cx).focus().clone());
                self.search.field = Some(field);
            }
        }
        self.pending = Some(Destination::Find(key));
    }

    pub(super) fn activate_find(&mut self, origin: Key, intent: Intent) -> Option<Effect> {
        let before = self.search.view().surface();
        let mut effect = self.search.activate(intent)?;
        if matches!(origin, Key::Heading(_)) {
            // The chosen heading keeps focus even when deferred tabs arrive.
            self.file_state.library.retain_focus();
            self.file_state.popup = None;
            self.files_full = false;
            self.files_open &= !self.narrow;
            self.resume_file_opens();
        }
        let next = self.search.view().surface();
        if next == Surface::Results && before != next && self.narrow {
            // Asking for the results shows them, even after going to a match.
            self.search.hidden = false;
        }
        if next == Surface::Quick
            && self.warning_band() > px(0.)
            && let Some(offset) = effect.reveal
            && let Some(hit) = self
                .search
                .view()
                .hits()
                .find(|hit| hit.current && hit.range.start == offset)
        {
            // A match starting at a wrap boundary can map to the previous line.
            effect.reveal = Some(hit.range.end);
        }
        if next == Surface::Closed {
            self.settle_files();
        } else if effect.reveal.is_some() {
            // Nothing that lists matches may cover the one on screen.
            self.search.list = false;
            // A wide window has room for the results. They hide once it narrows.
            self.search.hidden = true;
            if matches!(origin, Key::Find(Control::Hit(_)))
                && (self.narrow || !self.search.across())
            {
                effect.focus = Some(Focus::QuickQuery);
            }
        }
        Some(effect)
    }
}

impl Host {
    fn find_field_event(
        &mut self,
        emitter: &Entity<TextField>,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.showing_workspace() {
            return;
        }
        let Some(scene) = self.workspace.as_mut() else {
            return;
        };
        if scene.search.field.as_ref() != Some(emitter)
            || !scene.accepts(scene.epoch, Control::Query.into())
            || !emitter.read(cx).focus().is_focused(window)
        {
            return;
        }
        let action = match event {
            Event::Change(value) => {
                if emitter.read(cx).submittable() == Some(value.as_str())
                    && scene.search.change_query(value)
                {
                    scene.search.update_large_task(window, cx);
                    scene.search.wrapped = false;
                    scene.search.ruler.open = None;
                    scene.search.hidden = false;
                    scene.refresh_results();
                    scene.epoch += 1;
                    scene.clear_press();
                    cx.notify();
                }
                return;
            }
            Event::Submit(value) if emitter.read(cx).submittable() == Some(value.as_str()) => {
                let search = &scene.search;
                search.reverse.and_then(|reverse| search.step(!reverse))
            }
            Event::Escape => scene.search.view().escape().map(Action::Find),
            Event::Submit(_) => None,
        };
        if let Some(action) = action {
            let epoch = scene.epoch;
            self.workspace_action(epoch, Control::Query.into(), action, window, cx);
        }
    }

    pub(super) fn find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.leave_ruler(event, window, cx) {
            return;
        }
        let Some(scene) = self.workspace.as_mut() else {
            return;
        };
        let key = &event.keystroke.key;
        let m = event.keystroke.modifiers;
        if !m.modified()
            && scene.focused_key(window) == Some(Control::Reading.into())
            && scene.accepts(scene.epoch, Control::Reading.into())
            && scene.search.reading.scroll_key(key)
        {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        };
        let view = scene.search.view();
        let control = if key == "f" && primary && !m.alt && !m.shift {
            Control::Open
        } else if key == "escape"
            && modal::Escape::from_event(event).is_some()
            && scene.search.accepts(Control::Query)
        {
            // The focused field handles Escape, including IME, before its panel.
            if field_handles_escape(scene.focused_key(window)) {
                return;
            }
            Control::Escape
        } else {
            if key == "enter" {
                scene.search.reverse = (!m.alt && !m.control && !m.platform).then_some(m.shift);
            }
            return;
        };
        // Find opens over the compact Files sheet, which then makes way for it.
        let origin = if control == Control::Open && scene.files.mode == PanelMode::Sheet {
            Key::DismissFiles
        } else {
            control.into()
        };
        if !scene.accepts(scene.epoch, origin) || !scene.search.accepts(control) {
            return;
        }
        let intent = if control == Control::Open {
            Some(view.open_from_reading())
        } else {
            view.escape()
        };
        if let Some(intent) = intent {
            window.prevent_default();
            cx.stop_propagation();
            if !event.is_held {
                let epoch = scene.epoch;
                self.workspace_action(epoch, origin, Action::Find(intent), window, cx);
            }
        }
    }
}

/// The compact sheet shares the reading pane's lower edge above the footer.
fn results_sheet(client: (f32, f32), right: f32, find_bottom: Pixels) -> Area {
    let width = row_width(client.0);
    let top = f32::from(find_bottom) + RESULTS_GAP;
    let bottom = super::large::reading_bottom(px(client.1));
    Area {
        left: client.0 - right - width,
        top,
        width,
        height: (f32::from(bottom) - top).max(0.),
    }
}

/// The lower edge of the Find row.
pub(super) fn find_bottom(p: Palette, search: &Search) -> Pixels {
    let inset = surfaces::recipe(p, SurfaceRole::Menu).geometry.inset;
    let progress = super::large::progress_height(search.visible_progress());
    px(row_bottom(inset, progress))
}

impl Scene<'_, '_> {
    /// The magnifier keeps its place at the top right of every document.
    pub(super) fn find_trigger(&self, width: Pixels) -> Stateful<Div> {
        let view = self.scene.search.view();
        let kind = if self.scene.search.finding() {
            ButtonKind::Selected
        } else {
            ButtonKind::Quiet
        };
        let palette = self.p;
        self.find_button(Control::Open, copy::FIND, kind, Some(view.open_from_more()))
            .aria_keyshortcuts(if cfg!(target_os = "macos") {
                "Meta+F"
            } else {
                "Control+F"
            })
            .w(width)
            .min_w(width)
            .px_0()
            .flex_none()
            .child(text_icon(Tool::Find.icon(), IconSize::Medium))
            .tooltip(move |_, cx| cx.new(|_| FindHint(palette)).into())
    }

    fn find_button(
        &self,
        control: Control,
        label: &'static str,
        kind: ButtonKind,
        intent: Option<Intent>,
    ) -> Stateful<Div> {
        let Some(intent) = intent else {
            return crate::button(
                false,
                self.cx,
                self.p,
                gpui::SharedString::from(format!("unavailable-find-{control:?}")),
                label,
                ButtonKind::Disabled,
            );
        };
        self.button(control.into(), label, kind, Action::Find(intent))
    }

    /// One of the row's icon buttons.
    fn row_button(
        &self,
        control: Control,
        tool: Tool,
        label: &'static str,
        kind: ButtonKind,
        action: Option<Action>,
    ) -> Stateful<Div> {
        let button = match action {
            Some(action) => self.button(control.into(), label, kind, action),
            None => self.find_button(control, label, kind, None),
        };
        button
            .w(px(ROW_BUTTON))
            .min_w(px(ROW_BUTTON))
            .h(px(ROW_BUTTON))
            .min_h_0()
            .p_0()
            .flex_none()
            .child(text_icon(tool.icon(), IconSize::Medium))
    }

    fn navigation(&self) -> [Stateful<Div>; 2] {
        [
            (Control::Previous, Tool::PreviousMatch, copy::PREVIOUS_KEY),
            (Control::Next, Tool::NextMatch, copy::NEXT_KEY),
        ]
        .map(|(control, tool, shortcut)| {
            let action = self.scene.search.step(control == Control::Next);
            self.row_button(control, tool, tool.label(), ButtonKind::Quiet, action)
                .aria_keyshortcuts(shortcut)
        })
    }

    /// The list under the row, then the results from every file.
    fn list_buttons(&self) -> [Option<Stateful<Div>>; 2] {
        let search = &self.scene.search;
        let view = search.view();
        let listed = search.lists();
        let list = self.row_button(
            Control::List,
            Tool::FileMatches,
            if listed {
                copy::HIDE_FILE_MATCHES
            } else {
                copy::FILE_MATCHES
            },
            if listed {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            },
            search
                .accepts(Control::List)
                .then_some(Action::ToggleMatches),
        );
        let results = search.large.is_none().then(|| {
            let shown = search.results != PanelMode::Closed;
            let action = if shown {
                view.hide_results().map(Action::Find)
            } else if search.across() {
                Some(Action::ShowResults)
            } else {
                view.results().map(Action::Find)
            };
            self.row_button(
                Control::Results,
                Tool::AllResults,
                if shown {
                    copy::CLOSE_RESULTS
                } else {
                    copy::ALL_RESULTS
                },
                if search.across() {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                action,
            )
        });
        [Some(list), results]
    }

    fn status(&self) -> Stateful<Div> {
        let (summary, partial) = self.scene.search.summary();
        let label = summary.label(partial);
        let label = if self.scene.search.wrapped {
            copy::wrapped_summary(&label)
        } else {
            label
        };
        div()
            .id("workspace-find-status")
            .role(Role::Status)
            .aria_label(label)
            .a11y_synthetic_children(|builder| {
                builder
                    .parent_node()
                    .set_live(gpui::accesskit::Live::Polite)
            })
            .flex_none()
            .px(px(4.))
            .text_size(px(search::TEXT_SIZE))
            .line_height(px(STATUS_LINE))
            .text_color(rgb(self.p.quiet))
            .child(gpui::Text::new_inaccessible(summary.count(partial).into()))
    }

    pub(super) fn back(&self) -> Option<Stateful<Div>> {
        let intent = self.scene.search.view().back()?;
        Some(
            self.find_button(Control::Back, copy::BACK, ButtonKind::Quiet, Some(intent))
                .child(text_lead(Tool::Back.icon()))
                .child(copy::BACK_SHORT),
        )
    }

    /// The line that the text a reader goes to must clear.
    pub(super) fn find_bottom(&self) -> Pixels {
        find_bottom(self.p, &self.scene.search)
    }

    /// The Find row, with the matches of this file below it when asked for.
    pub(super) fn find_row(&self, editor: f32, client_height: Pixels) -> Stateful<Div> {
        let view = self.scene.search.view();
        let recipe = surfaces::recipe(self.p, SurfaceRole::Menu);
        let input = self.scene.search.field.as_ref().map(|field| {
            search::Search {
                id: "workspace-find-query",
                label: copy::FIND_INPUT,
                hint: copy::FIND_PROMPT,
                fit: Fit::standard(),
            }
            .face(field, !self.passive, self.p, self.cx)
        });
        let close = self.row_button(
            Control::Close,
            Tool::CloseFind,
            copy::CLOSE,
            ButtonKind::Quiet,
            view.close().map(Action::Find),
        );
        surfaces::paint(div().id("workspace-find"), recipe)
            .absolute()
            .top(px(ROW_TOP))
            .w(px(row_width(editor)))
            .p(px(recipe.geometry.inset))
            .flex()
            .flex_col()
            .items_stretch()
            .block_mouse_except_scroll()
            .child(
                div()
                    .h(px(Fit::standard().height()))
                    .flex_none()
                    .flex()
                    .flex_nowrap()
                    .items_center()
                    .gap(px(ROW_GAP))
                    .child(div().flex_1().min_w_0().children(input))
                    .child(self.status())
                    .children(self.navigation())
                    .children(self.list_buttons().into_iter().flatten())
                    .child(close),
            )
            .children(self.large_progress())
            .children(self.scene.search.lists().then(|| {
                let matches = view.hits().enumerate().map(|(index, hit)| {
                    let action = Action::Find(hit.select.clone());
                    let control = Control::Hit(index);
                    self.match_row(control, index, hit.excerpt(), hit.current, action, None)
                });
                self.match_list("workspace-file-matches", copy::FILE_MATCHES)
                    .mt(px(LIST_GAP))
                    .max_h(list_height(client_height, self.find_bottom()))
                    .children(matches)
            }))
    }

    fn match_list(&self, id: &'static str, label: &'static str) -> Stateful<Div> {
        let scroll = super::display_scroll(self.scene.search.match_scroll(), self.passive);
        div()
            .id(id)
            .role(Role::Group)
            .aria_label(label)
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
    }

    /// One match with the words around it. `file` names the file it is in when
    /// the list covers more than one.
    pub(super) fn match_row(
        &self,
        control: Control,
        index: usize,
        excerpt: Excerpt,
        current: bool,
        action: Action,
        file: Option<&str>,
    ) -> AnyElement {
        let (kind, tone) = if current {
            (ButtonKind::Selected, HighlightTone::Cool)
        } else {
            (ButtonKind::Quiet, HighlightTone::Warm)
        };
        let name = copy::result_name(index + 1, &excerpt.text, current);
        let colors = self.p.theme.highlight(tone);
        let text = StyledText::new(excerpt.text).with_highlights([(
            excerpt.matched,
            HighlightStyle {
                color: Some(surfaces::color(colors.foreground)),
                background_color: Some(surfaces::color(colors.background)),
                ..Default::default()
            },
        )]);
        let key = control.into();
        let row = self
            .button(key, copy::RESULTS, kind, action)
            .aria_label(name)
            .when_some(file, |row, file| row.aria_description(file.to_owned()))
            .w_full()
            .min_h(px(ROW_BUTTON))
            .py(px(7.))
            .px(px(7.))
            .justify_start()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .line_height(px(17.))
                    .line_clamp(3)
                    .text_ellipsis()
                    .child(text),
            );
        let holder = div().flex_none().child(row);
        let holder = if self.reveal == Some(key) {
            let scroll = super::display_scroll(self.scene.search.match_scroll(), self.passive);
            crate::gallery::patterns::reveal_control(holder, 0, &scroll)
        } else {
            holder
        };
        if self.scene.search.large.is_some() {
            WholeRow(holder).into_any_element()
        } else {
            holder.into_any_element()
        }
    }

    /// Where the results go. They take the sidebar's place beside the document,
    /// or stand under the row in a narrow window.
    pub(super) fn results_area(
        &self,
        sidebar: Option<Area>,
        client: (f32, f32),
        right: f32,
    ) -> Option<Area> {
        if self.scene.search.results == PanelMode::Closed {
            return None;
        }
        Some(sidebar.unwrap_or_else(|| results_sheet(client, right, self.find_bottom())))
    }

    pub(super) fn results_panel(&self, area: Area) -> Stateful<Div> {
        let search = &self.scene.search;
        let recipe = surfaces::recipe(
            self.p,
            if search.results == PanelMode::Sheet {
                SurfaceRole::SpaceSheet
            } else {
                SurfaceRole::Space
            },
        );
        let current = search.current();
        let groups = search.found.files().iter().map(|file| {
            let name = file.row.name();
            let spoken = file.row.accessible_name();
            let duplicate = search
                .found
                .files()
                .iter()
                .any(|other| other.row.id != file.row.id && other.row.same_name(file.row));
            div()
                .flex_none()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(("workspace-result-file", file.first))
                        .role(Role::Heading)
                        .aria_level(3)
                        .aria_label(spoken.clone())
                        .h(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(7.))
                        .text_size(px(search::TEXT_SIZE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(super::strip::document_icon(file.row))
                        .child(super::strip::filename(name).flex_1())
                        .children(duplicate.then(|| {
                            div()
                                .min_w_0()
                                .max_w(relative(0.5))
                                .truncate()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(rgb(self.p.quiet))
                                .child(file.row.details())
                        })),
                )
                .children(file.matches().map(|(index, excerpt)| {
                    let action = Action::Match {
                        index,
                        wrapped: false,
                    };
                    self.match_row(
                        Control::Hit(index),
                        index,
                        excerpt,
                        current == Some(index),
                        action,
                        Some(&spoken),
                    )
                }))
        });
        surfaces::paint(div(), recipe)
            .id("workspace-results")
            .absolute()
            .left(px(area.left))
            .top(px(area.top))
            .w(px(area.width))
            .h(px(area.height))
            .rounded(px(pell_design::placement::browser::PANEL_RADIUS))
            .p(px(pell_design::placement::browser::PANEL_PADDING))
            .overflow_hidden()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(LABEL_SIZE))
            .role(Role::Complementary)
            .aria_label(copy::RESULTS)
            .child(
                div()
                    .h(px(ROW_BUTTON))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(7.))
                    .child(
                        div()
                            .id("workspace-results-title")
                            .role(Role::Heading)
                            .aria_level(2)
                            .flex_none()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(copy::RESULTS),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(search::TEXT_SIZE))
                            .text_color(rgb(self.p.quiet))
                            .children(search.results_total()),
                    )
                    .child(self.row_button(
                        Control::HideResults,
                        Tool::CloseResults,
                        copy::CLOSE_RESULTS,
                        ButtonKind::Quiet,
                        search.view().hide_results().map(Action::Find),
                    )),
            )
            // Another document can be on screen while a quit is decided.
            .when(self.shows_document_find(), |panel| {
                panel.child(
                    self.match_list("workspace-result-rows", copy::RESULTS)
                        .flex_1()
                        .children(groups),
                )
            })
    }
}

struct FindHint(Palette);

impl Render for FindHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        island(self.0)
            .text_color(rgb(self.0.ink))
            .child(copy::open_hint(cfg!(target_os = "macos")))
    }
}

#[test]
fn wrap_preserves_the_live_anchor_and_current_hit() {
    use super::{Collection, Sample, reading::Command};

    let documents = Collection::new(Sample::Single);
    let mut search = Search::new();
    search.bind_document(&documents.view(), false);
    let open = search.view().open_from_reading();
    search.activate(open).expect("open Find");
    let field = search.view().target();
    assert!(search.finder.set_query(&field, "tide"));
    let hit = search.view().hits().next().expect("Harbor hit");
    let match_range = hit.range;
    search.activate(hit.select).expect("select tide");
    let wrap_at = |search: &mut Search, anchor| {
        for expected_wrap in [false, true] {
            assert_eq!(
                search
                    .change_reading(Command::Wrap)
                    .expect("toggle wrap")
                    .reveal,
                Some(anchor)
            );
            assert_eq!(search.wrap, expected_wrap);
            assert_eq!(search.view().anchor(), anchor);
            assert_eq!(
                search
                    .highlights()
                    .find(|(_, current)| *current)
                    .map(|(range, _)| range),
                Some(match_range.clone())
            );
        }
    };
    wrap_at(&mut search, match_range.start);

    search
        .change_reading(Command::SelectPassage)
        .expect("select final paragraph");
    let selected = search.view().reading_state();
    assert_ne!(selected.anchor(), match_range.start);
    wrap_at(&mut search, selected.anchor());
    assert_eq!(
        search.view().reading_state().selection(),
        selected.selection()
    );

    // A scroll report changes the viewport independently of the selection and hit.
    search.record_reading(0, selected.selection(), selected.zoom());
    assert_ne!(search.view().anchor(), selected.anchor());
    wrap_at(&mut search, 0);
}

#[test]
fn second_harbor_edit_restores_clean_close() {
    use super::{Collection, Sample, reading::Command};

    let mut documents = Collection::new(Sample::Single);
    let mut search = Search::new();
    search.bind_document(&documents.view(), false);
    for modified in [true, false] {
        let target = search
            .view()
            .revision_target()
            .expect("displayed Harbor revision");
        search
            .change_reading(Command::Edit(target))
            .expect("accepted edit");
        documents.update_harbor_modified(search.view().text());
        assert_eq!(documents.view().rows()[0].modified, modified);
    }
    let close = documents
        .view()
        .close(DocumentId::HarborNotes)
        .expect("clean Harbor close");
    assert!(documents.activate(close));
    assert!(documents.view().close_confirmation().is_none());
    assert!(documents.view().rows().is_empty());
}

#[test]
fn reading_state_returns_with_the_tab_and_is_dropped_when_the_tab_closes() {
    use super::reading::Command;
    use super::{Collection, Sample};
    use DocumentId::{HarborNotes, IslandNotes};

    let mut documents = Collection::new(Sample::Many);
    let original = documents.view().rows()[0].body();
    let mut search = Search::new();
    search.bind_document(&documents.view(), false);
    let edit = search.view().revision_target().expect("Harbor revision");
    assert!(search.change_reading(Command::Edit(edit)).is_some());
    documents.update_harbor_modified(search.view().text());
    let edited = search.view().text();
    assert_ne!(original, edited);
    search
        .change_reading(Command::SelectPassage)
        .expect("sample selection");
    search.change_reading(Command::Wrap).expect("unwrap");
    search.change_reading(Command::ZoomIn).expect("zoom");
    let saved = search.view().reading_state();

    let switch = documents.view().switch(IslandNotes).expect("other tab");
    assert!(documents.activate(switch));
    search.bind_document(&documents.view(), false);
    assert!(search.wrap);
    assert_eq!(search.view().reading_state().zoom(), Zoom::default());
    let switch = documents.view().switch(HarborNotes).expect("Harbor tab");
    assert!(documents.activate(switch));
    search.bind_document(&documents.view(), false);
    assert_eq!(search.view().text(), edited);
    assert!(!search.wrap);
    assert_eq!(search.view().reading_state().zoom(), saved.zoom());
    assert_eq!(search.view().reading_state().selection(), saved.selection());
    assert_eq!(search.view().anchor(), saved.anchor());
    search
        .change_reading(Command::ResetZoom)
        .expect("reset zoom");
    assert_eq!(search.view().reading_state().zoom(), Zoom::default());
    assert_eq!(search.view().anchor(), saved.anchor());

    let switch = documents.view().switch(IslandNotes).expect("other tab");
    assert!(documents.activate(switch));
    search.bind_document(&documents.view(), false);
    let close = documents.view().close(HarborNotes).expect("Harbor tab");
    assert!(documents.activate(close));
    let discard = documents
        .view()
        .close_confirmation()
        .expect("modified Harbor")
        .discard;
    assert!(documents.activate(discard));
    search.retain_tabs(&documents.view());
    assert!(documents.open_sample(HarborNotes, true));
    search.bind_document(&documents.view(), false);
    assert_eq!(search.view().text(), original);
    assert_eq!(search.view().anchor(), 0);
    assert!(search.view().reading_state().selection().is_none());
    assert!(search.wrap);
}

#[test]
fn large_find_routes_progress_and_raw_reveal_through_the_shared_row() {
    let mut search = Search::new();
    search.id = Some(DocumentId::HarborNotes);
    search.large = Some(Large::default());
    let open = search.view().open_from_reading();
    let effect = search.activate(open).expect("open Find");
    assert_eq!(search.apply_effect(effect), Some(Control::Query));
    let target = search.view().target();
    let large = search.large.as_mut().expect("Large sample");
    assert!(large.example.set_query(&target, "tide"));
    let batch = large.example.work().expect("first batch").scan();
    assert!(large.example.deliver(batch));

    // One file has no results to compare it with, only its own list.
    assert!(!search.accepts(Control::Results));
    assert!(search.accepts(Control::List));
    search.list = true;
    assert!(search.accepts(Control::Hit(1)));
    assert!(search.accepts(Control::SearchProgress));
    assert!(search.toggle_search(copy::progress::Phase::Searching));
    let hit = search.view().hits().nth(1).expect("partial boundary hit");
    let anchor = hit.range.start;
    let effect = search.activate(hit.select).expect("go to the hit");
    assert_eq!(effect.reveal, Some(anchor));
    search.toggle_raw();
    let large = search.large.as_ref().expect("Large sample");
    assert!(large.is_raw());
    let (start, bytes) = large.example.raw_page();
    assert!((start..start + bytes.len()).contains(&anchor));
    search.toggle_raw();
    assert_eq!(search.view().anchor(), anchor);
    let close = search.view().escape().expect("close Find");
    search.activate(close).expect("closed");
    assert!(!search.accepts(Control::SearchProgress));
    assert_eq!(
        search.highlights().next().expect("the match stays").0.start,
        anchor
    );
}

#[test]
fn closing_find_leaves_the_text_and_its_match_where_they_are() {
    let mut search = Search::new();
    search.id = Some(DocumentId::HarborNotes);
    search.finder.bind(Document {
        text: "Before tide and tide after",
        outline: &[],
    });
    let report = search.finder.begin_viewport_report();
    assert!(search.finder.record_anchor(&report, 2));
    let find = |search: &mut Search, query| {
        let open = search.view().open_from_reading();
        search.activate(open).expect("open Find");
        let target = search.view().target();
        assert!(search.finder.set_query(&target, query));
    };
    let close = |search: &mut Search| {
        let close = search.view().escape().expect("open Find");
        let effect = search.activate(close).expect("close Find");
        assert_eq!(effect.reveal, None);
        assert_eq!(search.apply_effect(effect), Some(Control::Reading));
    };
    // Typing alone goes nowhere and leaves nothing marked.
    find(&mut search, "tide");
    close(&mut search);
    assert!(!search.moved);
    assert_eq!(search.view().anchor(), 2);
    assert!(search.highlights().next().is_none());

    find(&mut search, "tide");
    search.reading.begin_at(2);
    let second = search.view().previous().expect("last match");
    assert_eq!(
        search.activate(second).expect("last match").reveal,
        Some(16)
    );
    assert!(search.moved);
    close(&mut search);
    assert!(!search.reading.has_origin());
    assert_eq!(search.view().anchor(), 16);
    let marked = search.highlights().collect::<Vec<_>>();
    assert_eq!(marked, vec![(16..20, true)]);

    let back = search.view().back().expect("the place before Find");
    assert_eq!(search.activate(back).expect("Back").reveal, Some(2));
    assert!(search.highlights().next().is_none());
}

#[test]
fn next_match_with_backup_warning_reveals_past_the_wrap_boundary() {
    let mut scene = Workspace::with_focus(Default::default());
    let row = scene.documents.view().rows()[0];
    scene.search.id = Some(row.id);
    scene.search.finder.bind(row.find_document());
    let open = scene.search.view().open_from_reading();
    scene.search.finder.activate(open).expect("open Quick Find");
    let target = scene.search.view().target();
    assert!(scene.search.finder.set_query(&target, "harbor"));
    let first = scene.search.view().next().expect("first harbor match");
    scene
        .search
        .finder
        .activate(first)
        .expect("select first match");
    let fail = scene
        .documents
        .view()
        .fail_checkpoint()
        .expect("fail local backup");
    assert!(scene.change(Action::Checkpoint(fail), Key::FailCheckpoint));

    let next = scene.search.view().next().expect("second harbor match");
    let effect = scene
        .activate_find(Control::Next.into(), next)
        .expect("move to second match");
    let hit = scene.search.view().hits().nth(1).expect("second match");
    assert!(hit.current);
    assert_eq!(effect.reveal, Some(hit.range.end));
    assert_eq!(scene.search.view().query(), "harbor");
}

#[test]
fn restored_quit_query_searches_the_fallback_document() {
    let mut search = Search::new();
    search.finder.bind(copy::HARBOR_NOTES);
    let open = search.view().open_from_reading();
    search.finder.activate(open).expect("open Quick Find");
    let target = search.view().target();
    assert!(search.finder.set_query(&target, "tide"));
    let next = search.view().next().expect("match in original document");
    search.finder.activate(next).expect("select original match");
    let results = search.view().results().expect("Results command");
    search.finder.activate(results).expect("open Results");
    let (surface, query) = search.open_query().expect("query before quitting");

    search.finder.bind(Document {
        text: "Low tide",
        outline: &[],
    });
    let effect = search
        .restore_query(surface, &query)
        .expect("restore Results query");
    assert_eq!(effect.focus, Some(Focus::ResultsQuery));
    assert_eq!(search.view().query(), "tide");
    let hit = search
        .view()
        .hits()
        .next()
        .expect("match in fallback document");
    assert_eq!(hit.range, 4..8);
    assert!(!hit.current);
}

#[cfg(test)]
pub(super) fn search_scene(query: &str) -> Workspace {
    use super::{Collection, Sample};

    let mut scene = Workspace::with_focus(HashMap::new());
    scene.documents = Collection::new(Sample::Many);
    scene.sample = Some(Sample::Many);
    scene.search.bind_document(&scene.documents.view(), false);
    let open = scene.search.view().open_from_reading();
    let effect = scene.activate_find(Control::Open.into(), open);
    assert_eq!(effect.expect("open Find").focus, Some(Focus::QuickQuery));
    let target = scene.search.view().target();
    assert!(scene.search.finder.set_query(&target, query));
    scene
}

#[cfg(test)]
pub(super) fn show_results(scene: &mut Workspace) {
    let results = scene.search.view().results().expect("results command");
    scene
        .activate_find(Control::Results.into(), results)
        .expect("show results");
    scene.refresh_results();
}

/// What the window asks for, as it does before each frame.
#[cfg(test)]
fn present(scene: &mut Workspace, width: f32) -> super::files::Shown {
    let shown = scene.shown(width);
    scene.show(shown, width);
    shown
}

#[test]
fn closing_find_brings_files_back_unless_the_reader_went_to_a_match() {
    use PanelMode::{Closed, Dock, Sheet};

    for width in [430., 734., 735., 1080.] {
        let wide = width >= 735.;
        for (files, full) in [(false, false), (true, false), (true, true)] {
            for results in [false, true] {
                for goes in [false, true] {
                    let mut scene = search_scene("tide");
                    let close = scene.search.view().close().expect("open Find");
                    scene.activate_find(Control::Close.into(), close);
                    (scene.files_open, scene.files_full) = (files, full);
                    scene.files.preferred = 300.;
                    scene.file_state.tree.set_filter("notes");
                    scene.file_state.git_open = true;
                    let scrolled = gpui::point(px(0.), px(-34.));
                    scene.files.scroll.set_offset(scrolled);
                    let rows = scene.file_state.tree.rows();
                    let before = present(&mut scene, width);
                    let covered = if wide { Dock } else { Sheet };
                    assert_eq!(before.files, if files { covered } else { Closed });
                    assert_eq!((before.full, scene.full), (full, full));

                    let open = scene.search.view().open_from_reading();
                    scene
                        .activate_find(Control::Open.into(), open)
                        .expect("open Find");
                    let target = scene.search.view().target();
                    assert!(scene.search.finder.set_query(&target, "tide"));
                    if results {
                        show_results(&mut scene);
                    }
                    let find = present(&mut scene, width);
                    assert!(!find.full);
                    assert_eq!(find.files == Dock, wide && files && !results);
                    assert_eq!(find.results != Closed, results);
                    assert!(scene.accepts(scene.epoch, Control::Query.into()));
                    if goes {
                        let next = scene.search.step(true).expect("a match");
                        match next {
                            Action::Find(next) => {
                                scene.activate_find(Control::Next.into(), next);
                            }
                            Action::Match { index, .. } => {
                                scene.open_match(Control::Next.into(), index);
                            }
                            _ => panic!("expected a step"),
                        }
                        // Nothing covers the match in a narrow window.
                        let shown = present(&mut scene, width);
                        assert_eq!(shown.results == Closed, !(wide && results));
                    }

                    let close = scene.search.view().escape().expect("open Find");
                    let effect = scene
                        .activate_find(Control::Escape.into(), close)
                        .expect("close Find");
                    assert_eq!(effect.reveal, None);
                    let after = present(&mut scene, width);
                    if goes {
                        assert!(!after.full);
                        assert_eq!(after.files == Dock, wide && files);
                        assert_ne!(after.files, Sheet);
                    } else {
                        assert_eq!(after, before);
                    }
                    assert_eq!(scene.files.preferred, 300.);
                    assert_eq!(scene.file_state.tree.filter(), "notes");
                    assert_eq!(scene.file_state.tree.rows(), rows);
                    assert!(scene.file_state.git_open);
                    assert_eq!(scene.files.scroll.offset(), scrolled);
                }
            }
        }
    }
}

#[test]
fn the_ruler_only_offers_matches_in_the_active_search() {
    let mut scene = search_scene("e");
    let switch = scene
        .documents
        .view()
        .switch(DocumentId::Survey)
        .expect("Survey");
    assert!(scene.documents.activate(switch));
    scene.search.follow(&scene.documents.view());
    scene.search.ruler.shown = true;
    let last = scene.search.view().sections()[6]
        .marks
        .first()
        .expect("Next count");
    let stale = last.select.clone();
    show_results(&mut scene);
    present(&mut scene, 1080.);
    let (summary, partial) = scene.search.summary();
    assert!(partial);
    assert_eq!(summary.count(partial), "80+");
    assert!(scene.search.view().hits().next().is_none());
    assert!(!scene.open_markers(Some(6)));
    assert!(
        scene
            .activate_find(Control::Mark(0).into(), stale)
            .is_none()
    );
    for (forward, index) in [(true, 0), (false, copy::MATCH_LIMIT - 1)] {
        assert!(
            matches!(scene.search.step(forward), Some(Action::Match { index: at, wrapped: false }) if at == index)
        );
    }
    assert!(scene.search.accepts(Control::List));
    assert!(scene.search.hide_results());
    assert!(scene.open_markers(Some(6)));
    let hit = scene.search.view().sections()[6].marks[0].select.clone();
    scene
        .activate_find(Control::Mark(0).into(), hit)
        .expect("local hit");
    assert!(scene.search.current().is_some());
    show_results(&mut scene);
    assert_eq!(scene.search.current(), None);
    assert!(!scene.open_markers(Some(6)));
}

#[test]
fn the_last_included_section_hit_wraps_to_the_first_global_result() {
    let mut scene = search_scene("e");
    let earlier = scene.documents.view().rows()[0];
    let switch = scene
        .documents
        .view()
        .switch(DocumentId::Survey)
        .expect("Survey");
    assert!(scene.documents.activate(switch));
    scene.search.follow(&scene.documents.view());
    let results = scene.search.view().results().expect("results command");
    scene
        .activate_find(Control::Results.into(), results)
        .expect("show results");
    let survey = scene
        .documents
        .view()
        .rows()
        .iter()
        .find(|row| row.id == DocumentId::Survey)
        .copied()
        .expect("Survey");
    const PREFIX: &str = match std::str::from_utf8(&[b'e'; copy::MATCH_LIMIT - 1]) {
        Ok(text) => text,
        Err(_) => panic!("ASCII fixture"),
    };
    let search = &mut scene.search;
    let text = search.view().text();
    let stale = search.view().sections()[6].marks[0].select.clone();
    assert!(
        search
            .found
            .update("e", [(earlier, PREFIX), (survey, text)])
    );
    search.found.scope_hits(&mut search.finder, survey.id, true);
    assert!(search.finder.activate(stale).is_none());
    assert!(search.view().sections()[6].marks.is_empty());
    let last = search.view().sections()[0].marks[0].select.clone();
    search.activate(last).expect("last included hit");
    assert_eq!(search.current(), Some(copy::MATCH_LIMIT - 1));
    assert!(matches!(
        search.step(true),
        Some(Action::Match {
            index: 0,
            wrapped: true
        })
    ));
    assert!(
        matches!(search.step(false), Some(Action::Match { index, wrapped: false }) if index == copy::MATCH_LIMIT - 2)
    );
}

#[test]
fn a_result_opens_its_file_and_keeps_the_search() {
    for width in [430., 1080.] {
        let mut scene = search_scene("tide");
        show_results(&mut scene);
        present(&mut scene, width);
        let first = scene.search.id.expect("open document");
        let files = scene.search.found.files();
        assert!(files.len() > 1, "the sample has matches in other files");
        let other = files
            .iter()
            .find(|file| file.row.id != first)
            .expect("another file");
        let (id, index) = (other.row.id, other.first);
        let total = scene.search.found.total();
        let origin = Key::from(Control::Hit(index));
        assert!(scene.accepts(scene.epoch, origin));

        let scrolled = gpui::point(px(0.), px(-69.));
        scene.search.local_scroll.set_offset(scrolled);
        scene.search.match_scroll().set_offset(scrolled);
        let effect = scene.open_match(origin, index).expect("open the result");
        assert_eq!(scene.search.match_scroll().offset(), scrolled);
        assert_eq!(
            scene.search.local_scroll.offset(),
            gpui::point(px(0.), px(0.))
        );
        let hit = scene.search.found.get(index).expect("same result");
        assert_eq!(effect.reveal, Some(hit.range.start));
        assert_eq!(scene.documents.view().active(), Some(id));
        assert_eq!(scene.search.id, Some(id));
        assert_eq!(scene.search.view().query(), "tide");
        assert!(scene.search.across());
        assert_eq!(scene.search.current(), Some(index));
        scene.refresh_results();
        assert_eq!(scene.search.found.total(), total);
        let narrow = width < 735.;
        // The dock keeps focus on the result, which is still on screen.
        assert_eq!(effect.focus, narrow.then_some(Focus::QuickQuery));
        present(&mut scene, width);
        assert_eq!(scene.accepts(scene.epoch, origin), !narrow);

        // Next goes on through the other files, listed or not.
        let Some(Action::Match { index: next, .. }) = scene.search.step(true) else {
            panic!("expected the next result");
        };
        assert_eq!(next, (index + 1) % total);
        // The field still belongs to this search.
        assert!(scene.search.change_query("harbor"));
        assert_eq!(
            scene.search.match_scroll().offset(),
            gpui::point(px(0.), px(0.))
        );
    }
}

#[test]
fn a_narrow_window_hides_results_after_a_choice_until_they_are_asked_for() {
    let mut scene = search_scene("tide");
    show_results(&mut scene);
    assert_eq!(present(&mut scene, 734.).results, PanelMode::Sheet);
    scene
        .open_match(Control::Hit(0).into(), 0)
        .expect("go to a result");
    assert_eq!(present(&mut scene, 734.).results, PanelMode::Closed);
    // With room beside the document the results need not hide.
    assert_eq!(present(&mut scene, 735.).results, PanelMode::Dock);
    scene
        .open_match(Control::Hit(1).into(), 1)
        .expect("go to a result beside the document");
    assert_eq!(present(&mut scene, 735.).results, PanelMode::Dock);
    assert_eq!(present(&mut scene, 734.).results, PanelMode::Closed);
    assert!(scene.change(Action::ShowResults, Control::Results.into()));
    assert_eq!(present(&mut scene, 734.).results, PanelMode::Sheet);

    // The list of this file takes over from the results.
    assert!(scene.change(Action::ToggleMatches, Control::List.into()));
    assert!(!scene.search.across());
    assert!(scene.search.lists());
    let hit = scene.search.view().hits().next().expect("listed match");
    let effect = scene
        .activate_find(Control::Hit(0).into(), hit.select)
        .expect("go to the match");
    assert_eq!(effect.focus, Some(Focus::QuickQuery));
    assert!(!scene.search.lists(), "a list never covers the match");
}

#[test]
fn results_total_is_static_accessible_text_only_for_a_visible_query() {
    use gpui::{Element, accesskit};

    let total = |search: &Search| {
        let text = search.results_total().expect("visible results count");
        assert_eq!(text.a11y_role(), Some(Role::Label));
        let mut node = accesskit::Node::new(Role::Label);
        text.write_a11y_info(&mut node);
        assert_eq!(node.live(), None);
        assert!(!node.supports_action(accesskit::Action::Focus));
        node.value().expect("spoken count").to_owned()
    };

    let mut scene = search_scene("tide");
    show_results(&mut scene);
    present(&mut scene, 430.);
    assert_eq!(
        total(&scene.search),
        copy::files::total(&scene.search.found)
    );
    present(&mut scene, 1080.);
    let target = scene.search.view().target();
    for (query, expected) in [
        ("gauge", Some("1 match in 1 file")),
        ("no such passage", Some("0 matches in 0 files")),
        ("", None),
        ("   ", None),
    ] {
        assert!(scene.search.finder.set_query(&target, query));
        scene.refresh_results();
        if let Some(expected) = expected {
            assert_eq!(total(&scene.search), expected);
        } else {
            assert!(scene.search.results_total().is_none());
        }
    }
    assert!(scene.search.finder.set_query(&target, "e"));
    scene.refresh_results();
    scene
        .open_match(Control::Hit(0).into(), 0)
        .expect("first match");
    assert!(total(&scene.search).starts_with("80+ matches in "));
    let (summary, partial) = scene.search.summary();
    assert_eq!(summary.count(partial), "1 / 80+");
    scene.close_find();
    present(&mut scene, 1080.);
    assert!(scene.search.results_total().is_none());
}

#[test]
fn new_results_start_at_the_first_file_and_keep_their_own_scroll() {
    let mut scene = search_scene("e");
    present(&mut scene, 430.);
    assert!(scene.change(Action::ToggleMatches, Control::List.into()));
    assert!(scene.search.lists());
    let top = gpui::point(px(0.), px(0.));
    let local = gpui::point(px(0.), px(-69.));
    scene.search.match_scroll().set_offset(local);
    for origin in [Control::Results, Control::HideResults] {
        for global in [top, gpui::point(px(0.), px(-138.))] {
            show_results(&mut scene);
            assert_eq!(present(&mut scene, 430.).results, PanelMode::Sheet);
            assert_eq!(scene.search.match_scroll().offset(), top);
            scene.search.match_scroll().set_offset(global);
            for width in [430., 735., 430.] {
                present(&mut scene, width);
                assert_eq!(scene.search.match_scroll().offset(), global);
            }
            let hide = scene.search.view().hide_results().expect("close results");
            scene
                .activate_find(origin.into(), hide)
                .expect("return to local matches");
            assert_eq!(present(&mut scene, 430.).results, PanelMode::Closed);
            assert!(scene.search.lists());
            assert_eq!(scene.search.match_scroll().offset(), local);
        }
    }

    show_results(&mut scene);
    scene.search.field_target = Some(scene.search.view().target());
    assert!(scene.search.change_query("tide"));
    assert!(scene.search.hide_results());
    assert_eq!(scene.search.match_scroll().offset(), top);
}

#[test]
fn compact_results_leave_the_footer_and_find_row_available_on_resize() {
    use super::Sample;
    let mut scene = search_scene("tide");
    show_results(&mut scene);
    for width in [430., 735., 734.] {
        let sheet = present(&mut scene, width).results == PanelMode::Sheet;
        assert_eq!(sheet, width < 735.);
        assert_eq!(scene.accepts(scene.epoch, Control::Reading.into()), !sheet);
        assert_eq!(
            scene.search.find_focus(Control::Reading),
            if sheet {
                Control::Query
            } else {
                Control::Reading
            }
        );
        for key in [
            Control::Query.into(),
            Control::Hit(0).into(),
            Control::HideResults.into(),
            Key::Sample(Sample::Single),
            Key::Sample(Sample::Many),
            Key::Large,
            Key::SampleCommands,
        ] {
            assert!(scene.accepts(scene.epoch, key), "{key:?} at {width}");
        }
    }
    for height in [390., 340.] {
        let row = row_bottom(5., 0.);
        let sheet = results_sheet((430., height), 10., px(row));
        assert!(sheet.top > row && sheet.height > ROW_BUTTON);
        assert!(sheet.top + sheet.height < height - super::large::FOOTER_INSET - GROUP);
    }
    scene.open_match(Control::Hit(0).into(), 0).expect("result");
    assert_eq!(present(&mut scene, 430.).results, PanelMode::Closed);
    assert!(scene.accepts(scene.epoch, Control::Reading.into()));
}

#[test]
fn files_and_full_sidebar_take_over_from_find() {
    // A narrow window shows one or the other.
    let mut scene = search_scene("tide");
    scene.files_full = true;
    present(&mut scene, 430.);
    assert!(scene.accepts(scene.epoch, Key::Files));
    assert!(scene.change(Action::OpenFiles, Key::Files));
    assert!(!scene.search.finding());
    let shown = present(&mut scene, 430.);
    assert_eq!((shown.files, shown.full), (PanelMode::Sheet, true));

    // A wide one goes back from the results to Files and keeps the search.
    let mut scene = search_scene("tide");
    show_results(&mut scene);
    present(&mut scene, 1080.);
    assert!(scene.change(Action::OpenFiles, Key::Files));
    assert!(scene.search.finding() && !scene.search.across());
    assert_eq!(present(&mut scene, 1080.).files, PanelMode::Dock);

    assert!(scene.accepts(scene.epoch, Key::Full));
    assert!(scene.change(Action::ToggleFull, Key::Full));
    assert!(!scene.search.finding());
    assert!(present(&mut scene, 1080.).full);
    // The document is covered, and the header is not.
    for control in [Control::Reading, Control::Back, Control::Marker] {
        assert!(!scene.accepts(scene.epoch, control.into()));
    }
    for key in [Key::Files, Key::More, Key::Full, Control::Open.into()] {
        assert!(scene.accepts(scene.epoch, key), "{key:?}");
    }
    assert!(!scene.accepts(scene.epoch, Key::SampleCommands));
    assert!(scene.change(Action::ToggleFull, Key::Full));
    assert!(!present(&mut scene, 1080.).full);
}

#[test]
fn files_filter_escape_leaves_find_open_beside_it() {
    let mut scene = search_scene("harbor");
    scene.files_open = true;
    present(&mut scene, 1080.);
    assert!(field_handles_escape(Some(Key::FilesFilter)));
    assert!(field_handles_escape(Some(Control::Query.into())));
    assert!(!field_handles_escape(Some(Control::Reading.into())));
    assert!(scene.accepts(scene.epoch, Key::FilesFilter));
    assert!(scene.change(Action::DismissFiles, Key::FilesFilter));
    assert!(!scene.files_open);
    assert!(matches!(scene.pending, Some(Destination::AfterFiles)));
    assert_eq!(scene.search.view().surface(), Surface::Quick);
    assert_eq!(scene.search.view().query(), "harbor");
}

#[test]
fn the_rail_clears_the_find_close_button_and_the_local_list() {
    let guide = px(89.);
    let height = px(720.);
    let row = px(row_bottom(5., 0.));
    assert_eq!(rail_top(guide, None, false, height), guide);
    assert!(rail_top(guide, Some(row), false, height) > row);
    for height in [height, px(390.)] {
        let top = rail_top(guide, Some(row), true, height);
        assert!(top > row + px(LIST_GAP) + list_height(height, row));
        assert!(top < super::large::reading_bottom(height));
    }
}

#[test]
fn the_row_keeps_its_width_until_the_document_is_narrower() {
    for editor in [430., 734., 1080.] {
        assert_eq!(row_width(editor), 398.);
    }
    assert_eq!(row_width(320.), 300.);
    assert_eq!(row_width(0.), 0.);
    let resting = row_bottom(5., 0.);
    assert_eq!(resting, 93.);
    assert_eq!(row_bottom(5., 34.), resting + 34.);
}

#[test]
fn an_edit_while_find_is_open_stays_in_view_after_closing() {
    use super::reading::Command;

    for (width, files) in [(430., true), (1080., true), (1080., false)] {
        let mut scene = search_scene("tide");
        (scene.files_open, scene.files_full) = (files, files);
        show_results(&mut scene);
        present(&mut scene, width);
        scene.search.change_reading(Command::ZoomIn).expect("zoom");
        assert_eq!(scene.search.view().anchor(), 0);
        scene.search.reading.begin_at(0);
        let edit = scene.search.view().revision_target().expect("Harbor text");
        let effect = scene
            .search
            .change_reading(Command::Edit(edit))
            .expect("edit");
        let edited = scene.search.view().text();
        let gauge = edited.find("gauge").expect("changed word") + "gauge".len();
        assert_eq!(effect.reveal, Some(gauge));
        assert_eq!(scene.search.apply_effect(effect), None);
        let shown = present(&mut scene, width);
        assert_eq!(shown.results == PanelMode::Closed, width < 735.);

        scene.close_find();
        assert!(!scene.search.reading.has_origin());
        let after = present(&mut scene, width);
        assert!(!after.full, "Files would cover the caret");
        assert_eq!(after.files == PanelMode::Dock, files && width >= 735.);
        assert_eq!(scene.search.view().text(), edited);
        scene.search.place_text(shown.editor != after.editor);
        assert_eq!(scene.search.reading.pending_offset(), Some(gauge));
        assert_eq!(scene.search.view().anchor(), gauge);
    }
}

#[test]
fn asking_for_results_shows_them_at_once_after_a_match_or_an_edit() {
    use super::reading::Command;

    for edits in [false, true] {
        let mut scene = search_scene("tide");
        present(&mut scene, 734.);
        if edits {
            let edit = scene.search.view().revision_target().expect("Harbor text");
            assert!(scene.search.change_reading(Command::Edit(edit)).is_some());
        } else {
            let Some(Action::Find(next)) = scene.search.step(true) else {
                panic!("expected a match in this file");
            };
            scene
                .activate_find(Control::Next.into(), next)
                .expect("go to the match");
        }
        assert_eq!(present(&mut scene, 734.).results, PanelMode::Closed);
        show_results(&mut scene);
        assert_eq!(present(&mut scene, 734.).results, PanelMode::Sheet);
        assert!(scene.accepts(scene.epoch, Control::Hit(0).into()));
    }

    // Results beside the match still leave it in view once the window narrows.
    let mut scene = search_scene("tide");
    present(&mut scene, 735.);
    let Some(Action::Find(next)) = scene.search.step(true) else {
        panic!("expected a match in this file");
    };
    scene.activate_find(Control::Next.into(), next);
    show_results(&mut scene);
    assert_eq!(present(&mut scene, 735.).results, PanelMode::Dock);
    assert_eq!(present(&mut scene, 734.).results, PanelMode::Closed);
}

#[test]
fn closing_find_forgets_where_it_began_even_if_the_text_never_moved() {
    for (finding, reflow, kept) in [
        (true, false, true),
        (true, true, true),
        (false, false, false),
        (false, true, false),
    ] {
        let mut scene = search_scene("tide");
        scene.search.reading.begin_at(0);
        if !finding {
            scene.close_find();
        }
        scene.search.place_text(reflow);
        assert_eq!(scene.search.reading.has_origin(), kept);
    }
}

#[test]
fn an_unchanged_frame_does_not_gather_the_results_again() {
    use super::{
        docs::{self, Space},
        library::tree::Item,
        reading::Command,
    };

    // Each change searches once, and the frames after it do nothing.
    fn searches_once(scene: &mut Workspace, change: &str) -> usize {
        assert!(scene.refresh_results(), "{change}");
        assert!(!scene.refresh_results(), "after {change}");
        scene.search.found.total()
    }
    let decide = |scene: &mut Workspace, decision: Option<docs::Decision>| {
        assert!(scene.documents.activate(decision.expect("decision")));
        scene.search.follow(&scene.documents.view());
    };

    let mut scene = search_scene("gauge");
    show_results(&mut scene);
    assert!(!scene.refresh_results());
    assert_eq!(scene.search.found.total(), 1);

    assert_eq!(scene.search.collections, 1);
    let target = scene.search.view().target();
    for query in ["tide", "", "gauge"] {
        assert!(scene.search.finder.set_query(&target, query));
        assert_eq!(scene.refresh_results(), !query.is_empty());
        assert!(!scene.refresh_results());
        assert_eq!(scene.search.collections, 1);
    }
    assert_eq!(scene.search.found.total(), 1);

    // Editing adds a match to this file, and Undo takes it away.
    for (total, collections) in [(2, 2), (1, 3)] {
        let edit = scene.search.view().revision_target().expect("Harbor text");
        assert!(scene.search.change_reading(Command::Edit(edit)).is_some());
        assert_eq!(searches_once(&mut scene, "an edit"), total);
        assert_eq!(scene.search.collections, collections);
    }

    // What the folders show is not what a search covers.
    scene.file_state.tree.set_filter("nothing here");
    assert!(!scene.refresh_results());

    let target = scene.search.view().target();
    assert!(scene.search.finder.set_query(&target, "tide"));
    assert!(searches_once(&mut scene, "a query") > 1);

    let active = scene.search.id.expect("open document");
    let later = scene.documents.view().move_later(active);
    decide(&mut scene, later);
    searches_once(&mut scene, "a moved tab");

    assert!(scene.documents.new_note().is_some());
    scene.search.follow(&scene.documents.view());
    searches_once(&mut scene, "a new note");
    let note = scene.documents.view().active().expect("new note");
    let close = scene.documents.view().close(note);
    decide(&mut scene, close);
    searches_once(&mut scene, "a closed tab");

    let space = scene.documents.view().switch_space(Space::Journal);
    decide(&mut scene, space);
    scene.browse_space(Space::Journal);
    searches_once(&mut scene, "another space");

    let rows = scene.file_state.tree.rows();
    let missing = rows.iter().find(|row| row.item == Item::Missing);
    let node = missing.expect("missing reference").node;
    let tree = &mut scene.file_state.tree;
    assert!(tree.reconnect(node, DocumentId::Checklist));
    searches_once(&mut scene, "a repaired reference");
    let mut files = scene.search.found.files().iter();
    assert!(files.any(|file| file.row.id == DocumentId::Checklist));
}
