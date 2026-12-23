use super::{
    Action, Key, Scene, Workspace,
    files::{Panel, PanelFrame, PanelMode},
    large::{Large, STATUS_LINE, SUMMARY_TOP},
    result_row::WholeRow,
};
use crate::{
    ButtonKind, Host, controls,
    field::{Event, TextField},
    icon::{IconSize, LEAD, side, text_icon, text_lead},
    island, modal, surfaces,
};
use copy::{Document, Effect, Finder, Focus, Intent, Surface};
use gpui::{
    Context, Div, Entity, HighlightStyle, KeyDownEvent, Pixels, Render, Role, Stateful, StyledText,
    Window, div, prelude::*, px, rgb,
};
use pell_design::{
    CONTROL_HEIGHT,
    appearance::{HighlightTone, SurfaceRole},
    placement::panels::{self, Side},
};
pub(super) use pell_views::presentation::gallery_find as copy;
use pell_views::presentation::{field::Field, gallery_documents::DocumentId};
use pell_views::source::{Affinity, Anchor, Selection, Zoom};
use pell_views::tool::Tool;
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Control {
    Reading,
    Marker,
    Open,
    Query,
    Previous,
    Next,
    Results,
    Close,
    Escape,
    Back,
    SearchProgress,
    Outline,
    Hit(usize),
    Splitter,
}

impl From<Control> for Key {
    fn from(control: Control) -> Self {
        Self::Find(control)
    }
}

fn field_handles_escape(focused: Option<Key>) -> bool {
    matches!(focused, Some(Key::FilesFilter | Key::Find(Control::Query)))
}

#[test]
fn files_filter_escape_leaves_docked_find_open() {
    let mut scene = Workspace::with_focus(HashMap::new());
    scene.files_open = true;
    scene.files.mode = PanelMode::Dock;
    scene.search.panel.mode = PanelMode::Dock;

    let row = scene.documents.view().rows()[0];
    scene.search.finder.bind(row.find_document());
    let open = scene.search.view().open_from_reading();
    scene.search.finder.activate(open).expect("open Find");
    let target = scene.search.view().target();
    assert!(scene.search.finder.set_query(&target, "harbor"));
    let results = scene.search.view().results().expect("Results command");
    scene.search.finder.activate(results).expect("open Results");

    assert!(field_handles_escape(Some(Key::FilesFilter)));
    assert!(field_handles_escape(Some(Control::Query.into())));
    assert!(!field_handles_escape(Some(Control::Reading.into())));
    assert!(scene.accepts(scene.epoch, Key::FilesFilter));
    assert!(scene.change(Action::DismissFiles, Key::FilesFilter));
    assert!(!scene.files_open);
    assert!(matches!(
        scene.pending,
        Some(super::Destination::AfterFiles)
    ));
    assert_eq!(scene.search.view().surface(), Surface::Results);
    assert_eq!(scene.search.view().query(), "harbor");
}

pub(super) fn controls() -> impl Iterator<Item = Key> {
    use Control::*;
    [
        Reading,
        Open,
        Previous,
        Next,
        Results,
        Close,
        Escape,
        Back,
        SearchProgress,
        Outline,
        Splitter,
    ]
    .into_iter()
    .chain((0..copy::MATCH_LIMIT).map(Hit))
    .map(Key::from)
}

pub(super) struct Search {
    pub(super) finder: Finder,
    pub(super) large: Option<Large>,
    pub(super) panel: Panel,
    pub(super) active_side: Side,
    pub(super) reading: super::reading::Reading,
    pub(super) id: Option<DocumentId>,
    saved: HashMap<DocumentId, (copy::reading::State, bool)>,
    pub(super) wrap: bool,
    field: Option<Entity<TextField>>,
    field_target: Option<copy::Target>,
    reverse: Option<bool>,
    pub(super) suspend_files_sheet: bool,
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

    fn activate(&mut self, intent: Intent, select_sheet_row: bool) -> Option<Effect> {
        self.report_viewport();
        let before = self.view().surface();
        let origin = self.view().anchor();
        let mut effect = self.activate_intent(intent)?;
        let after = self.view().surface();
        if self.large.is_none()
            && before == after
            && effect.reveal.is_some_and(|offset| offset != origin)
            && self.view().back().is_some()
        {
            self.reading.remember_back(origin);
        }
        if select_sheet_row && effect.reveal.is_some() {
            let view = self.view();
            let range = view.hits().find(|hit| hit.current)?.range;
            let close = view.close()?;
            self.activate_intent(close)?;
            self.committed = Some(range);
            self.suspend_files_sheet = true;
            effect.focus = Some(Focus::Reading);
        } else if after == Surface::Closed {
            if before != Surface::Closed {
                self.reading.forget_back_position();
                match &mut self.large {
                    Some(large) => large.example.restore_reading_origin(&mut effect),
                    None => self.finder.restore_reading_origin(&mut effect),
                }
            } else if effect.reveal.is_some() {
                self.committed = None;
            }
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

    fn apply_effect(&mut self, effect: Effect) -> Option<Control> {
        self.wrapped = effect.wrapped;
        if let Some(offset) = effect.reveal {
            self.reading.reveal(offset);
        }
        Some(match effect.focus? {
            Focus::Reading if self.panel.mode == PanelMode::Sheet && self.results() => {
                Control::Query
            }
            Focus::Reading => Control::Reading,
            Focus::More => Control::Open,
            Focus::QuickQuery => Control::Query,
            Focus::ResultsQuery => {
                self.active_side = Side::Trailing;
                Control::Query
            }
        })
    }

    pub(super) fn new() -> Self {
        Self {
            finder: Finder::new(Document {
                text: "",
                outline: &[],
            }),
            large: None,
            panel: Panel::for_side(Side::Trailing),
            active_side: Side::Leading,
            reading: super::reading::Reading::new(),
            id: None,
            saved: HashMap::new(),
            wrap: true,
            field: None,
            field_target: None,
            reverse: Some(false),
            suspend_files_sheet: false,
            wrapped: false,
            committed: None,
        }
    }

    pub(super) fn results(&self) -> bool {
        self.view().surface() == Surface::Results
    }

    pub(super) fn accepts(&self, control: Control) -> bool {
        let view = self.view();
        if self.id.is_none() {
            return false;
        }
        let sheet = self.panel.mode == PanelMode::Sheet;
        match control {
            Control::Open | Control::Reading => !sheet,
            Control::Marker => !sheet && view.hits().next().is_some(),
            Control::Back => view.back().is_some(),
            Control::SearchProgress => {
                view.surface() != Surface::Closed
                    && self.large.as_ref().is_some_and(Large::can_toggle_search)
            }
            Control::Outline => {
                self.panel.mode != PanelMode::Closed && view.outline().next().is_some()
            }
            Control::Query => {
                view.surface() == Surface::Quick || self.panel.mode != PanelMode::Closed
            }
            Control::Escape => view.surface() != Surface::Closed,
            Control::Close => view.surface() == Surface::Quick,
            Control::Previous => view.previous().is_some(),
            Control::Next => view.next().is_some(),
            Control::Results => view.results().is_some(),
            Control::Hit(index) => {
                self.panel.mode != PanelMode::Closed && view.hits().nth(index).is_some()
            }
            Control::Splitter => self.panel.mode == PanelMode::Dock,
        }
    }

    pub(super) fn sheet_focus(
        &self,
        current: Option<Key>,
        reverse: bool,
        footer: impl IntoIterator<Item = Key>,
    ) -> Key {
        use Control::*;
        let keys: Vec<_> = [Escape, Query, Previous, Next, SearchProgress, Back, Outline]
            .into_iter()
            .chain(self.view().hits().enumerate().map(|(index, _)| Hit(index)))
            .filter(|&key| self.accepts(key))
            .map(Key::from)
            .chain(footer)
            .collect();
        super::cycle_focus(&keys, current, reverse)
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
                self.panel.scroll.set_offset(gpui::point(px(0.), px(0.)));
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
        if reset {
            self.saved.clear();
        } else {
            self.report_viewport();
            if self.large.is_none()
                && let Some(id) = self.id
            {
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
        self.apply_effect(effect);
        self.panel.scroll = gpui::ScrollHandle::new();
        self.committed = None;
    }

    fn retain_tabs(&mut self, view: &super::View<'_>) {
        self.saved
            .retain(|id, _| view.rows().iter().any(|row| row.id == *id));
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

    pub(super) fn reflow(&mut self) {
        self.report_viewport();
        self.reading.forget_back_position();
        self.reading.reveal(self.view().anchor());
    }

    pub(super) fn layout(
        &self,
        width: Pixels,
        editor_min: f32,
        files: Option<f32>,
    ) -> panels::Layout {
        let mut layout = panels::fit(
            width.into(),
            editor_min,
            files,
            self.results().then_some(self.panel.preferred),
            self.active_side,
        );
        if self.suspend_files_sheet
            && layout
                .sheet
                .is_some_and(|sheet| sheet.side == Side::Leading)
        {
            layout.sheet = None;
        }
        layout
    }

    pub(super) fn focused_panel(&self, key: Option<Key>) -> Option<Side> {
        match key {
            Some(Key::Find(
                Control::Query
                | Control::Previous
                | Control::Next
                | Control::SearchProgress
                | Control::Escape
                | Control::Outline
                | Control::Hit(_)
                | Control::Splitter,
            )) if self.results() => Some(Side::Trailing),
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn panel(&self, side: Side) -> &Panel {
        match side {
            Side::Leading => &self.files,
            Side::Trailing => &self.search.panel,
        }
    }

    pub(super) fn panel_mut(&mut self, side: Side) -> &mut Panel {
        match side {
            Side::Leading => &mut self.files,
            Side::Trailing => &mut self.search.panel,
        }
    }

    pub(super) fn bind_finder(&mut self, force: bool, window: &mut Window, cx: &mut Context<Host>) {
        let view = self.documents.view();
        let active = view.active();
        self.search.retain_tabs(&view);
        if view.close_confirmation().is_some() || (!force && self.search.id == active) {
            return;
        }
        self.retire_find_field(window, cx);
        self.search.bind_document(&self.documents.view(), force);
        self.search.large = self.sample.is_none().then(Large::default);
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
        let Some(key) = self.search.apply_effect(effect) else {
            return;
        };
        if key == Control::Query {
            self.search.field_target = Some(self.search.view().target());
            if self.search.field.is_none() {
                let value = self.search.view().query().to_owned();
                let model = Field::new(&value, copy::QUERY_BYTES).expect("bounded Find query");
                let field = cx.new(|cx| TextField::new(model, window, cx));
                cx.subscribe_in(&field, window, |host, emitter, event, window, cx| {
                    host.find_field_event(emitter, event, window, cx);
                })
                .detach();
                self.focus
                    .insert(key.into(), field.read(cx).focus().clone());
                self.search.field = Some(field);
            }
        }
        self.pending = Some(super::Destination::Find(key));
    }

    pub(super) fn activate_find(&mut self, origin: Key, intent: Intent) -> Option<Effect> {
        let surface = self.search.view().surface();
        let select_sheet_row = self.search.panel.mode == PanelMode::Sheet
            && matches!(origin, Key::Find(Control::Hit(_)));
        let mut effect = self.search.activate(intent, select_sheet_row)?;
        let next = self.search.view().surface();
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
        if self.files_open
            && (next == Surface::Quick || surface == Surface::Quick && next == Surface::Closed)
        {
            self.search.suspend_files_sheet = true;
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
        let intent = match event {
            Event::Change(value) => {
                if emitter.read(cx).submittable() == Some(value.as_str()) {
                    let Some(target) = scene.search.field_target.as_ref() else {
                        return;
                    };
                    let accepted = match &mut scene.search.large {
                        Some(large) => large.example.set_query(target, value),
                        None => scene.search.finder.set_query(target, value),
                    };
                    if accepted {
                        scene.search.update_large_task(window, cx);
                        scene.search.wrapped = false;
                        scene
                            .search
                            .panel
                            .scroll
                            .set_offset(gpui::point(px(0.), px(0.)));
                        scene.epoch += 1;
                        scene.clear_press();
                        cx.notify();
                    }
                }
                return;
            }
            Event::Submit(value) if emitter.read(cx).submittable() == Some(value.as_str()) => {
                let view = scene.search.view();
                scene.search.reverse.and_then(|reverse| {
                    if reverse {
                        view.previous()
                    } else {
                        view.next()
                    }
                })
            }
            Event::Escape => scene.search.view().escape(),
            Event::Submit(_) => None,
        };
        if let Some(intent) = intent {
            let epoch = scene.epoch;
            self.workspace_action(
                epoch,
                Control::Query.into(),
                Action::Find(intent),
                window,
                cx,
            );
        }
    }

    pub(super) fn find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let origin = if control == Control::Open && scene.search.panel.mode == PanelMode::Sheet {
            Control::Query
        } else {
            control
        };
        if !scene.accepts(scene.epoch, origin.into()) {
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
                self.workspace_action(epoch, origin.into(), Action::Find(intent), window, cx);
            }
        }
    }
}

const FIND_ICON: IconSize = IconSize::Medium;

/// What the icons add to the width of Find, and of Back when it shows.
pub(super) fn icons_width(back: bool) -> f32 {
    let find = side(Tool::Find.icon(), FIND_ICON) + controls::LABEL_GAP;
    let back = if back { LEAD + controls::LABEL_GAP } else { 0. };
    find + back
}

impl Scene<'_, '_> {
    pub(super) fn find_trigger(&self) -> Stateful<Div> {
        let view = self.scene.search.view();
        let presented =
            view.surface() == Surface::Quick || self.scene.search.panel.mode != PanelMode::Closed;
        let kind = if presented {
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
            .child(text_icon(Tool::Find.icon(), FIND_ICON))
            .child(copy::FIND)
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

    fn find_input(&self) -> Stateful<Div> {
        if self.passive {
            let view = self.scene.search.view();
            let query = if view.query().is_empty() {
                copy::FIND_PROMPT
            } else {
                view.query()
            };
            return surfaces::paint(
                div().id("workspace-find-query-preview"),
                surfaces::recipe(self.p, SurfaceRole::Field),
            )
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(CONTROL_HEIGHT))
            .px(px(10.))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(query.to_owned());
        }
        let field = self.scene.search.field.as_ref().expect("open Find field");
        let empty = self.scene.search.view().query().is_empty();
        TextField::element(
            field,
            "workspace-find-query",
            copy::FIND_INPUT,
            self.p,
            self.keyboard,
            self.cx,
        )
        .flex_1()
        .min_w_0()
        .when(
            empty && self.focused != Some(Control::Query.into()),
            |input| {
                input.child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .text_color(rgb(self.p.quiet))
                        .child(gpui::Text::new_inaccessible(copy::FIND_PROMPT.into())),
                )
            },
        )
    }

    fn navigation(&self) -> [Stateful<Div>; 2] {
        let view = self.scene.search.view();
        [
            (
                Control::Previous,
                copy::PREVIOUS,
                copy::PREVIOUS_KEY,
                Tool::PreviousMatch,
                view.previous(),
            ),
            (
                Control::Next,
                copy::NEXT,
                copy::NEXT_KEY,
                Tool::NextMatch,
                view.next(),
            ),
        ]
        .map(|(key, label, shortcut, tool, intent)| {
            self.find_button(key, label, ButtonKind::Quiet, intent)
                .aria_keyshortcuts(shortcut)
                .w(px(28.))
                .min_w(px(28.))
                .px_0()
                .flex_none()
                .child(text_icon(tool.icon(), IconSize::Large))
        })
    }

    fn status(&self) -> Stateful<Div> {
        let view = self.scene.search.view();
        let summary = view.summary().label(view.partial());
        let label = if self.scene.search.wrapped {
            copy::wrapped_summary(&summary)
        } else {
            summary
        };
        div()
            .id("workspace-find-status")
            .role(Role::Status)
            .aria_label(label.clone())
            .a11y_synthetic_children(|builder| {
                builder
                    .parent_node()
                    .set_live(gpui::accesskit::Live::Polite)
            })
            .text_size(px(pell_design::LABEL_SIZE))
            .text_color(rgb(self.p.quiet))
            .when(self.scene.search.large.is_some(), |status| {
                status.min_w_0().line_height(px(STATUS_LINE))
            })
            .child(label)
    }

    fn outline(&self) -> Option<Stateful<Div>> {
        let view = self.scene.search.view();
        let entry = view.outline().next()?;
        Some(
            self.find_button(
                Control::Outline,
                copy::OUTLINE,
                ButtonKind::Quiet,
                Some(entry.jump),
            )
            .aria_label(copy::outline_name(entry.landmark.label))
            .child(text_lead(Tool::Outline.icon()))
            .child(copy::OUTLINE),
        )
    }

    pub(super) fn back(&self) -> Option<Stateful<Div>> {
        let intent = self.scene.search.view().back()?;
        Some(
            self.find_button(Control::Back, copy::BACK, ButtonKind::Quiet, Some(intent))
                .child(text_lead(Tool::Back.icon()))
                .child(copy::BACK_SHORT),
        )
    }

    pub(super) fn quick_find(&self, room: Pixels) -> Stateful<Div> {
        let view = self.scene.search.view();
        let recipe = surfaces::recipe(self.p, SurfaceRole::Menu);
        surfaces::paint(div().id("workspace-quick-find"), recipe)
            .w(super::quick_find_width(room))
            .p(px(recipe.geometry.inset))
            .flex()
            .flex_col()
            .flex_nowrap()
            .items_stretch()
            .block_mouse_except_scroll()
            .child(
                div()
                    .flex()
                    .gap(px(3.))
                    .child(self.find_input())
                    .children(self.navigation())
                    .child(
                        self.find_button(
                            Control::Close,
                            copy::CLOSE,
                            ButtonKind::Quiet,
                            view.close(),
                        )
                        .w(px(28.))
                        .min_w(px(28.))
                        .px_0()
                        .child(text_icon(Tool::CloseFind.icon(), IconSize::Medium)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .when(self.scene.search.large.is_some(), |row| {
                        row.flex_nowrap().min_h(px(SUMMARY_TOP + 2. * STATUS_LINE))
                    })
                    .when(self.scene.search.large.is_none(), |row| row.flex_wrap())
                    .items_center()
                    .justify_between()
                    .gap(px(3.))
                    .pt(px(SUMMARY_TOP))
                    .pl(px(6.))
                    .child(
                        self.status()
                            .when(self.scene.search.large.is_some(), |status| status.flex_1()),
                    )
                    .child(
                        self.find_button(
                            Control::Results,
                            copy::ALL_RESULTS,
                            ButtonKind::Quiet,
                            view.results(),
                        )
                        .text_color(rgb(self.p.accent))
                        .when(self.scene.search.large.is_some(), |button| {
                            button.flex_none()
                        })
                        .child(text_lead(Tool::AllResults.icon()))
                        .child(copy::ALL_RESULTS),
                    ),
            )
            .children(self.large_progress())
    }

    pub(super) fn results_panel(
        &self,
        bounds: panels::Bounds,
        client_start: Pixels,
        top: Pixels,
        window: &Window,
    ) -> Stateful<Div> {
        let view = self.scene.search.view();
        let whole_rows = self.scene.search.large.is_some();
        let dismiss = self
            .find_button(
                Control::Escape,
                copy::CLOSE_RESULTS,
                ButtonKind::Quiet,
                view.escape(),
            )
            .w(px(28.))
            .min_w(px(28.))
            .px_0()
            .child(text_icon(Tool::CloseResults.icon(), IconSize::Medium));
        let frame = PanelFrame {
            side: Side::Trailing,
            bounds,
            client_start,
            content_top: top,
        };
        if !self.shows_document_find() {
            return self.panel(frame, copy::RESULTS.to_owned(), dismiss, div(), window);
        }
        let scroll = super::display_scroll(&self.scene.search.panel.scroll, self.passive);
        let hits = view.hits().enumerate().map(|(index, hit)| {
            let kind = if hit.current {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            };
            let excerpt = hit.excerpt();
            let name = copy::result_name(index + 1, &excerpt.text, hit.current);
            let tone = if hit.current {
                HighlightTone::Cool
            } else {
                HighlightTone::Warm
            };
            let colors = self.p.theme.highlight(tone);
            let text = StyledText::new(excerpt.text).with_highlights([(
                excerpt.matched,
                HighlightStyle {
                    color: Some(surfaces::color(colors.foreground)),
                    background_color: Some(surfaces::color(colors.background)),
                    ..Default::default()
                },
            )]);
            let row = self
                .find_button(Control::Hit(index), copy::RESULTS, kind, Some(hit.select))
                .aria_label(name)
                .w_full()
                .min_h(px(28.))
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
            let holder = div().child(row);
            let holder = if self.reveal == Some(Control::Hit(index).into()) {
                crate::gallery::patterns::reveal_control(holder, 0, &scroll)
            } else {
                holder
            };
            if whole_rows {
                WholeRow(holder).into_any_element()
            } else {
                holder.into_any_element()
            }
        });
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .gap(px(3.))
                    .child(self.find_input())
                    .children(self.navigation()),
            )
            .child(self.status())
            .children(self.large_progress())
            .child(
                div()
                    .flex()
                    .gap(px(3.))
                    .children(self.outline())
                    .when(self.scene.search.panel.mode == PanelMode::Sheet, |row| {
                        row.children(self.back())
                    }),
            )
            .child(
                div()
                    .id("workspace-result-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .children(hits)
                    .when(whole_rows, |rows| rows.child(div().h(px(4.)))),
            );
        self.panel(frame, copy::RESULTS.to_owned(), dismiss, content, window)
    }
}

struct FindHint(crate::Palette);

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
    search.activate(open, false).expect("open Find");
    let field = search.view().target();
    assert!(search.finder.set_query(&field, "tide"));
    let hit = search.view().hits().next().expect("Harbor hit");
    let match_range = hit.range;
    search.activate(hit.select, false).expect("select tide");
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
fn large_find_routes_progress_and_raw_reveal_through_the_shared_surface() {
    let mut search = Search::new();
    search.id = Some(DocumentId::HarborNotes);
    search.large = Some(Large::default());
    let open = search.view().open_from_reading();
    let effect = search.activate(open, false).expect("open Quick Find");
    assert_eq!(search.apply_effect(effect), Some(Control::Query));
    let target = search.view().target();
    let large = search.large.as_mut().expect("Large sample");
    assert!(large.example.set_query(&target, "tide"));
    let batch = large.example.work().expect("first batch").scan();
    assert!(large.example.deliver(batch));

    let results = search.view().results().expect("open Results");
    let effect = search.activate(results, false).expect("open Results");
    assert_eq!(search.apply_effect(effect), Some(Control::Query));
    let narrow = search.layout(px(430.), panels::MIN_EDITOR_WIDTH, None);
    search.panel.update_mode(&narrow);
    assert!(matches!(search.panel.mode, PanelMode::Sheet));
    assert_eq!(
        search.sheet_focus(Some(Control::Next.into()), false, []),
        Control::SearchProgress.into()
    );
    assert!(search.toggle_search(copy::progress::Phase::Searching));
    let hit = search.view().hits().nth(1).expect("partial boundary hit");
    let anchor = hit.range.start;
    let effect = search.activate(hit.select, true).expect("commit hit");
    assert_eq!(search.apply_effect(effect), Some(Control::Reading));
    assert!(!search.accepts(Control::SearchProgress));
    search.toggle_raw();
    let large = search.large.as_ref().expect("Large sample");
    assert!(large.is_raw());
    let (start, bytes) = large.example.raw_page();
    assert!((start..start + bytes.len()).contains(&anchor));
    search.toggle_raw();
    assert_eq!(search.view().anchor(), anchor);
    assert_eq!(
        search.highlights().next().expect("committed hit").0.start,
        anchor
    );
}

#[test]
fn compact_commit_highlights_only_the_selected_same_line_match_and_cancel_restores_back() {
    let mut search = Search::new();
    search.finder.bind(Document {
        text: "Before tide and tide after",
        outline: &[],
    });
    let report = search.finder.begin_viewport_report();
    assert!(search.finder.record_anchor(&report, 2));
    let open = search.finder.view().open_from_reading();
    search.activate(open, false).expect("Quick Find");
    let target = search.finder.view().target();
    assert!(search.finder.set_query(&target, "tide"));
    let results = search.finder.view().results().expect("show Results");
    search.activate(results, false).expect("Results");
    let sheet = search.layout(px(430.), panels::MIN_EDITOR_WIDTH, None);
    search.panel.update_mode(&sheet);
    let hit = search.finder.view().hits().nth(1).expect("second hit");
    let effect = search
        .activate(hit.select, true)
        .expect("select and dismiss");
    assert_eq!(search.finder.view().surface(), Surface::Closed);
    assert_eq!(effect.reveal, Some(16));
    assert_eq!(search.apply_effect(effect), Some(Control::Reading));
    assert_eq!(
        search.highlights().collect::<Vec<_>>(),
        vec![(16..20, true)]
    );
    assert!(
        search
            .layout(px(430.), panels::MIN_EDITOR_WIDTH, Some(252.))
            .sheet
            .is_none()
    );

    let open = search.finder.view().open_from_reading();
    search.activate(open, false).expect("reopen Quick Find");
    let target = search.finder.view().target();
    assert!(search.finder.set_query(&target, "ide"));
    for offset in [8, 17] {
        let next = search.finder.view().next().expect("next match");
        assert_eq!(
            search.activate(next, false).expect("jump").reveal,
            Some(offset)
        );
    }
    let escape = search.finder.view().escape().expect("cancel Quick Find");
    let effect = search.activate(escape, false).expect("return to reading");
    assert_eq!(effect.reveal, Some(16));
    assert_eq!(search.apply_effect(effect), Some(Control::Reading));
    assert_eq!(
        search.highlights().collect::<Vec<_>>(),
        vec![(16..20, true)]
    );
    assert_eq!(search.finder.view().query(), "ide");

    let back = search.finder.view().back().expect("pre-Find Back");
    assert_eq!(search.activate(back, false).expect("Back").reveal, Some(2));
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

#[test]
fn results_reflow_keeps_the_query_and_saved_widths_as_panels_take_turns() {
    let mut search = Search::new();
    search.id = Some(DocumentId::HarborNotes);
    search.finder.bind(copy::HARBOR_NOTES);
    let open = search.finder.view().open_from_reading();
    search.finder.activate(open).expect("Quick Find");
    let target = search.finder.view().target();
    assert!(search.finder.set_query(&target, "tide"));
    let report = search.finder.begin_viewport_report();
    assert!(search.finder.record_anchor(&report, 29));
    let results = search.finder.view().results().expect("Results");
    let effect = search.finder.activate(results).expect("show Results");
    assert_eq!(search.apply_effect(effect), Some(Control::Query));
    let select = search.finder.view().hits().next().expect("result").select;
    let effect = search.finder.activate(select).expect("select a result");
    assert_eq!(search.apply_effect(effect), None);
    search.panel.preferred = 290.;
    let both = search.layout(px(1000.), panels::MIN_EDITOR_WIDTH, Some(270.));
    assert_eq!(both.leading.map(panels::Bounds::width), Some(270.));
    assert_eq!(both.trailing.map(panels::Bounds::width), Some(290.));
    let narrow = search.layout(px(430.), panels::MIN_EDITOR_WIDTH, Some(270.));
    assert!(narrow.leading.is_none() && narrow.trailing.is_none());
    assert_eq!(narrow.sheet.expect("Results sheet").side, Side::Trailing);
    search.panel.update_mode(&narrow);
    assert_eq!(
        search.sheet_focus(Some(Control::Escape.into()), false, []),
        Control::Query.into()
    );
    assert!(!search.accepts(Control::Open));

    search.active_side = Side::Leading;
    let leading = search.layout(px(780.), panels::MIN_EDITOR_WIDTH, Some(270.));
    search.panel.update_mode(&leading);
    assert_eq!(leading.collapsed, Some(Side::Trailing));
    assert!(!search.accepts(Control::Query));
    assert!(search.accepts(Control::Open));
    assert_eq!(search.finder.view().query(), "tide");
    assert!(search.finder.view().hits().next().expect("match").current);
    assert_eq!(search.panel.preferred, 290.);

    let back = search
        .finder
        .view()
        .back()
        .expect("Back to reading position");
    let effect = search
        .finder
        .activate(back)
        .expect("restore reading position");
    assert_eq!(effect.reveal, Some(29));
    assert_eq!(search.apply_effect(effect), Some(Control::Reading));
    assert_eq!(search.finder.view().anchor(), 29);
    assert_eq!(
        search.layout(px(780.), panels::MIN_EDITOR_WIDTH, Some(270.)),
        leading
    );
}
