//! The searchable list of open tabs. The overflow menu and the Files sidebar
//! each own one, so a visit to either leaves the other's filter, scroll
//! position and rows alone. In the sidebar it also lists recent files.
//! Focus stays in the filter or on a real row, so input methods and screen
//! readers follow the same target as Enter.
use super::{Action, current_hint, passive_face, tab_ink};
use crate::{
    ButtonKind, Host, Palette, button,
    controls::MenuStyle,
    field::{Event, TextField},
    files,
    icon::hint_face,
    modal, surfaces, viewport,
};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, MouseDownEvent,
    Pixels, Render, Role, ScrollStrategy, Size, Subscription, UniformListScrollHandle, WeakEntity,
    Window, canvas, div, prelude::*, px, uniform_list,
};
use pell_design::{
    CONTROL_HEIGHT,
    appearance::{BorderPolicy, BorderRole, SurfaceRole},
};
use pell_views::{
    operations::OpenId,
    presentation::{
        CloseRequest,
        field::Field,
        files::labels as text,
        shell::{OpenState, OpenTabs, RecentFiles},
    },
    window::WindowSessions,
};
use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

const FILTER_BYTES: usize = 256;
const ROW: f32 = CONTROL_HEIGHT;
/// The least a short window shows. The whole menu scrolls beyond this.
const MIN_ROWS: f32 = 2.;
/// Space between rows in the sidebar.
const ROW_GAP: f32 = 2.;
const FILTER_HEIGHT: f32 = 30.;
const FILTER_RADIUS: f32 = 7.;
const FILTER_TEXT: f32 = 26.;
/// The most of a row its folder can take, so the name always has more room.
const LOCATION_SHARE: f32 = 0.35;

/// Where a list is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Menu,
    Sidebar,
}

/// What the sidebar lists. A menu lists only the open tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Tabs,
    Recent,
    Unsaved,
}

impl Section {
    pub(crate) const ALL: [Self; 3] = [Self::Tabs, Self::Recent, Self::Unsaved];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tabs => text::OPEN_TABS,
            Self::Recent => text::RECENT,
            Self::Unsaved => text::RECOVER_DRAFTS,
        }
    }

    /// The shorter text on the sidebar's buttons. The full label names them.
    pub(crate) fn caption(self) -> &'static str {
        match self {
            Self::Unsaved => text::UNSAVED,
            Self::Tabs | Self::Recent => self.label(),
        }
    }

    fn empty(self, filtered: bool) -> &'static str {
        match self {
            Self::Recent if filtered => text::NO_MATCHING_FILES,
            Self::Recent => text::NO_RECENT,
            Self::Unsaved if !filtered => text::NO_DRAFTS,
            Self::Tabs | Self::Unsaved => text::NO_MATCHING_TABS,
        }
    }
}

/// A row by identity, never by position.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Choice {
    Tab(OpenId),
    File(Arc<Path>),
}

/// Row slots are never reused in a window, so a press cannot land on a later
/// row or in another list. They count down to stay clear of a menu's own rows
/// and the sidebar's controls, which count up.
pub(super) struct Slots(usize);

impl Default for Slots {
    fn default() -> Self {
        Self(usize::MAX)
    }
}

impl Slots {
    fn take(&mut self) -> usize {
        let slot = self.0;
        self.0 -= 1;
        slot
    }
}

#[derive(Default)]
pub(super) struct Lists {
    menu: Option<TabList>,
    sidebar: Option<TabList>,
}

impl Lists {
    fn slot(&mut self, surface: Surface) -> &mut Option<TabList> {
        match surface {
            Surface::Menu => &mut self.menu,
            Surface::Sidebar => &mut self.sidebar,
        }
    }

    fn get(&self, surface: Surface) -> Option<&TabList> {
        match surface {
            Surface::Menu => self.menu.as_ref(),
            Surface::Sidebar => self.sidebar.as_ref(),
        }
    }

    #[cfg(windows)]
    fn iter(&self) -> impl Iterator<Item = &TabList> {
        self.menu.iter().chain(&self.sidebar)
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut TabList> {
        self.menu.iter_mut().chain(&mut self.sidebar)
    }
}

struct TabList {
    surface: Surface,
    section: Section,
    tabs: OpenTabs,
    recent: RecentFiles,
    active: Option<OpenId>,
    seen: OpenState,
    field: Entity<TextField>,
    targets: HashMap<Choice, Target>,
    /// Each section keeps its own place.
    scroll: [UniformListScrollHandle; Section::ALL.len()],
    extent: Extent,
    enter: EnterPress,
    _blur: Subscription,
}

/// The visible height of the rows in the last frame. Rows never wrap, so a new
/// width alone leaves the list where it was.
#[derive(Default)]
struct Extent(Option<Pixels>);

impl Extent {
    /// Whether the space changed. Scrolling and other redraws repeat the size,
    /// so they leave the list where the reader put it.
    fn changed(&mut self, size: Size<Pixels>) -> bool {
        self.0
            .replace(size.height)
            .is_some_and(|before| before != size.height)
    }
}

/// Enter in the filter acts on release, so its repeats cannot reach the note.
/// Losing focus or pressing the pointer cancels it, even if focus returns. So
/// does a new epoch, such as a dock becoming a sheet while the key is held.
#[derive(Default)]
struct EnterPress(Option<(u64, Choice)>);

impl EnterPress {
    fn cancel(&mut self) {
        self.0 = None;
    }

    fn press(&mut self, epoch: u64, target: Option<Choice>) {
        self.0 = target.map(|choice| (epoch, choice));
    }

    /// Take the press. It counts only if Enter still means the same row on the
    /// surface where it began.
    fn release(&mut self, epoch: u64, target: Option<Choice>) -> Option<Choice> {
        let (began, choice) = self.0.take()?;
        (began == epoch && target.as_ref() == Some(&choice)).then_some(choice)
    }
}

struct Target {
    slot: usize,
    focus: FocusHandle,
}

/// Whether a press belongs to one of these rows. Presses elsewhere, such as
/// on a decision above the list, must survive a change to its rows.
fn names_row(target: modal::Target, mut slots: impl Iterator<Item = usize>) -> bool {
    match target {
        modal::Target::Desktop(_, slot) | modal::Target::Sidebar(_, slot) => {
            slots.any(|row| row == slot)
        }
        _ => false,
    }
}

impl TabList {
    fn sync(
        &mut self,
        sessions: &WindowSessions,
        recent: &[PathBuf],
        slots: &mut Slots,
        cx: &mut Context<Host>,
    ) -> bool {
        let active = sessions.active_id();
        let tabs = self.seen.changed(sessions.items(), active) && {
            let items = sessions.items().map(|(id, screen)| (id, screen.details()));
            self.tabs.replace(items, active)
        };
        let files = self.surface == Surface::Sidebar && self.recent.replace(recent);
        if !tabs && !files {
            return false;
        }
        let mut previous = std::mem::take(&mut self.targets);
        let tabs = self.tabs.ids().map(Choice::Tab);
        let files = self.recent.paths().cloned().map(Choice::File);
        for choice in tabs.chain(files) {
            let target = previous.remove(&choice).unwrap_or_else(|| Target {
                slot: slots.take(),
                // The list moves focus to its rows, so Tab crosses them in one step.
                focus: cx.focus_handle().tab_stop(false),
            });
            self.targets.insert(choice, target);
        }
        if self.active.replace(active) != Some(active) {
            let choice = Choice::Tab(active);
            self.reveal(&choice);
        }
        true
    }

    fn scroll(&self) -> &UniformListScrollHandle {
        &self.scroll[self.section as usize]
    }

    fn count(&self) -> usize {
        match self.section {
            Section::Recent => self.recent.count(),
            Section::Tabs | Section::Unsaved => self.tabs.count(),
        }
    }

    fn choice(&self, row: usize) -> Option<Choice> {
        match self.section {
            Section::Recent => Some(Choice::File(self.recent.row(row)?.path.clone())),
            Section::Tabs | Section::Unsaved => Some(Choice::Tab(self.tabs.row(row)?.id)),
        }
    }

    fn position(&self, choice: &Choice) -> Option<usize> {
        (0..self.count()).find(|&row| self.choice(row).as_ref() == Some(choice))
    }

    fn lead(&self) -> Option<usize> {
        match self.section {
            Section::Recent => self.recent.lead(),
            Section::Tabs | Section::Unsaved => self.tabs.lead(),
        }
    }

    /// The row Enter means now. None while composing, pasting or cutting.
    fn enter_target(&self, cx: &gpui::App) -> Option<Choice> {
        if self.field.read(cx).submittable()? == self.tabs.query() {
            self.choice(self.lead()?)
        } else {
            None
        }
    }

    fn reveal(&self, choice: &Choice) {
        if let Some(row) = self.position(choice) {
            self.scroll().scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    fn reveal_lead(&self, strategy: ScrollStrategy) {
        if let Some(lead) = self.lead() {
            self.scroll().scroll_to_item(lead, strategy);
        }
    }

    fn set_query(&mut self, query: &str) {
        self.disarm();
        self.tabs.set_query(query);
        self.recent.set_query(query);
        self.reveal_lead(ScrollStrategy::Nearest);
    }

    fn set_section(&mut self, section: Section) {
        self.disarm();
        self.section = section;
        self.tabs.set_unsaved_only(section == Section::Unsaved);
    }

    /// The row holding focus, even when it is out of view or filtered away.
    fn focused(&self, window: &Window) -> Option<&Choice> {
        self.targets
            .iter()
            .find(|(_, target)| target.focus.is_focused(window))
            .map(|(choice, _)| choice)
    }

    fn focused_row(&self, window: &Window) -> Option<usize> {
        self.position(self.focused(window)?)
    }

    fn focus(&self, cx: &gpui::App) -> FocusHandle {
        self.field.read(cx).focus().clone()
    }

    fn disarm(&mut self) {
        self.enter.cancel();
    }
}

/// Focus order around a list. The filter comes first, then any controls above
/// the rows, the rows, and the controls below them.
#[derive(Clone, Copy)]
struct Order {
    before: usize,
    rows: usize,
    after: usize,
    lead: usize,
    /// A menu or sheet keeps Tab inside. A dock lets it continue to the text.
    modal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Filter,
    Control(usize),
    Row(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    To(Stop),
    /// Let the window move focus past the list.
    Leave,
    /// The key belongs to the focused control or the caret.
    Ignore,
}

impl Order {
    fn count(self) -> usize {
        1 + self.before + self.rows + self.after
    }

    fn index(self, stop: Stop) -> usize {
        match stop {
            Stop::Filter => 0,
            Stop::Control(i) if i < self.before => 1 + i,
            Stop::Control(i) => 1 + i + self.rows,
            Stop::Row(i) => 1 + self.before + i,
        }
    }

    fn stop(self, index: usize) -> Stop {
        if index == 0 {
            Stop::Filter
        } else if index <= self.before {
            Stop::Control(index - 1)
        } else if index <= self.before + self.rows {
            Stop::Row(index - 1 - self.before)
        } else {
            Stop::Control(index - 1 - self.rows)
        }
    }

    /// Arrows visit every stop and stay in the list. Tab treats the rows as one
    /// stop. Home and End belong to the caret while the filter has focus.
    fn step(self, at: Stop, key: &str, shift: bool) -> Step {
        let count = self.count();
        let index = self.index(at);
        let forward = |index: usize| self.stop((index + 1) % count);
        let back = |index: usize| self.stop((index + count - 1) % count);
        let lead = Stop::Row(self.lead);
        let last_row = self.before + self.rows;
        Step::To(match (key, at) {
            ("down", Stop::Filter) if self.rows > 0 => lead,
            ("down", _) => forward(index),
            ("up", _) => back(index),
            ("tab", _) => {
                // Cross the rows from either side in one step.
                let edge = match at {
                    Stop::Row(_) if shift => 1 + self.before,
                    Stop::Row(_) => last_row,
                    _ => index,
                };
                let leaving = if shift { edge == 0 } else { edge + 1 == count };
                if leaving && !self.modal {
                    return Step::Leave;
                }
                match if shift { back(edge) } else { forward(edge) } {
                    Stop::Row(_) => lead,
                    stop => stop,
                }
            }
            ("home" | "end", Stop::Filter) => return Step::Ignore,
            ("home", Stop::Row(_)) => Stop::Row(0),
            ("end", Stop::Row(_)) => Stop::Row(self.rows - 1),
            ("home", _) => self.stop(0),
            ("end", _) => self.stop(count - 1),
            _ => return Step::Ignore,
        })
    }
}

/// Controls beside a list in focus order, with how many precede the rows.
pub(crate) struct Around {
    pub controls: Vec<FocusHandle>,
    pub before: usize,
    pub modal: bool,
}

/// Whether lost focus belongs to the list's filter. A menu or sheet showing the
/// list keeps focus inside. A dock only recovers a row that had focus and
/// scrolled away, while its filter can still take over.
fn takes_lost_focus(modal: bool, lost_row: bool, filter_rendered: bool) -> bool {
    modal || (lost_row && filter_rendered)
}

/// Fit whole rows when possible, then scroll within the room that is left.
fn list_height(rows: usize, room: f32) -> f32 {
    (rows as f32 * ROW).min(room.max(MIN_ROWS * ROW))
}

impl Host {
    /// Start a list with an empty filter and return the filter's focus. A list
    /// that is already mounted keeps its field, query and place.
    pub(crate) fn mount_tab_list(
        &mut self,
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(list) = self.tabs.lists.get(surface) {
            return list.focus(cx);
        }
        let model = Field::new("", FILTER_BYTES).expect("empty tab filter");
        let field = cx.new(|cx| TextField::new(model, window, cx));
        cx.subscribe_in(&field, window, Self::tab_filter_event)
            .detach();
        let focus = field.read(cx).focus().clone();
        let blur = cx.on_blur(&focus, window, |host, _, _| host.disarm_tab_filter());
        let mut list = TabList {
            surface,
            section: Section::default(),
            tabs: OpenTabs::default(),
            recent: RecentFiles::default(),
            active: None,
            seen: OpenState::default(),
            field,
            targets: HashMap::new(),
            scroll: std::array::from_fn(|_| UniformListScrollHandle::new()),
            extent: Extent::default(),
            enter: EnterPress::default(),
            _blur: blur,
        };
        let tabs = &mut self.tabs;
        list.sync(&self.sessions, &tabs.recent, &mut tabs.slots, cx);
        list.reveal_lead(ScrollStrategy::Center);
        *tabs.lists.slot(surface) = Some(list);
        focus
    }

    /// Drop the menu's list and end any input its filter still holds.
    pub(super) fn retire_menu_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.tabs.lists.slot(Surface::Menu).take() {
            list.field.update(cx, |field, cx| field.retire(window, cx));
        }
    }

    /// Follow a finished Open or save while an overflow menu is showing.
    pub(crate) fn refresh_tab_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.follow_tab_list(Surface::Menu, window, cx) {
            cx.notify();
        }
    }

    /// Bring a list up to date. A focused row that leaves the list hands its
    /// focus to the filter before the next frame.
    pub(crate) fn follow_tab_list(
        &mut self,
        surface: Surface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tabs = &mut self.tabs;
        let Some(list) = tabs.lists.slot(surface).as_mut() else {
            return false;
        };
        let focused = list.focused(window).cloned();
        let pressed = self.modal_press.as_ref().is_some_and(|press| {
            names_row(press.target(), list.targets.values().map(|row| row.slot))
        });
        if !list.sync(&self.sessions, &tabs.recent, &mut tabs.slots, cx) {
            return false;
        }
        list.disarm();
        if pressed {
            self.modal_press = None;
        }
        if let Some(focused) = focused {
            if list.position(&focused).is_some() {
                list.reveal(&focused);
            } else {
                window.focus(&list.focus(cx), cx);
            }
        }
        true
    }

    /// Keep a focused row in full view when the space for the rows changes.
    /// This runs before the rows are placed, so it takes effect in that frame.
    fn resize_tab_list(&mut self, surface: Surface, size: Size<Pixels>, window: &Window) {
        if let Some(list) = self.tabs.lists.slot(surface)
            && list.extent.changed(size)
            && let Some(row) = list.focused_row(window)
        {
            list.scroll().scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// The filter, when it should take over focus that left the tree.
    pub(crate) fn tab_list_fallback(&self, window: &Window, cx: &gpui::App) -> Option<FocusHandle> {
        [Surface::Menu, Surface::Sidebar]
            .into_iter()
            .find_map(|surface| {
                let list = self.tabs.lists.get(surface)?;
                let modal = match surface {
                    Surface::Menu => true,
                    Surface::Sidebar => self.sheet_open(),
                };
                let sidebar = surface == Surface::Sidebar;
                // A save disables New and Open while one may have focus.
                let lost = list.focused(window).is_some()
                    || (sidebar && self.sidebar_control_focused(window));
                let filter = list.focus(cx);
                takes_lost_focus(modal, lost, filter.is_rendered(window)).then_some(filter)
            })
    }

    #[cfg(windows)]
    pub(crate) fn tab_filter_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.tabs
            .lists
            .iter()
            .any(|list| list.focus(cx).is_focused(window))
    }

    #[cfg(windows)]
    pub(crate) fn tab_row_focused(&self, window: &Window) -> bool {
        self.tabs
            .lists
            .iter()
            .any(|list| list.focused(window).is_some())
    }

    /// Whether the sidebar's filter or one of its rows is this target.
    pub(crate) fn sidebar_list_owns(&self, focus: &FocusHandle, cx: &gpui::App) -> bool {
        self.tabs.lists.sidebar.as_ref().is_some_and(|list| {
            list.field.read(cx).focus() == focus
                || list.targets.values().any(|row| row.focus == *focus)
        })
    }

    pub(crate) fn sidebar_section(&self) -> Section {
        let list = self.tabs.lists.sidebar.as_ref();
        list.map_or_else(Section::default, |list| list.section)
    }

    pub(crate) fn set_sidebar_section(&mut self, section: Section) {
        if let Some(list) = &mut self.tabs.lists.sidebar {
            list.set_section(section);
        }
    }

    /// Empty the sidebar's filter. Return false when there was nothing to clear.
    pub(crate) fn clear_sidebar_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(list) = &self.tabs.lists.sidebar else {
            return false;
        };
        let filled = !list.field.read(cx).blank();
        if filled {
            list.field.update(cx, |field, cx| field.clear(window, cx));
        }
        filled
    }

    /// Forget a held Enter when focus, the pointer or the window interrupts it.
    pub(crate) fn disarm_tab_filter(&mut self) {
        for list in self.tabs.lists.iter_mut() {
            list.disarm();
        }
    }

    fn list_epoch(&self, surface: Surface) -> u64 {
        match surface {
            Surface::Menu => self.tabs.epoch,
            Surface::Sidebar => self.sidebar.epoch(),
        }
    }

    fn tab_filter_event(
        &mut self,
        emitter: &Entity<TextField>,
        event: &Event,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epochs = [Surface::Menu, Surface::Sidebar].map(|surface| self.list_epoch(surface));
        let Some(list) = self
            .tabs
            .lists
            .iter_mut()
            .find(|list| list.field == *emitter)
        else {
            return;
        };
        match event {
            Event::Change(value) => {
                list.set_query(value);
                // Typing a name claims focus from a file that is still opening.
                self.sessions.yield_focus();
                cx.notify();
            }
            Event::Submit(_) => {
                let target = list.enter_target(cx);
                list.enter.press(epochs[list.surface as usize], target);
            }
            // The surface handles Escape before the field sees it.
            Event::Escape => {}
        }
    }

    pub(crate) fn tab_list_key_up(
        &mut self,
        surface: Surface,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key != "enter" {
            return;
        }
        let epoch = self.list_epoch(surface);
        let Some(list) = self.tabs.lists.slot(surface).as_mut() else {
            return;
        };
        let ready = window.is_window_active() && list.focus(cx).is_focused(window);
        let target = list.enter_target(cx).filter(|_| ready);
        if let Some(choice) = list.enter.release(epoch, target) {
            cx.stop_propagation();
            self.choose_row(surface, choice, window, cx);
        }
    }

    fn choose_row(
        &mut self,
        surface: Surface,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = match choice {
            Choice::Tab(id) if self.sessions.position(id).is_some() => Action::Switch(id),
            Choice::Tab(_) => {
                self.follow_tab_list(surface, window, cx);
                cx.notify();
                return;
            }
            Choice::File(path) => Action::Open(path.to_path_buf()),
        };
        if surface == Surface::Sidebar {
            self.leave_sheet(window, cx);
        }
        self.activate_desktop(action, window, cx);
    }

    /// Leave every key to the input method while it composes in the filter.
    pub(crate) fn tab_filter_composing(
        &mut self,
        surface: Surface,
        event: &KeyDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some(list) = self.tabs.lists.slot(surface).as_mut() else {
            return false;
        };
        if !event.is_held {
            list.disarm();
        }
        let field = list.field.read(cx);
        field.focus().is_focused(window) && field.composing()
    }

    /// Move between the filter, rows and surrounding controls.
    pub(crate) fn tab_list_key(
        &mut self,
        surface: Surface,
        around: &Around,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let Some(list) = self.tabs.lists.get(surface) else {
            return;
        };
        let order = Order {
            before: around.before,
            rows: list.count(),
            after: around.controls.len() - around.before,
            lead: list.lead().unwrap_or_default(),
            modal: around.modal,
        };
        let at = if let Some(row) = list.focused_row(window) {
            Stop::Row(row)
        } else {
            around
                .controls
                .iter()
                .position(|focus| focus.is_focused(window))
                .map_or(Stop::Filter, Stop::Control)
        };
        let Step::To(next) = order.step(at, &key.key, m.shift) else {
            return;
        };
        let focus = match next {
            Stop::Control(i) => around.controls[i].clone(),
            Stop::Filter => list.focus(cx),
            Stop::Row(i) => {
                let Some(choice) = list.choice(i) else {
                    return;
                };
                // The row must be in the next frame to keep its focus.
                list.scroll().scroll_to_item(i, ScrollStrategy::Nearest);
                list.targets[&choice].focus.clone()
            }
        };
        self.tab_navigation = true;
        window.focus(&focus, cx);
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
    }

    /// The overflow menu's filter, rows and count within its spare height.
    pub(super) fn overflow_list(
        &self,
        room: f32,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<[AnyElement; 3]> {
        let list = self.tabs.lists.get(Surface::Menu)?;
        let height = list_height(list.count(), room - CONTROL_HEIGHT);
        let [filter, rows, status] = self.tab_list_body(Surface::Menu, true, p, cx)?;
        let rows = div().flex_none().w_full().h(px(height)).child(rows);
        Some([filter, rows.into_any_element(), status])
    }

    /// The filter, rows that fill their parent, and a spoken result count.
    /// Without live input they only paint, for use behind a menu or decision.
    pub(crate) fn tab_list_body(
        &self,
        surface: Surface,
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<[AnyElement; 3]> {
        let list = self.tabs.lists.get(surface)?;
        let sidebar = surface == Surface::Sidebar;
        let blank = list.field.read(cx).blank();
        let count = list.count();
        let label = if sidebar {
            text::FILTER_FILES
        } else {
            text::FILTER_TABS
        };
        let filter = if live {
            let id = "open-tabs-filter";
            let field = TextField::element(&list.field, id, label, p, self.tab_navigation, cx);
            filter_face(field, sidebar, blank, label, p).into_any_element()
        } else {
            let field = TextField::paint_only(&list.field, p, cx);
            filter_face(field, sidebar, blank, label, p).into_any_element()
        };
        // Listen on the window because controls hide presses from the surface.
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
        let host = cx.weak_entity();
        let extent = canvas(
            move |bounds, window, cx| {
                let _ = host.update(cx, |host, _| {
                    host.resize_tab_list(surface, bounds.size, window);
                });
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0();
        let rows = uniform_list(
            "open-tab-rows",
            count,
            cx.processor(move |host, range: Range<usize>, window, cx| {
                host.tab_list_rows(surface, live, range, p, window, cx)
            }),
        )
        .track_scroll(list.scroll())
        .size_full();
        let rule = sidebar
            .then(|| p.theme.border(BorderRole::Divider))
            .flatten();
        let cue = viewport::list_cue(p, list.scroll(), rule);
        let rows = div()
            .id("open-tab-list")
            .relative()
            .size_full()
            .when(live, |el| {
                el.role(Role::ListBox)
                    .aria_label(list.section.label())
                    .aria_size_of_set(count)
                    .child(presses)
                    // Measure before the rows below take their scroll position.
                    .child(extent)
            })
            .child(rows)
            .child(cue);
        let empty = (count == 0).then(|| list.section.empty(!blank));
        let announcement = match (empty, list.section) {
            (Some(empty), _) => empty.to_owned(),
            (None, Section::Recent) => text::listed_files(count),
            (None, _) => text::listed_tabs(count),
        };
        let status = div()
            .id("open-tab-count")
            .when(live, |el| {
                el.role(Role::Status)
                    .aria_label(announcement)
                    .a11y_synthetic_children(|b| {
                        b.parent_node().set_live(gpui::accesskit::Live::Polite)
                    })
            })
            .flex_none()
            .when_some(empty, |el, empty| {
                el.p_2()
                    .text_color(gpui::rgb(p.quiet))
                    .child(gpui::Text::new_inaccessible(empty.into()))
            });
        Some([filter, rows.into_any_element(), status.into_any_element()])
    }

    /// Build only the rows the list asks for.
    fn tab_list_rows(
        &self,
        surface: Surface,
        live: bool,
        range: Range<usize>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(list) = self.tabs.lists.get(surface) else {
            return Vec::new();
        };
        let sidebar = surface == Surface::Sidebar;
        let height = if sidebar {
            let style = MenuStyle::new(p, pell_platform::primary_pointer(window));
            f32::from(style.row_height)
        } else {
            ROW
        };
        let filtering = live && list.focus(cx).is_focused(window);
        range
            .filter_map(|index| {
                let choice = list.choice(index)?;
                let target = &list.targets[&choice];
                let row = match &choice {
                    Choice::Tab(_) => {
                        let tab = list.tabs.row(index)?;
                        RowFace {
                            name: tab.name.clone(),
                            location: tab.location.clone(),
                            label: text::tab_name(&tab.label(), tab.modified),
                            active: tab.active,
                            modified: tab.modified,
                        }
                    }
                    Choice::File(_) => {
                        let file = list.recent.row(index)?;
                        RowFace {
                            name: file.name.clone(),
                            location: file.location.clone(),
                            label: file.label(),
                            active: false,
                            modified: false,
                        }
                    }
                };
                let kind = if row.active && !sidebar {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                };
                let lead = filtering && !row.active && list.lead() == Some(index);
                let id = ("open-tab", target.slot);
                let face = button(self.tab_navigation, cx, p, id, text::OPEN_TABS, kind)
                    .justify_start()
                    .w_full()
                    .min_h(px(height))
                    .h(px(height))
                    .whitespace_nowrap()
                    // Show which row Enter will choose from the filter.
                    .when(lead, |el| {
                        el.bg(surfaces::color(p.theme.control(kind).hover))
                    })
                    // The sidebar shows the active tab as the header does.
                    .when(sidebar && row.active, |el| {
                        surfaces::paint(el, surfaces::recipe(p, SurfaceRole::SelectedTab))
                            .text_color(gpui::rgb(tab_ink(p, true)))
                    });
                let row = if live {
                    let face = face
                        .role(Role::ListBoxOption)
                        .aria_label(row.label.clone())
                        .aria_selected(row.active)
                        .aria_position_in_set(index);
                    let target_id = match surface {
                        Surface::Menu => modal::Target::Desktop(self.tabs.epoch, target.slot),
                        Surface::Sidebar => {
                            modal::Target::Sidebar(self.sidebar.epoch(), target.slot)
                        }
                    };
                    let (host, hinted) = (cx.weak_entity(), choice.clone());
                    let face = face.tooltip(move |_, cx| {
                        let (host, choice) = (host.clone(), hinted.clone());
                        cx.new(|_| RowHint { host, choice }).into()
                    });
                    self.guarded_action(
                        row.fill(face, p),
                        target_id,
                        &target.focus,
                        cx,
                        move |host, window, cx| {
                            host.choose_row(surface, choice.clone(), window, cx);
                        },
                    )
                } else {
                    row.fill(passive_face(face), p)
                };
                let pitch = height + if sidebar { ROW_GAP } else { 0. };
                Some(div().w_full().h(px(pitch)).child(row).into_any_element())
            })
            .collect()
    }
}

/// The full name and path of a row, looked up each time the hint is drawn.
struct RowHint {
    host: WeakEntity<Host>,
    choice: Choice,
}

impl Render for RowHint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.host.upgrade().and_then(|host| {
            let host = host.read(cx);
            row_hint(&host.sessions, &host.tabs.recent, &self.choice)
        });
        div().children(text.map(|text| hint_face(crate::window_palette(window), text)))
    }
}

/// Nothing once the tab has closed or the file has left the recent list.
fn row_hint(sessions: &WindowSessions, recent: &[PathBuf], choice: &Choice) -> Option<String> {
    match choice {
        Choice::Tab(id) => current_hint(sessions, *id),
        Choice::File(path) => {
            let path = recent.iter().find(|known| known.as_path() == &**path)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            Some(format!(
                "{}\n{}",
                CloseRequest::native_label(name),
                CloseRequest::native_label(path.as_os_str())
            ))
        }
    }
}

struct RowFace {
    name: String,
    location: Option<String>,
    /// The complete accessible name.
    label: String,
    active: bool,
    modified: bool,
}

impl RowFace {
    fn fill<E: ParentElement>(&self, row: E, p: Palette) -> E {
        let ink = if self.active { tab_ink(p, true) } else { p.ink };
        row.child(files::note_icon(ink))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis_middle()
                    .child(gpui::Text::new_inaccessible(self.name.clone().into())),
            )
            .children(self.location.clone().map(|location| {
                div()
                    .flex_none()
                    .max_w(gpui::relative(LOCATION_SHARE))
                    .truncate()
                    .text_size(px(12.))
                    .when(!self.active, |el| {
                        el.text_color(surfaces::color(p.theme.file_row_detail()))
                    })
                    .child(gpui::Text::new_inaccessible(location.into()))
            }))
            .children(
                self.modified
                    .then(|| gpui::Text::new_inaccessible("•".into())),
            )
    }
}

/// Add the hint, and in the sidebar the quieter borderless face.
fn filter_face<E: Styled + ParentElement>(
    field: E,
    sidebar: bool,
    blank: bool,
    label: &'static str,
    p: Palette,
) -> E {
    let start = if sidebar { FILTER_TEXT } else { 8. };
    let overlay = |left: f32| -> Div {
        div()
            .absolute()
            .left(px(left))
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .text_color(gpui::rgb(p.quiet))
    };
    let field = if sidebar {
        // High contrast keeps the field's edge. Otherwise a wash marks it.
        let field = if p.theme.borders == BorderPolicy::HighContrast {
            field
        } else {
            field
                .shadow(Vec::new())
                .bg(surfaces::color(p.theme.control(ButtonKind::Quiet).hover))
        };
        field
            .h(px(FILTER_HEIGHT))
            .rounded(px(FILTER_RADIUS))
            .pl(px(FILTER_TEXT))
            .child(overlay(7.).child(files::filter_icon(p.quiet)))
    } else {
        field
    };
    field.children(blank.then(|| {
        overlay(start + 2.).right(px(8.)).child(
            div()
                .truncate()
                .child(gpui::Text::new_inaccessible(label.into())),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    use Step::{Ignore, Leave, To};
    use Stop::{Control, Filter, Row};

    const DOCK: Order = Order {
        before: 3,
        rows: 3,
        after: 2,
        lead: 1,
        modal: false,
    };
    const SHEET: Order = Order {
        modal: true,
        ..DOCK
    };

    #[test]
    fn arrows_visit_every_stop_and_stay_in_the_list() {
        for order in [DOCK, SHEET] {
            assert_eq!(order.step(Filter, "down", false), To(Row(1)));
            let mut at = Filter;
            let mut seen = Vec::new();
            for _ in 0..order.count() {
                let To(next) = order.step(at, "up", false) else {
                    panic!("previous stop")
                };
                assert_eq!(order.stop(order.index(next)), next);
                at = next;
                seen.push(at);
            }
            assert_eq!(
                seen,
                [
                    Control(4),
                    Control(3),
                    Row(2),
                    Row(1),
                    Row(0),
                    Control(2),
                    Control(1),
                    Control(0),
                    Filter,
                ]
            );
            assert_eq!(order.step(Control(4), "down", false), To(Filter));
        }
    }

    #[test]
    fn tab_crosses_the_rows_in_one_step_and_home_leaves_the_caret_alone() {
        let step = |at, key, shift| DOCK.step(at, key, shift);
        assert_eq!(step(Filter, "tab", false), To(Control(0)));
        assert_eq!(step(Control(2), "tab", false), To(Row(1)));
        for row in 0..3 {
            assert_eq!(step(Row(row), "tab", false), To(Control(3)));
            assert_eq!(step(Row(row), "tab", true), To(Control(2)));
        }
        assert_eq!(step(Control(3), "tab", true), To(Row(1)));
        for key in ["home", "end", "left", "a", "enter"] {
            assert_eq!(step(Filter, key, false), Ignore);
        }
        assert_eq!(step(Row(1), "home", false), To(Row(0)));
        assert_eq!(step(Row(1), "end", false), To(Row(2)));
        assert_eq!(step(Control(2), "end", false), To(Control(4)));
    }

    #[test]
    fn tab_leaves_a_dock_for_the_document_and_stays_in_a_sheet() {
        assert_eq!(DOCK.step(Filter, "tab", true), Leave);
        assert_eq!(DOCK.step(Control(4), "tab", false), Leave);
        assert_eq!(SHEET.step(Filter, "tab", true), To(Control(4)));
        assert_eq!(SHEET.step(Control(4), "tab", false), To(Filter));
        // The splitter follows New and Open, or the rows while a save runs.
        let resizable = Order { after: 3, ..DOCK };
        assert_eq!(resizable.step(Control(4), "tab", false), To(Control(5)));
        assert_eq!(resizable.step(Control(5), "tab", true), To(Control(4)));
        assert_eq!(resizable.step(Control(5), "tab", false), Leave);
        let saving = Order { after: 1, ..DOCK };
        assert_eq!(saving.step(Row(1), "tab", false), To(Control(3)));
        assert_eq!(saving.step(Control(3), "tab", true), To(Row(1)));
        assert_eq!(saving.step(Control(3), "tab", false), Leave);
        // Without either, the last row still leads out.
        let saving = Order { after: 0, ..DOCK };
        for row in 0..3 {
            assert_eq!(saving.step(Row(row), "tab", false), Leave);
        }
    }

    #[test]
    fn an_empty_overflow_list_keeps_focus_in_the_filter() {
        let empty = Order {
            before: 0,
            rows: 0,
            after: 0,
            lead: 0,
            modal: true,
        };
        for key in ["down", "up", "tab"] {
            assert_eq!(empty.step(Filter, key, false), To(Filter));
        }
        assert_eq!(empty.step(Filter, "tab", true), To(Filter));
    }

    #[test]
    fn a_row_hint_follows_its_own_file_and_ends_with_it() {
        use pell_views::{presentation::Presenter, window::Screen};
        let folder = |name: &str| ["home", name, "notes.md"].iter().collect::<PathBuf>();
        let (first, second) = (folder("first"), folder("second"));
        let choice = |path: &PathBuf| Choice::File(path.as_path().into());
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let tab = Choice::Tab(sessions.active_id());

        // Files with one name keep their own paths when the order changes.
        let mut recent = vec![first.clone(), second.clone()];
        for _ in 0..2 {
            for path in [&first, &second] {
                let hint = row_hint(&sessions, &recent, &choice(path)).expect("recent hint");
                assert_eq!(hint, format!("notes.md\n{}", path.display()));
            }
            recent.reverse();
        }
        recent.retain(|path| *path != first);
        assert_eq!(row_hint(&sessions, &recent, &choice(&first)), None);
        assert!(row_hint(&sessions, &recent, &choice(&second)).is_some());

        // A tab's hint reads the open document, whichever tab is active.
        let draft = row_hint(&sessions, &recent, &tab).expect("draft hint");
        assert!(draft.ends_with(text::NO_DESTINATION));
        sessions.add(Screen::Example(Presenter::untitled()));
        assert_eq!(row_hint(&sessions, &recent, &tab), Some(draft));
        let unknown = Choice::Tab(OpenId::new());
        assert_eq!(row_hint(&sessions, &recent, &unknown), None);
    }

    #[test]
    fn the_sidebar_filter_keeps_its_edge_only_in_high_contrast() {
        use pell_design::appearance::{ColorScheme, Theme};
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for (borders, edged) in [
                (BorderPolicy::Subtle, false),
                (BorderPolicy::HighContrast, true),
            ] {
                let p = Palette::new(Theme {
                    scheme,
                    borders,
                    ..Theme::default()
                });
                let field = surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Field));
                let mut face = filter_face(field, true, false, "", p);
                let shadows = face.style().box_shadow.as_deref().expect("paint list");
                assert_eq!(!shadows.is_empty(), edged);
            }
        }
    }

    #[test]
    fn a_changed_list_retires_only_presses_on_its_own_rows() {
        let mut slots = Slots::default();
        let rows = [slots.take(), slots.take()];
        let elsewhere = slots.take();
        let owns = |target| names_row(target, rows.into_iter());
        for slot in rows {
            assert!(owns(modal::Target::Sidebar(4, slot)));
            assert!(owns(modal::Target::Desktop(9, slot)));
        }
        // Another list, a header control and a save decision keep theirs.
        assert!(!owns(modal::Target::Sidebar(4, elsewhere)));
        assert!(!owns(modal::Target::Desktop(9, 0)));
        let scope = pell_views::operations::FileScope::Background;
        assert!(!owns(modal::Target::File(scope, "save")));
    }

    #[test]
    fn an_interrupted_enter_cannot_choose_a_tab_after_focus_returns() {
        let tab = Choice::Tab(OpenId::new());
        let file = Choice::File(Path::new("notes.md").into());
        let [first, second] = [&tab, &file].map(|choice| move || choice.clone());
        let held = |choice| {
            let mut enter = EnterPress::default();
            enter.press(1, Some(choice));
            enter
        };
        // Hold Enter, press a row, drag off it, then click back in the filter.
        let mut enter = held(first());
        enter.cancel();
        assert_eq!(enter.release(1, Some(first())), None);

        // A changed match, composition or pending paste also refuses it for good.
        for target in [Some(second()), None] {
            let mut enter = held(first());
            assert_eq!(enter.release(1, target), None);
            assert_eq!(enter.release(1, Some(first())), None);
        }

        let mut enter = held(first());
        assert_eq!(enter.release(1, Some(first())), Some(first()));
        assert_eq!(enter.release(1, Some(first())), None);
    }

    #[test]
    fn enter_held_on_a_recent_match_dies_when_files_changes_form() {
        let recent = || Choice::File(Path::new("notes.md").into());
        let mut enter = EnterPress::default();
        enter.press(4, Some(recent()));
        // The filter keeps focus and its match while the dock becomes a sheet.
        assert_eq!(enter.release(5, Some(recent())), None);
        assert_eq!(enter.release(4, Some(recent())), None);
        // A new press in the sheet works.
        enter.press(5, Some(recent()));
        assert_eq!(enter.release(5, Some(recent())), Some(recent()));
    }

    #[test]
    fn only_a_modal_list_or_a_lost_row_sends_focus_to_the_filter() {
        // A dock without focus leaves the editor alone.
        assert!(!takes_lost_focus(false, false, true));
        // Its own focused row scrolled away, so the filter takes over.
        assert!(takes_lost_focus(false, true, true));
        // The whole surface left the window. Its filter cannot hold focus.
        assert!(!takes_lost_focus(false, true, false));
        // A menu or sheet keeps focus inside whatever had it before.
        for lost_row in [false, true] {
            assert!(takes_lost_focus(true, lost_row, true));
        }
    }

    #[test]
    fn only_a_new_height_reveals_the_focused_row() {
        let size = |width, height| gpui::size(px(width), px(height));
        let mut extent = Extent::default();
        // Mounting keeps the place that opening the list chose.
        assert!(!extent.changed(size(242., 300.)));
        // Wheel scrolling and hover redraw at the same size.
        for _ in 0..3 {
            assert!(!extent.changed(size(242., 300.)));
        }
        // Each resize reveals once, in either direction.
        for next in [size(242., 120.), size(242., 300.)] {
            assert!(extent.changed(next));
            assert!(!extent.changed(next));
        }
        // Dragging the sidebar's edge does not pull the list back to it.
        for width in [200., 201., 410.] {
            assert!(!extent.changed(size(width, 300.)));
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
