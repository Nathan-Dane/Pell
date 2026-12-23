//! The searchable list in a header menu: open tabs, recent files or unsaved
//! tabs. Each visit starts one with an empty filter. Focus stays in the filter
//! or on a real row, so input methods and screen readers follow the same target
//! as Enter.
use super::{Action, tab_ink};
use crate::{
    ButtonKind, Host, Palette, button,
    field::{Event, TextField},
    icon::{Icon, IconSize, icon, lead},
    modal, surfaces, viewport,
};
use gpui::{
    AnyElement, Context, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, MouseDownEvent, Pixels,
    Role, ScrollEvent, ScrollStrategy, Size, Subscription, UniformListScrollHandle, Window, canvas,
    div, prelude::*, px, uniform_list,
};
use pell_design::CONTROL_HEIGHT;
use pell_views::{
    file_type::FileType,
    operations::OpenId,
    presentation::{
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

mod hint;

const FILTER_BYTES: usize = 256;
const ROW: f32 = CONTROL_HEIGHT;
/// The least a short window shows. The whole menu scrolls beyond this.
const MIN_ROWS: f32 = 2.;
/// The most of a row its folder can take, so the name always has more room.
const LOCATION_SHARE: f32 = 0.35;

/// What a menu lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Tabs,
    Recent,
    Unsaved,
}

impl Section {
    #[cfg(test)]
    pub(super) const ALL: [Self; 3] = [Self::Tabs, Self::Recent, Self::Unsaved];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tabs => text::OPEN_TABS,
            Self::Recent => text::RECENT,
            Self::Unsaved => text::RECOVER_DRAFTS,
        }
    }

    fn filter(self) -> &'static str {
        match self {
            Self::Recent => text::FILTER_FILES,
            Self::Tabs | Self::Unsaved => text::FILTER_TABS,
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
/// row or in another list. They count down to stay clear of a menu's own rows,
/// which count up.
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

pub(super) struct TabList {
    section: Section,
    tabs: OpenTabs,
    recent: RecentFiles,
    active: Option<OpenId>,
    seen: OpenState,
    field: Entity<TextField>,
    targets: HashMap<Choice, Target>,
    scroll: UniformListScrollHandle,
    extent: Extent,
    enter: EnterPress,
    hint: hint::KeyHint,
    _blur: Subscription,
}

/// The visible height of the rows and the window's scale in the last frame.
/// GPUI rounds each row to whole device pixels, so a new scale moves every row
/// even at the same height. Rows never wrap, so a new width alone leaves the
/// list where it was.
#[derive(Default)]
pub(super) struct Extent(Option<(Pixels, f32)>);

impl Extent {
    /// Whether rows may have moved out of view. Scrolling and other redraws
    /// repeat both values, so they leave the list where the reader put it.
    pub(super) fn changed(&mut self, size: Size<Pixels>, scale: f32) -> bool {
        let now = (size.height, scale);
        self.0.replace(now).is_some_and(|before| before != now)
    }
}

/// Enter in the filter acts on release, so its repeats cannot reach the note.
/// Losing focus or pressing the pointer cancels it, even if focus returns. So
/// does a new epoch, such as another menu page opening while the key is held.
#[derive(Default)]
struct EnterPress(Option<(u64, Choice)>);

impl EnterPress {
    fn cancel(&mut self) {
        self.0 = None;
    }

    fn press(&mut self, epoch: u64, target: Option<Choice>) {
        self.0 = target.map(|choice| (epoch, choice));
    }

    /// Take the press. It counts only if Enter still means the same row in the
    /// menu where it began.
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
    matches!(target, modal::Target::Desktop(_, slot) if slots.any(|row| row == slot))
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
        // With nothing open there is no row to mark. The last active tab can
        // stand in while the list drops its rows.
        let tabs = active.or(self.active).is_some_and(|active| {
            self.seen.changed(sessions.items(), active) && {
                let items = sessions.items().map(|(id, screen)| (id, screen.details()));
                self.tabs.replace(items, active)
            }
        });
        let files = self.recent.replace(recent);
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
        if let Some(active) = active
            && self.active.replace(active) != Some(active)
        {
            let choice = Choice::Tab(active);
            self.reveal(&choice);
        }
        true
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
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    fn reveal_lead(&self, strategy: ScrollStrategy) {
        if let Some(lead) = self.lead() {
            self.scroll.scroll_to_item(lead, strategy);
        }
    }

    fn set_query(&mut self, query: &str) {
        self.disarm();
        self.tabs.set_query(query);
        self.recent.set_query(query);
        self.reveal_lead(ScrollStrategy::Nearest);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Filter,
    Row(usize),
}

/// Where a key moves focus. The menu keeps it in the filter and the rows, and
/// Tab treats the rows as one stop. Nothing for a key that belongs to the
/// caret or the focused row.
fn step(at: Stop, key: &str, rows: usize, lead: usize) -> Option<Stop> {
    let last = rows.checked_sub(1);
    Some(match (key, at) {
        ("down" | "tab", Stop::Filter) => last.map_or(Stop::Filter, |_| Stop::Row(lead)),
        ("up", Stop::Filter) => last.map_or(Stop::Filter, Stop::Row),
        ("tab", Stop::Row(_)) => Stop::Filter,
        ("down", Stop::Row(row)) if Some(row) == last => Stop::Filter,
        ("down", Stop::Row(row)) => Stop::Row(row + 1),
        ("up", Stop::Row(row)) => row.checked_sub(1).map_or(Stop::Filter, Stop::Row),
        ("home", Stop::Row(_)) => Stop::Row(0),
        ("end", Stop::Row(_)) => last.map_or(Stop::Filter, Stop::Row),
        _ => return None,
    })
}

/// Fit whole rows when possible, then scroll within the room that is left.
pub(super) fn list_height(rows: usize, room: f32) -> f32 {
    (rows as f32 * ROW).min(room.max(MIN_ROWS * ROW))
}

impl Host {
    /// Start a list with an empty filter and return the filter's focus.
    pub(super) fn mount_tab_list(
        &mut self,
        section: Section,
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
            section,
            tabs: OpenTabs::default(),
            recent: RecentFiles::default(),
            active: None,
            seen: OpenState::default(),
            field,
            targets: HashMap::new(),
            scroll: UniformListScrollHandle::new(),
            extent: Extent::default(),
            enter: EnterPress::default(),
            hint: hint::KeyHint::default(),
            _blur: blur,
        };
        list.tabs.set_unsaved_only(section == Section::Unsaved);
        let tabs = &mut self.tabs;
        list.sync(&self.sessions, &tabs.recent, &mut tabs.slots, cx);
        list.reveal_lead(ScrollStrategy::Center);
        tabs.list = Some(list);
        focus
    }

    /// Drop the menu's list and end any input its filter still holds.
    pub(super) fn retire_menu_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.tabs.list.take() {
            list.field.update(cx, |field, cx| field.retire(window, cx));
        }
    }

    /// Follow a finished Open or save while a menu shows a list.
    pub(crate) fn refresh_tab_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.follow_tab_list(window, cx) {
            cx.notify();
        }
    }

    /// Bring the list up to date. A focused row that leaves the list hands its
    /// focus to the filter before the next frame.
    fn follow_tab_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tabs = &mut self.tabs;
        let Some(list) = &mut tabs.list else {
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

    /// Keep a focused row in full view when the rows' space or scale changes.
    /// This runs before the rows are placed, so it takes effect in that frame.
    fn resize_tab_list(&mut self, size: Size<Pixels>, window: &Window) {
        if let Some(list) = &mut self.tabs.list
            && list.extent.changed(size, window.scale_factor())
            && let Some(row) = list.focused_row(window)
        {
            list.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// The filter takes over focus that left the menu, such as from a row that
    /// scrolled away.
    pub(crate) fn tab_list_fallback(&self, cx: &gpui::App) -> Option<FocusHandle> {
        self.tabs.list.as_ref().map(|list| list.focus(cx))
    }

    #[cfg(windows)]
    pub(crate) fn tab_filter_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        let list = self.tabs.list.as_ref();
        list.is_some_and(|list| list.focus(cx).is_focused(window))
    }

    #[cfg(windows)]
    pub(crate) fn tab_row_focused(&self, window: &Window) -> bool {
        let list = self.tabs.list.as_ref();
        list.is_some_and(|list| list.focused(window).is_some())
    }

    /// Forget a held Enter when focus, the pointer or the window interrupts it.
    pub(crate) fn disarm_tab_filter(&mut self) {
        if let Some(list) = &mut self.tabs.list {
            list.disarm();
        }
    }

    fn tab_filter_event(
        &mut self,
        emitter: &Entity<TextField>,
        event: &Event,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = &mut self.tabs;
        let Some(list) = tabs.list.as_mut().filter(|list| list.field == *emitter) else {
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
                list.enter.press(tabs.epoch, target);
            }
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
        let epoch = self.tabs.epoch;
        let Some(list) = &mut self.tabs.list else {
            return;
        };
        let ready = window.is_window_active() && list.focus(cx).is_focused(window);
        let target = list.enter_target(cx).filter(|_| ready);
        if let Some(choice) = list.enter.release(epoch, target) {
            cx.stop_propagation();
            self.choose_row(choice, window, cx);
        }
    }

    fn choose_row(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let action = match choice {
            Choice::Tab(id) if self.sessions.position(id).is_some() => Action::Switch(id),
            Choice::Tab(_) => {
                self.follow_tab_list(window, cx);
                cx.notify();
                return;
            }
            Choice::File(path) => Action::Open(path.to_path_buf()),
        };
        self.activate_desktop(action, window, cx);
    }

    /// Leave every key to the input method while it composes in the filter.
    /// Every key pressed in a list comes here first, so this also ends a hint.
    pub(super) fn tab_filter_composing(
        &mut self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.cancel_key_hints(cx);
        let Some(list) = &mut self.tabs.list else {
            return false;
        };
        if !event.is_held {
            list.disarm();
        }
        let field = list.field.read(cx);
        field.focus().is_focused(window) && field.composing()
    }

    /// Move between the filter and the rows.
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
        let Some(list) = &self.tabs.list else {
            return;
        };
        let at = list.focused_row(window).map_or(Stop::Filter, Stop::Row);
        let lead = list.lead().unwrap_or_default();
        let Some(next) = step(at, &key.key, list.count(), lead) else {
            return;
        };
        let (focus, row) = match next {
            Stop::Filter => (list.focus(cx), None),
            Stop::Row(i) => {
                let Some(choice) = list.choice(i) else {
                    return;
                };
                // The row must be in the next frame to keep its focus.
                list.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                (list.targets[&choice].focus.clone(), Some(choice))
            }
        };
        self.tab_navigation = true;
        window.focus(&focus, cx);
        if let Some(choice) = row {
            self.arm_key_hint(choice, &focus, window, cx);
        }
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
    }

    /// The menu's filter, its rows within the spare height, and a spoken result
    /// count.
    pub(super) fn menu_list(
        &self,
        room: f32,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<[AnyElement; 3]> {
        let list = self.tabs.list.as_ref()?;
        let blank = list.field.read(cx).blank();
        let count = list.count();
        let height = list_height(count, room - CONTROL_HEIGHT);
        let label = list.section.filter();
        let id = "open-tabs-filter";
        let filter = TextField::element(&list.field, id, label, p, self.tab_navigation, cx)
            .children(blank.then(|| {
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
                            .child(gpui::Text::new_inaccessible(label.into())),
                    )
            }));
        // Listen on the window because controls hide presses from the surface.
        let host = cx.weak_entity();
        let presses = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let scrolled = host.clone();
                window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                    if phase.capture() {
                        let _ = scrolled.update(cx, |host, cx| host.cancel_key_hints(cx));
                    }
                });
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
                    host.resize_tab_list(bounds.size, window);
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
                host.tab_list_rows(range, p, window, cx)
            }),
        )
        .track_scroll(&list.scroll)
        .size_full();
        let cue = viewport::list_cue(p, &list.scroll);
        let rows = div()
            .id("open-tab-list")
            .relative()
            .flex_none()
            .w_full()
            .h(px(height))
            .role(Role::ListBox)
            .aria_label(list.section.label())
            .aria_size_of_set(count)
            .child(presses)
            // Measure before the rows below take their scroll position.
            .child(extent)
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
            .role(Role::Status)
            .aria_label(announcement)
            .a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
            .flex_none()
            .when_some(empty, |el, empty| {
                el.p_2()
                    .text_color(gpui::rgb(p.quiet))
                    .child(gpui::Text::new_inaccessible(empty.into()))
            });
        Some([
            filter.into_any_element(),
            rows.into_any_element(),
            status.into_any_element(),
        ])
    }

    /// Build only the rows the list asks for.
    fn tab_list_rows(
        &self,
        range: Range<usize>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(list) = &self.tabs.list else {
            return Vec::new();
        };
        let filtering = list.focus(cx).is_focused(window);
        let epoch = self.tabs.epoch;
        // After any pointer input, only the pointer's own hint can show.
        let keyboard = window.is_window_active() && window.last_input_was_keyboard();
        let depth = self.chrome(window).depth;
        list.hint.clear_pages();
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
                            path: tab.full_path.clone(),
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
                            path: Some(file.full_path.clone()),
                            active: false,
                            modified: false,
                        }
                    }
                };
                let kind = if row.active {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                };
                let hint = (keyboard
                    && list.hint.names(epoch, &choice)
                    && target.focus.is_focused(window))
                .then(|| hint::row_hint(&self.sessions, &self.tabs.recent, &choice))
                .flatten()
                .map(|text| hint::key_hint(p, &list.hint, ROW, depth, text));
                let lead = filtering && !row.active && list.lead() == Some(index);
                let id = ("open-tab", target.slot);
                let face = button(self.tab_navigation, cx, p, id, text::OPEN_TABS, kind)
                    .justify_start()
                    .w_full()
                    .h(px(ROW))
                    .whitespace_nowrap()
                    // Show which row Enter will choose from the filter.
                    .when(lead, |el| {
                        el.bg(surfaces::color(p.theme.control(kind).hover))
                    })
                    .role(Role::ListBoxOption)
                    .aria_label(row.label.clone())
                    .when_some(row.path.clone(), |el, path| el.aria_description(path))
                    .aria_selected(row.active)
                    .aria_position_in_set(index);
                let (host, hinted) = (cx.weak_entity(), choice.clone());
                let face = face.tooltip(move |_, cx| {
                    let (host, choice) = (host.clone(), hinted.clone());
                    cx.new(|_| hint::RowHint { host, choice }).into()
                });
                let row = self.guarded_action(
                    row.fill(face, p),
                    modal::Target::Desktop(epoch, target.slot),
                    &target.focus,
                    cx,
                    move |host, window, cx| {
                        host.choose_row(choice.clone(), window, cx);
                    },
                );
                let row = div()
                    .relative()
                    .w_full()
                    .h(px(ROW))
                    .child(row)
                    .children(hint);
                Some(row.into_any_element())
            })
            .collect()
    }
}

struct RowFace {
    name: String,
    location: Option<String>,
    /// The complete accessible name.
    label: String,
    /// The accessible description, prepared with the row's labels.
    path: Option<Arc<str>>,
    active: bool,
    modified: bool,
}

impl RowFace {
    fn fill<E: ParentElement>(&self, row: E, p: Palette) -> E {
        let ink = if self.active { tab_ink(p, true) } else { p.ink };
        row.child(lead(FileType::of(&self.name).icon(), ink))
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
                    .then(|| icon(Icon::Dot, IconSize::Medium, ink)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use Stop::{Filter, Row};

    #[test]
    fn arrows_visit_every_stop_and_stay_in_the_menu() {
        let step = |at, key| step(at, key, 3, 1);
        assert_eq!(step(Filter, "down"), Some(Row(1)));
        let mut at = Filter;
        for expected in [Row(2), Row(1), Row(0), Filter] {
            at = step(at, "up").expect("previous stop");
            assert_eq!(at, expected);
        }
        assert_eq!(step(Row(1), "down"), Some(Row(2)));
        assert_eq!(step(Row(2), "down"), Some(Filter));
    }

    #[test]
    fn tab_crosses_the_rows_in_one_step_and_home_leaves_the_caret_alone() {
        let step = |at, key| step(at, key, 3, 1);
        assert_eq!(step(Filter, "tab"), Some(Row(1)));
        for row in 0..3 {
            assert_eq!(step(Row(row), "tab"), Some(Filter));
            assert_eq!(step(Row(row), "home"), Some(Row(0)));
            assert_eq!(step(Row(row), "end"), Some(Row(2)));
            assert_eq!(step(Row(row), "enter"), None);
        }
        for key in ["home", "end", "left", "a", "enter"] {
            assert_eq!(step(Filter, key), None);
        }
    }

    #[test]
    fn an_empty_list_keeps_focus_in_the_filter() {
        for key in ["down", "up", "tab"] {
            assert_eq!(step(Filter, key, 0, 0), Some(Filter));
        }
    }

    #[test]
    fn a_changed_list_retires_only_presses_on_its_own_rows() {
        let mut slots = Slots::default();
        let rows = [slots.take(), slots.take()];
        let elsewhere = slots.take();
        let owns = |target| names_row(target, rows.into_iter());
        for slot in rows {
            assert!(owns(modal::Target::Desktop(9, slot)));
            assert!(!owns(modal::Target::Sidebar(9, slot)));
        }
        // Another list, a header control and a save decision keep theirs.
        assert!(!owns(modal::Target::Desktop(9, elsewhere)));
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
    fn enter_held_on_a_recent_match_dies_with_its_menu() {
        let recent = || Choice::File(Path::new("notes.md").into());
        let mut enter = EnterPress::default();
        enter.press(4, Some(recent()));
        // Another menu page opens on the same match before the release.
        assert_eq!(enter.release(5, Some(recent())), None);
        assert_eq!(enter.release(4, Some(recent())), None);
        // A new press there works.
        enter.press(5, Some(recent()));
        assert_eq!(enter.release(5, Some(recent())), Some(recent()));
    }

    #[test]
    fn only_a_new_height_or_scale_reveals_the_focused_row() {
        let size = |width, height| gpui::size(px(width), px(height));
        let mut extent = Extent::default();
        // Mounting keeps the place that opening the list chose.
        assert!(!extent.changed(size(242., 300.), 1.));
        // Wheel scrolling and hover redraw at the same size.
        for _ in 0..3 {
            assert!(!extent.changed(size(242., 300.), 1.));
        }
        // Each resize reveals once, in either direction.
        for next in [size(242., 120.), size(242., 300.)] {
            assert!(extent.changed(next, 1.));
            assert!(!extent.changed(next, 1.));
        }
        // A new width alone does not pull the list back to it.
        for width in [200., 201., 410.] {
            assert!(!extent.changed(size(width, 300.), 1.));
        }
        // Moving to a 125% display and back reveals once each way, though the
        // height stays. Row 200 alone moves by 80 px.
        for scale in [1.25, 1.] {
            assert!(extent.changed(size(410., 300.), scale));
            for width in [410., 242., 410.] {
                assert!(!extent.changed(size(width, 300.), scale));
            }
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
