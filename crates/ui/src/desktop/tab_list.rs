//! The searchable list of open tabs. `Tabs` owns it apart from the surface that
//! shows it. Today that is a page of the Files or overflow menu.
//! Focus stays in the filter or on a real row, so input methods and screen
//! readers follow the same target as Enter.
use super::Action;
use crate::{
    ButtonKind, Host, Palette, button,
    field::{Event, TextField},
    files, modal, surfaces,
};
use gpui::{
    AnyElement, Context, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, MouseDownEvent, Pixels,
    Role, ScrollStrategy, Stateful, Subscription, UniformListScrollHandle, Window, canvas, div,
    prelude::*, px, uniform_list,
};
use pell_design::CONTROL_HEIGHT;
use pell_views::{
    operations::OpenId,
    presentation::{field::Field, files::labels as text, shell::OpenTabs},
    window::WindowSessions,
};
use std::{collections::HashMap, ops::Range};

const FILTER_BYTES: usize = 256;
const ROW: f32 = CONTROL_HEIGHT;
/// The least a short window shows. The whole menu scrolls beyond this.
const MIN_ROWS: f32 = 2.;

pub(super) struct TabList {
    list: OpenTabs,
    field: Entity<TextField>,
    targets: HashMap<OpenId, Target>,
    /// Slots are never reused, so a press cannot land on a later tab. They
    /// count down to stay clear of a menu's own rows, which count up.
    next_slot: usize,
    scroll: UniformListScrollHandle,
    enter: EnterPress,
    _blur: Subscription,
}

/// Enter in the filter acts on release, so its repeats cannot reach the note.
/// Losing focus or pressing the pointer cancels it, even if focus returns.
#[derive(Default)]
struct EnterPress(Option<OpenId>);

impl EnterPress {
    fn cancel(&mut self) {
        self.0 = None;
    }

    /// Take the press. It counts only if Enter still means the same tab.
    fn release(&mut self, target: Option<OpenId>) -> Option<OpenId> {
        self.0.take().filter(|&id| target == Some(id))
    }
}

struct Target {
    slot: usize,
    focus: FocusHandle,
}

impl TabList {
    fn sync(&mut self, sessions: &WindowSessions, cx: &mut Context<Host>) -> bool {
        let items = sessions.items().map(|(id, screen)| (id, screen.details()));
        if !self.list.replace(items, sessions.active_id()) {
            return false;
        }
        let mut previous = std::mem::take(&mut self.targets);
        for id in self.list.ids() {
            let target = previous.remove(&id).unwrap_or_else(|| {
                let slot = self.next_slot;
                self.next_slot -= 1;
                Target {
                    slot,
                    focus: cx.focus_handle().tab_stop(true),
                }
            });
            self.targets.insert(id, target);
        }
        true
    }

    fn lead(&self) -> Option<OpenId> {
        self.list.row(self.list.lead()?).map(|tab| tab.id)
    }

    /// The tab Enter means now. None while composing, pasting or cutting.
    fn enter_target(&self, cx: &gpui::App) -> Option<OpenId> {
        if self.field.read(cx).submittable()? == self.list.query() {
            self.lead()
        } else {
            None
        }
    }

    fn reveal_lead(&self, strategy: ScrollStrategy) {
        if let Some(lead) = self.list.lead() {
            self.scroll.scroll_to_item(lead, strategy);
        }
    }

    fn focused_row(&self, window: &Window) -> Option<usize> {
        self.list
            .rows()
            .position(|tab| self.targets[&tab.id].focus.is_focused(window))
    }

    fn focus(&self, cx: &gpui::App) -> FocusHandle {
        self.field.read(cx).focus().clone()
    }

    fn disarm(&mut self) {
        self.enter.cancel();
    }
}

/// Focus order in a menu with a tab list. Controls surround the filter and rows.
#[derive(Clone, Copy)]
struct Order {
    before: usize,
    rows: usize,
    after: usize,
    lead: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Control(usize),
    Filter,
    Row(usize),
}

impl Order {
    fn count(self) -> usize {
        self.before + 1 + self.rows + self.after
    }

    fn index(self, stop: Stop) -> usize {
        match stop {
            Stop::Control(i) if i < self.before => i,
            Stop::Control(i) => i + 1 + self.rows,
            Stop::Filter => self.before,
            Stop::Row(i) => self.before + 1 + i,
        }
    }

    fn stop(self, index: usize) -> Stop {
        if index < self.before {
            Stop::Control(index)
        } else if index == self.before {
            Stop::Filter
        } else if index <= self.before + self.rows {
            Stop::Row(index - self.before - 1)
        } else {
            Stop::Control(index - 1 - self.rows)
        }
    }

    /// Arrows visit every row. Tab treats the rows as one stop. Home and End
    /// belong to the caret while the filter has focus.
    fn step(self, at: Stop, key: &str, shift: bool) -> Option<Stop> {
        let count = self.count();
        let index = self.index(at);
        let forward = |index: usize| self.stop((index + 1) % count);
        let back = |index: usize| self.stop((index + count - 1) % count);
        let lead = Stop::Row(self.lead);
        Some(match (key, at) {
            ("down", Stop::Filter) if self.rows > 0 => lead,
            ("down", _) => forward(index),
            ("up", _) => back(index),
            ("tab", _) if shift => match at {
                Stop::Row(_) => Stop::Filter,
                _ => match back(index) {
                    Stop::Row(_) => lead,
                    stop => stop,
                },
            },
            ("tab", _) => match at {
                Stop::Filter if self.rows > 0 => lead,
                Stop::Row(_) => forward(self.before + self.rows),
                _ => forward(index),
            },
            ("home" | "end", Stop::Filter) => return None,
            ("home", Stop::Row(_)) => Stop::Row(0),
            ("end", Stop::Row(_)) => Stop::Row(self.rows - 1),
            ("home", _) => self.stop(0),
            ("end", _) => self.stop(count - 1),
            _ => return None,
        })
    }
}

/// Whether lost focus belongs to the list's filter. A menu showing the list
/// keeps focus inside. Any other surface only recovers a row that had focus
/// and scrolled away, while its filter can still take over.
fn takes_lost_focus(in_menu: bool, lost_row: bool, filter_rendered: bool) -> bool {
    in_menu || (lost_row && filter_rendered)
}

/// Fit whole rows when possible, then scroll within the room that is left.
fn list_height(rows: usize, room: f32) -> f32 {
    (rows as f32 * ROW).min(room.max(MIN_ROWS * ROW))
}

impl Host {
    /// Start a list with an empty filter and return the filter's focus.
    pub(super) fn mount_tab_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let model = Field::new("", FILTER_BYTES).expect("empty tab filter");
        let field = cx.new(|cx| TextField::new(model, window, cx));
        cx.subscribe_in(&field, window, Self::tab_filter_event)
            .detach();
        let focus = field.read(cx).focus().clone();
        let blur = cx.on_blur(&focus, window, |host, _, _| host.disarm_tab_filter());
        let mut list = TabList {
            list: OpenTabs::default(),
            field,
            targets: HashMap::new(),
            next_slot: usize::MAX,
            scroll: UniformListScrollHandle::new(),
            enter: EnterPress::default(),
            _blur: blur,
        };
        list.sync(&self.sessions, cx);
        list.reveal_lead(ScrollStrategy::Center);
        self.tabs.list = Some(list);
        focus
    }

    /// Drop the list and end any input its filter still holds.
    pub(super) fn retire_tab_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = self.tabs.list.take() {
            search
                .field
                .update(cx, |field, cx| field.retire(window, cx));
        }
    }

    /// Follow a finished Open or save while the list is showing.
    pub(crate) fn refresh_tab_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.tabs.list.as_mut() else {
            return;
        };
        let focused = search
            .focused_row(window)
            .and_then(|row| search.list.row(row))
            .map(|tab| tab.id);
        if !search.sync(&self.sessions, cx) {
            return;
        }
        search.disarm();
        self.modal_press = None;
        if focused.is_some() {
            let row = search.list.rows().position(|tab| Some(tab.id) == focused);
            if let Some(row) = row {
                search.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            } else {
                window.focus(&search.focus(cx), cx);
            }
        }
        cx.notify();
    }

    /// The filter, when it should take over focus that left the tree.
    pub(crate) fn tab_list_fallback(&self, window: &Window, cx: &gpui::App) -> Option<FocusHandle> {
        let search = self.tabs.list.as_ref()?;
        let menu = self.tabs.menu.as_ref();
        let filter = search.focus(cx);
        takes_lost_focus(
            menu.is_some_and(|menu| menu.page.lists_tabs()),
            search.focused_row(window).is_some(),
            filter.is_rendered(window),
        )
        .then_some(filter)
    }

    pub(crate) fn tab_filter_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        let search = self.tabs.list.as_ref();
        search.is_some_and(|search| search.focus(cx).is_focused(window))
    }

    /// Forget a held Enter when focus, the pointer or the window interrupts it.
    pub(crate) fn disarm_tab_filter(&mut self) {
        if let Some(search) = self.tabs.list.as_mut() {
            search.disarm();
        }
    }

    fn tab_filter_event(
        &mut self,
        emitter: &Entity<TextField>,
        event: &Event,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(search) = self
            .tabs
            .list
            .as_mut()
            .filter(|search| search.field == *emitter)
        else {
            return;
        };
        match event {
            Event::Change(value) => {
                search.disarm();
                search.list.set_query(value);
                search.reveal_lead(ScrollStrategy::Nearest);
                cx.notify();
            }
            Event::Submit(_) => search.enter.0 = search.enter_target(cx),
            // The menu handles Escape before the field sees it.
            Event::Escape => {}
        }
    }

    pub(super) fn tab_list_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "enter" {
            return;
        }
        let ready = window.is_window_active() && self.tab_filter_focused(window, cx);
        let Some(search) = self.tabs.list.as_mut() else {
            return;
        };
        let target = search.enter_target(cx).filter(|_| ready);
        if let Some(id) = search.enter.release(target) {
            cx.stop_propagation();
            self.choose_tab(id, window, cx);
        }
    }

    fn choose_tab(&mut self, id: OpenId, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions.position(id).is_some() {
            self.activate_desktop(Action::Switch(id), window, cx);
        } else {
            self.refresh_tab_list(window, cx);
        }
    }

    /// Leave every key to the input method while it composes in the filter.
    pub(super) fn tab_filter_composing(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some(search) = self.tabs.list.as_mut() else {
            return false;
        };
        if !event.is_held {
            search.disarm();
        }
        let field = search.field.read(cx);
        field.focus().is_focused(window) && field.composing()
    }

    /// Move between the filter, rows and surrounding controls.
    pub(super) fn tab_list_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let Some(menu) = &self.tabs.menu else { return };
        let Some(search) = &self.tabs.list else {
            return;
        };
        let before = menu.leading_controls();
        let order = Order {
            before,
            rows: search.list.count(),
            after: menu.rows.len() - before,
            lead: search.list.lead().unwrap_or_default(),
        };
        let at = if let Some(row) = search.focused_row(window) {
            Stop::Row(row)
        } else {
            menu.rows
                .iter()
                .position(|row| row.2.is_focused(window))
                .map_or(Stop::Filter, Stop::Control)
        };
        let Some(next) = order.step(at, &key.key, m.shift) else {
            return;
        };
        let focus = match next {
            Stop::Control(i) => menu.rows[i].2.clone(),
            Stop::Filter => search.focus(cx),
            Stop::Row(i) => {
                let Some(tab) = search.list.row(i) else {
                    return;
                };
                // The row must be in the next frame to keep its focus.
                search.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                search.targets[&tab.id].focus.clone()
            }
        };
        self.tab_navigation = true;
        window.focus(&focus, cx);
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
    }

    /// The filter, its rows and a result count within the menu's spare height.
    pub(super) fn tab_list_body(
        &self,
        search: &TabList,
        room: Pixels,
        p: Palette,
        cx: &Context<Self>,
    ) -> [AnyElement; 3] {
        let blank = search.field.read(cx).blank();
        let filter = TextField::element(
            &search.field,
            "open-tabs-filter",
            text::FILTER_TABS,
            p,
            self.tab_navigation,
            cx,
        )
        .when(blank, |field| {
            field.child(
                div()
                    .absolute()
                    .left(px(10.))
                    .right(px(8.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .text_color(gpui::rgb(p.quiet))
                    .child(
                        div()
                            .truncate()
                            .child(gpui::Text::new_inaccessible(text::FILTER_TABS.into())),
                    ),
            )
        });
        // Listen on the window because controls hide presses from the card.
        let host = cx.weak_entity();
        let presses = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                    if phase.capture() {
                        let _ = host.update(cx, |host, _| host.disarm_tab_filter());
                    }
                });
            },
        )
        .absolute()
        .size_0();
        let count = search.list.count();
        let room = f32::from(room) - CONTROL_HEIGHT;
        let rows = div()
            .id("open-tab-list")
            .role(Role::ListBox)
            .aria_label(text::OPEN_TABS)
            .aria_size_of_set(count)
            .flex_none()
            .w_full()
            .h(px(list_height(count, room)))
            .child(presses)
            .child(
                uniform_list(
                    "open-tab-rows",
                    count,
                    cx.processor(move |host, range: Range<usize>, window, cx| {
                        host.tab_list_rows(range, p, window, cx)
                    }),
                )
                .track_scroll(&search.scroll)
                .size_full(),
            );
        let status = div()
            .id("open-tab-count")
            .role(Role::Status)
            .aria_label(if count == 0 {
                text::NO_MATCHING_TABS.to_owned()
            } else {
                text::listed_tabs(count)
            })
            .a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
            .flex_none()
            .when(count == 0, |el| {
                el.p_2()
                    .text_color(gpui::rgb(p.quiet))
                    .child(gpui::Text::new_inaccessible(text::NO_MATCHING_TABS.into()))
            });
        [
            filter.into_any_element(),
            rows.into_any_element(),
            status.into_any_element(),
        ]
    }

    /// Build only the rows the list asks for.
    fn tab_list_rows(
        &self,
        range: Range<usize>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<Stateful<gpui::Div>> {
        let Some(search) = self.tabs.list.as_ref() else {
            return Vec::new();
        };
        let epoch = self.tabs.epoch;
        let filtering = search.focus(cx).is_focused(window);
        range
            .filter_map(|index| {
                let tab = search.list.row(index)?;
                let target = &search.targets[&tab.id];
                let kind = if tab.active {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                };
                let lead = filtering && !tab.active && search.list.lead() == Some(index);
                let row = button(
                    self.tab_navigation,
                    cx,
                    p,
                    ("open-tab", target.slot),
                    text::OPEN_TABS,
                    kind,
                )
                .role(Role::ListBoxOption)
                .aria_label(text::tab_name(&tab.label(), tab.modified))
                .aria_selected(tab.active)
                .aria_position_in_set(index)
                .justify_start()
                .w_full()
                .h(px(ROW))
                .whitespace_nowrap()
                // Show which tab Enter will choose from the filter.
                .when(lead, |el| {
                    el.bg(surfaces::color(p.theme.control(kind).hover))
                })
                .child(files::note_icon(p.ink))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis_middle()
                        .child(gpui::Text::new_inaccessible(tab.name.clone().into())),
                )
                .when_some(tab.location.clone(), |el, location| {
                    el.child(
                        div()
                            .flex_none()
                            .max_w(gpui::relative(0.5))
                            .truncate()
                            .text_size(px(12.))
                            .when(!tab.active, |el| el.text_color(gpui::rgb(p.quiet)))
                            .child(gpui::Text::new_inaccessible(location.into())),
                    )
                })
                .when(tab.modified, |el| {
                    el.child(gpui::Text::new_inaccessible("•".into()))
                });
                let id = tab.id;
                Some(self.guarded_action(
                    row,
                    modal::Target::Desktop(epoch, target.slot),
                    &target.focus,
                    cx,
                    move |host, window, cx| host.choose_tab(id, window, cx),
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: Order = Order {
        before: 4,
        rows: 3,
        after: 1,
        lead: 1,
    };

    #[test]
    fn arrows_visit_the_filter_every_row_and_the_surrounding_controls() {
        assert_eq!(FILES.step(Stop::Filter, "down", false), Some(Stop::Row(1)));
        let mut at = Stop::Control(0);
        let mut seen = vec![at];
        for _ in 1..FILES.count() {
            at = FILES.step(at, "up", false).expect("previous stop");
            seen.push(at);
        }
        assert_eq!(FILES.step(at, "up", false), Some(Stop::Control(0)));
        use Stop::*;
        assert_eq!(
            seen,
            [
                Control(0),
                Control(4),
                Row(2),
                Row(1),
                Row(0),
                Filter,
                Control(3),
                Control(2),
                Control(1),
            ]
        );
    }

    #[test]
    fn tab_crosses_the_rows_in_one_step_and_home_leaves_the_caret_alone() {
        let step = |at, key, shift| FILES.step(at, key, shift);
        assert_eq!(step(Stop::Filter, "tab", false), Some(Stop::Row(1)));
        assert_eq!(step(Stop::Row(0), "tab", false), Some(Stop::Control(4)));
        assert_eq!(step(Stop::Control(4), "tab", true), Some(Stop::Row(1)));
        assert_eq!(step(Stop::Row(2), "tab", true), Some(Stop::Filter));
        assert_eq!(step(Stop::Filter, "tab", true), Some(Stop::Control(3)));
        for key in ["home", "end", "left", "a", "enter"] {
            assert_eq!(step(Stop::Filter, key, false), None);
        }
        assert_eq!(step(Stop::Row(1), "home", false), Some(Stop::Row(0)));
        assert_eq!(step(Stop::Row(1), "end", false), Some(Stop::Row(2)));
        assert_eq!(step(Stop::Control(2), "end", false), Some(Stop::Control(4)));
    }

    #[test]
    fn an_empty_overflow_list_keeps_focus_in_the_filter() {
        let empty = Order {
            before: 0,
            rows: 0,
            after: 0,
            lead: 0,
        };
        for key in ["down", "up", "tab"] {
            assert_eq!(empty.step(Stop::Filter, key, false), Some(Stop::Filter));
        }
        assert_eq!(empty.step(Stop::Filter, "tab", true), Some(Stop::Filter));
    }

    #[test]
    fn an_interrupted_enter_cannot_choose_a_tab_after_focus_returns() {
        let [first, second] = std::array::from_fn(|_| OpenId::new());
        // Hold Enter, press a row, drag off it, then click back in the filter.
        let mut enter = EnterPress(Some(first));
        enter.cancel();
        assert_eq!(enter.release(Some(first)), None);

        // A changed match, composition or pending paste also refuses it for good.
        for target in [Some(second), None] {
            let mut enter = EnterPress(Some(first));
            assert_eq!(enter.release(target), None);
            assert_eq!(enter.release(Some(first)), None);
        }

        let mut enter = EnterPress(Some(first));
        assert_eq!(enter.release(Some(first)), Some(first));
        assert_eq!(enter.release(Some(first)), None);
    }

    #[test]
    fn only_a_menu_or_a_lost_row_sends_focus_to_the_filter() {
        // Mounted outside a menu without focus, it leaves the editor alone.
        assert!(!takes_lost_focus(false, false, true));
        // Its own focused row scrolled away, so the filter takes over.
        assert!(takes_lost_focus(false, true, true));
        // The whole surface left the window. Its filter cannot hold focus.
        assert!(!takes_lost_focus(false, true, false));
        // A menu keeps focus inside whatever had it before.
        for lost_row in [false, true] {
            assert!(takes_lost_focus(true, lost_row, true));
        }
    }

    #[test]
    fn the_list_scrolls_within_the_space_a_window_has() {
        assert_eq!(list_height(0, 300.), 0.);
        assert_eq!(list_height(3, 300.), 3. * ROW);
        assert_eq!(list_height(1000, 300.), 300.);
        assert_eq!(list_height(1000, 10.), MIN_ROWS * ROW);
    }
}
