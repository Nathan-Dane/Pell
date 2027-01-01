//! The folder tree and the search above it, bound to the window's browser. The
//! browser owns every row, its focus and its filter. This draws them, passes on
//! keys and presses, and runs the browser's work away from the input thread.
use super::{
    BACK, BUTTON_BORDER, CHOOSE, name_clipped,
    popup::{Kind, LocationOrigin, pointer_anchor},
    within,
};
use crate::{
    Host, Palette, button,
    controls::ButtonKind,
    field::{Event, TextField, search},
    files::PathAction,
    icon::{Hint, Icon, IconSize, icon, lead},
    modal, surfaces, viewport,
};
use gpui::{
    AnyElement, Bounds, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Pixels, Role,
    SharedString, Stateful, Subscription, UniformListScrollHandle, Window, accesskit, canvas, div,
    fill, point, prelude::*, px, rgb, size, uniform_list,
};
use pell_design::{
    appearance::{BorderPolicy, BorderRole, Color, Stroke, SurfaceRole},
    placement::browser::{
        self, Area, Contents, List, ListEnd, Motion, PANEL_PADDING, ROW_HEIGHT, ROW_PITCH,
        ROW_RADIUS, RowKind, SCROLL_RULE_TOP, SECTION_GAP,
    },
};
use pell_views::{
    presentation::{
        field::Field,
        files::labels as text,
        sidebar::{
            ActiveState, BrowseError, Destination, EntryKind, FolderState, Location, Move, Row,
            Target as Entry,
        },
    },
    tool::Tool,
    window::{
        WindowSessions,
        browser::{Browser, PlaceTarget, Reply},
    },
};
use std::{cell::Cell, ops::Range, path::Path, rc::Rc};

const SEARCH_BYTES: usize = 256;
const LABEL_LINE: f32 = 16.;
/// A folder's name and the note below it share the height of one row. Their lines
/// overlap by less than the room that each leaves around its letters.
const NOTED_LABEL_TOP: f32 = 0.;
const NOTE_TOP: f32 = 14.;
const NOTE_LINE: f32 = 14.;
const FOLDER_WEIGHT: FontWeight = FontWeight::MEDIUM;
/// The line under the search in more contrast.
const SCROLL_RULE: f32 = 1.;
/// Rows a crowded sheet keeps above its file messages.
const LEAST_ROWS: f32 = 2.;
const TREE: &str = "folder-tree";
const ROW: &str = "folder-row";

/// The search field and the tree's focus and scroll position. They stay while
/// Files is hidden, so it returns to the same place.
pub(super) struct View {
    pub search: Entity<TextField>,
    /// The tree is one stop. The browser knows which of its rows has focus.
    pub tree: FocusHandle,
    /// Returning from Refresh is not a request to reveal a row.
    pub keep_scroll_on_focus: bool,
    scroll: UniformListScrollHandle,
    placed: Rc<Cell<Placed>>,
    _focus: Subscription,
}

impl View {
    fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.0.borrow().base_handle.offset().y)
    }

    pub(super) fn stand_moved(&self, stand: Stand) -> bool {
        self.placed
            .get()
            .drawn
            .is_some_and(|list| stand.moved(list, self.scrolled()))
    }
}

/// What the next frame needs to place the rows. They are measured only then,
/// because messages in a sheet can shorten their viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Placed {
    /// The list in the last frame.
    drawn: Option<List>,
    /// The list when it last had room for rows, which its offset belongs to.
    settled: Option<List>,
    /// A row to bring into view, once there is room for one.
    reveal: Option<usize>,
}

impl Placed {
    /// Why this list has to move. Only a list with other measures needs to know
    /// which row has keyboard focus, so only then is it looked up.
    fn motion(self, list: List, scrolled: f32, focused: impl FnOnce() -> Option<usize>) -> Motion {
        let before = self.settled.filter(|before| !before.measures_like(list));
        Motion {
            pitch: before
                .map(|before| before.pitch)
                .filter(|pitch| *pitch != list.pitch),
            // GPUI rounds the end of a list, so allow for less than a pixel.
            at_end: before.is_some_and(|before| {
                let end = before.end();
                list.viewport < before.viewport && end > 0. && scrolled > end - 1.
            }),
            reveal: self.reveal,
            keep: before
                .filter(|_| self.reveal.is_none())
                .and_then(|_| focused()),
        }
    }

    /// Settle this frame's list, and return where it stands. Without any room
    /// it stays as it was, and a request waits.
    fn place(&mut self, list: List, scrolled: f32, focused: impl FnOnce() -> Option<usize>) -> f32 {
        self.drawn = Some(list);
        if !list.has_room() {
            return scrolled;
        }
        let at = list.settle(scrolled, self.motion(list, scrolled, focused));
        self.settled = Some(list);
        self.reveal = None;
        at
    }
}

/// Where a folder's row stands while its options are open beside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stand {
    pub row: usize,
    top: f32,
    list: List,
}

impl Stand {
    pub fn new(list: List, row: usize, scrolled: f32) -> Self {
        Self {
            row,
            top: list.row_top(row, scrolled),
            list,
        }
    }

    fn options_anchor(
        self,
        area: Area,
        button: Area,
        pointer: Option<gpui::Point<Pixels>>,
    ) -> Area {
        if let Some(at) = pointer {
            return pointer_anchor(at);
        }
        let top = self
            .top
            .clamp(0., (self.list.viewport - self.list.pitch).max(0.));
        Area {
            left: area.left + button.left,
            top: area.top + top + button.top,
            ..button
        }
    }

    /// Whether the row or its viewport is elsewhere in this frame. The list
    /// also moves when rows below leave it shorter than it was scrolled.
    fn moved(self, list: List, scrolled: f32) -> bool {
        let top = list.row_top(self.row, scrolled.min(list.end()));
        !self.list.measures_like(list) || (top - self.top).abs() >= 1.
    }
}

/// Everything about a row that its place in the list and its entry decide. The
/// drawing reads this and looks nothing up again.
#[derive(Clone, Debug, PartialEq)]
struct RowLook {
    place: browser::Row,
    /// The top of its face, measured from the top of the viewport.
    top: f32,
    opacity: f32,
    fill: Color,
    /// Takes the place of the fill under the pointer.
    hover: Color,
    /// Lies over the fill where the row is pressed.
    pressed: Color,
    /// Lies behind the row's options under the pointer.
    options: Color,
    edge: Option<Stroke>,
    label: SharedString,
    label_area: Area,
    note: Option<(&'static str, Area)>,
    /// The name.
    ink: u32,
    /// The icon beside the name.
    icon: u32,
    /// The arrow and note.
    mark: u32,
    current_label: Option<&'static str>,
    /// Only files expose a selection state, even when a folder stands in for one.
    selected: Option<bool>,
    /// Why the row has a dot, which is why its tab has one.
    unsaved: Option<&'static str>,
}

impl RowLook {
    /// `current` is the row that [`current_row`] found for this drawing.
    fn new(row: &Row<'_>, width: f32, top: f32, current: Option<Entry>, p: Palette) -> Self {
        let current = current == Some(row.target);
        let kind = if row.kind == EntryKind::Folder {
            RowKind::Folder
        } else {
            RowKind::File
        };
        let place = browser::row(width, row.depth.into(), kind);
        let troubled =
            row.kind == EntryKind::Unavailable || matches!(row.state, Some(FolderState::Failed(_)));
        let quiet = p.theme.files_secondary().rgb;
        let (ink, icon, mark) = if troubled {
            let warning = p.theme.warning().rgb;
            (warning, warning, warning)
        } else if current {
            let strong = p.theme.file_row_foreground(true).rgb;
            (strong, strong, quiet)
        } else {
            (p.ink, quiet, quiet)
        };
        let note = folder_note(row).map(|note| {
            let area = Area {
                top: NOTE_TOP,
                height: NOTE_LINE,
                ..place.label
            };
            (note, area)
        });
        let mut label_area = place.label;
        if note.is_some() {
            label_area.top = NOTED_LABEL_TOP;
        }
        let face = p.theme.control(ButtonKind::Quiet);
        // Nothing lies over the current fill, so the pointer changes nothing.
        let (fill, hover, pressed, options) = if current {
            let fill = Color {
                rgb: p.current_row(),
                alpha: 1.,
            };
            (fill, fill, face.fill, face.fill)
        } else {
            (face.fill, face.hover, face.pressed, face.hover)
        };
        let edge = (current && high_contrast(p))
            .then(|| p.theme.border(BorderRole::Entity))
            .flatten();
        Self {
            place,
            top,
            opacity: 1.,
            fill,
            hover,
            pressed,
            options,
            edge,
            label: row.label.to_owned().into(),
            label_area,
            note,
            ink,
            icon,
            mark,
            current_label: current.then_some(if row.kind == EntryKind::Folder {
                text::HOLDS_CURRENT_FILE
            } else {
                text::CURRENT_FILE
            }),
            selected: (row.kind == EntryKind::File).then_some(current),
            unsaved: None,
        }
    }

    /// Fade the whole row by its place. Without this it is cut cleanly.
    fn faded(mut self, list: List, end: ListEnd) -> Self {
        self.opacity = list.opacity(self.top, end);
        self
    }
}

/// The width of the rows, and how they meet the edges of their viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    width: f32,
    end: ListEnd,
    /// More contrast rules off a scrolled list instead of fading its rows.
    contrast: bool,
}

impl Frame {
    /// Rows never show above the line that more contrast draws.
    fn start(self) -> f32 {
        if self.contrast {
            SCROLL_RULE_TOP + SCROLL_RULE
        } else {
            0.
        }
    }

    /// The list as this window rounds it.
    fn list(self, viewport: f32, rows: usize, window: &Window) -> List {
        let snap = |length: f32| f32::from(window.pixel_snap(px(length)));
        List {
            viewport,
            start: snap(self.start()),
            pitch: snap(ROW_PITCH),
            face: snap(ROW_HEIGHT),
            bottom: snap(PANEL_PADDING),
            rows,
        }
    }
}

/// What every row of one drawing shares.
#[derive(Clone, Copy)]
struct Drawing {
    frame: Frame,
    /// The row that stands for the document in front.
    current: Option<Entry>,
    live: bool,
    clipboard: bool,
    p: Palette,
}

/// What the list is drawn from, besides the browser's rows.
pub(super) struct Shown<'a> {
    pub contents: &'a Contents,
    pub end: ListEnd,
    /// The folder on show, described once for the whole sidebar.
    pub location: Option<&'a Location>,
}

/// How far above the panel's edge the scroll thumb stops. It stands beside the
/// rows, where the panel's round corner begins earlier.
fn thumb_end(end: ListEnd) -> f32 {
    match end {
        ListEnd::Messages => 0.,
        ListEnd::Panel => {
            let side = PANEL_PADDING - f32::from(viewport::SCROLL_THUMB_WIDTH);
            browser::corner_rise(side) + f32::from(viewport::SCROLL_THUMB_INSET)
        }
    }
}

fn browse_error(error: BrowseError) -> &'static str {
    match error {
        BrowseError::Missing => text::FOLDER_MISSING,
        BrowseError::Denied => text::FOLDER_DENIED,
        BrowseError::Offline => text::FOLDER_OFFLINE,
        BrowseError::Replaced => text::FOLDER_REPLACED,
        BrowseError::NotFolder => text::NOT_FOLDER,
        BrowseError::Unsupported => text::FOLDER_UNSUPPORTED,
        BrowseError::Failed => text::FOLDER_FAILED,
    }
}

/// Why the browsed folder could not be read again. Its earlier rows still fill
/// the place where the tree would say so.
fn listing_error(browser: &Browser) -> Option<BrowseError> {
    match browser.state() {
        Some(FolderState::Failed(error)) if browser.count() > 0 => Some(error),
        _ => None,
    }
}

/// The row of the document in front, or the closed folder that hides it. This is
/// for presentation only and proves nothing about the file.
fn current_row(sessions: &WindowSessions) -> Option<Entry> {
    let path = sessions.active()?.path()?;
    row_showing(sessions.browser(), &path)
}

fn row_showing(browser: &Browser, path: &Path) -> Option<Entry> {
    match browser.active_state(path) {
        ActiveState::Listed(row) | ActiveState::Collapsed(row) => Some(row),
        ActiveState::Filtered | ActiveState::Outside | ActiveState::Missing => None,
    }
}

/// The listed files whose tab in this window has a dot, each with what the row
/// says about it. Like the current row, this goes by name and proves nothing
/// about the file.
fn unsaved_rows(sessions: &WindowSessions) -> Vec<(Entry, &'static str)> {
    let browser = sessions.browser();
    sessions
        .items()
        .filter_map(|(_, screen)| {
            let details = screen.details()?;
            if !details.needs_confirmation() {
                return None;
            }
            let label = if details.identity.modified {
                text::UNSAVED_EDITS
            } else {
                text::CHECK_SAVE
            };
            match browser.active_state(details.path()?) {
                ActiveState::Listed(row) => Some((row, label)),
                _ => None,
            }
        })
        .collect()
}

/// The row a focused tree stands on. Without one it starts at the first, once
/// the entries have their final order.
fn entry_row(browser: &mut Browser) -> Option<usize> {
    let row = browser.focused_row();
    let ordered = !matches!(
        browser.state(),
        Some(FolderState::Loading | FolderState::Unlisted)
    );
    if row.is_none() && ordered {
        browser.move_focus(Move::First)
    } else {
        row
    }
}

fn moved_row(browser: &mut Browser, before: Option<usize>) -> Option<usize> {
    entry_row(browser).filter(|&row| Some(row) != before)
}

/// Filter by this text and return the row to bring into view. A focused tree
/// keeps its row in view, or the closest folder around it once clearing hides
/// that row again. The search shows the matches from the top. Text that is
/// already applied leaves the scroll position alone.
fn apply_filter(browser: &mut Browser, text: &str, in_tree: bool) -> Option<usize> {
    if browser.filter() == text {
        return None;
    }
    browser.set_filter(text);
    let row = if in_tree { entry_row(browser) } else { None };
    Some(row.unwrap_or_default())
}

/// What an empty tree says. Nothing while matches are still on their way.
fn empty_message(
    state: Option<FolderState>,
    opening: bool,
    filtering: bool,
    pending: bool,
) -> Option<&'static str> {
    use FolderState::{Failed, Loading, Ready, Stopped, Unlisted};
    match state {
        _ if opening => Some(text::LOADING_FOLDER),
        None => None,
        Some(Failed(error)) => Some(browse_error(error)),
        Some(Loading | Unlisted) => Some(text::LOADING_FOLDER),
        Some(Stopped) => Some(text::FOLDER_FAILED),
        Some(Ready) if pending => None,
        Some(Ready) if filtering => Some(text::NO_MATCHES),
        Some(Ready) => Some(text::EMPTY_FOLDER),
    }
}

/// The icon beside a message about the whole folder. An empty folder and a
/// search without matches are plain words.
fn message_icon(state: Option<FolderState>, opening: bool) -> Option<Icon> {
    match state {
        _ if opening => Some(Icon::Loading),
        Some(FolderState::Loading | FolderState::Unlisted) => Some(Icon::Loading),
        Some(FolderState::Failed(_) | FolderState::Stopped) => Some(Icon::FolderWarning),
        Some(FolderState::Ready) | None => None,
    }
}

/// The problem or note shared by the tooltip and accessible description.
fn row_detail(row: &Row<'_>) -> Option<&'static str> {
    match (row.kind, row.state) {
        (_, Some(FolderState::Failed(error))) => Some(browse_error(error)),
        (_, Some(FolderState::Loading)) => Some(text::LOADING_FOLDER),
        (EntryKind::Link, _) => Some(text::FOLDER_LINK),
        (EntryKind::Unavailable, _) => Some(text::ENTRY_UNAVAILABLE),
        _ => folder_note(row),
    }
}

fn row_hint(label: &SharedString, detail: Option<&str>, clipped: bool) -> Option<SharedString> {
    match (clipped, detail) {
        (true, Some(detail)) => Some(format!("{label}\n{detail}").into()),
        (true, None) => Some(label.clone()),
        (false, detail) => detail.map(SharedString::from),
    }
}

/// What an open folder says below its name, where its missing rows cannot. An
/// unreadable folder never looks empty, even without its color.
fn folder_note(row: &Row<'_>) -> Option<&'static str> {
    if row.expanded != Some(true) {
        return None;
    }
    match (row.state, row.children) {
        (Some(FolderState::Failed(error)), _) => Some(browse_error(error)),
        (Some(FolderState::Ready), Some(0)) => Some(text::EMPTY_FOLDER),
        _ => None,
    }
}

fn folder_target(row: &Row<'_>) -> Option<Entry> {
    (row.kind == EntryKind::Folder).then_some(row.target)
}

fn row_options(kind: EntryKind, clipboard: bool) -> bool {
    kind == EntryKind::Folder
        || PathAction::Copy.available(kind, clipboard)
        || PathAction::Reveal.available(kind, clipboard)
}

fn context_key(event: &KeyDownEvent) -> bool {
    let key = &event.keystroke;
    let m = key.modifiers;
    !m.control
        && !m.alt
        && !m.platform
        && ((m.shift && key.key == "f10")
            || (cfg!(any(target_os = "windows", target_os = "linux"))
                && !m.shift
                && key.key == "menu"))
}

fn tree_move(key: &str) -> Option<Move> {
    Some(match key {
        "up" => Move::Previous,
        "down" => Move::Next,
        "home" => Move::First,
        "end" => Move::Last,
        "right" => Move::Into,
        "left" => Move::Out,
        _ => return None,
    })
}

impl Host {
    /// Start the search and tree once and return the search's focus.
    pub(super) fn mount_browser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(view) = &self.sidebar.view {
            return view.search.read(cx).focus().clone();
        }
        let model = Field::new("", SEARCH_BYTES).expect("empty search");
        let search = cx.new(|cx| search::input(model, window, cx));
        cx.subscribe_in(&search, window, Self::search_event)
            .detach();
        let focus = search.read(cx).focus().clone();
        let tree = cx.focus_handle().tab_stop(true);
        cx.on_blur(&tree, window, |host, _, _| host.cancel_listed_focus())
            .detach();
        let focused = cx.on_focus(&tree, window, |host, window, cx| {
            let returning = host
                .sidebar
                .view
                .as_mut()
                .is_some_and(|view| std::mem::take(&mut view.keep_scroll_on_focus));
            if !returning {
                host.hold_row(None, window);
            }
            cx.notify();
        });
        self.sidebar.view = Some(View {
            search,
            tree,
            keep_scroll_on_focus: false,
            scroll: UniformListScrollHandle::new(),
            placed: Rc::default(),
            _focus: focused,
        });
        focus
    }

    pub(super) fn tree_focus(&self) -> Option<FocusHandle> {
        self.sidebar.view.as_ref().map(|view| view.tree.clone())
    }

    /// Whether the tree stands in the sidebar, rather than the way to a folder.
    pub(super) fn has_tree(&self) -> bool {
        let browser = self.sessions.browser();
        browser.is_opening() || browser.state().is_some()
    }

    /// Bring a row into view in the next frame.
    pub(super) fn scroll_tree(&self, row: usize) {
        if let Some(view) = &self.sidebar.view {
            view.placed.set(Placed {
                reveal: Some(row),
                ..view.placed.get()
            });
        }
    }

    /// Give a tree with keyboard focus a row, and bring that row into view when
    /// it is no longer where it was. A press chooses its own row instead.
    pub(super) fn hold_row(&mut self, before: Option<usize>, window: &Window) {
        let keyboard = self.tab_navigation || window.last_input_was_keyboard();
        let view = self.sidebar.view.as_ref();
        if !keyboard || !view.is_some_and(|view| view.tree.is_focused(window)) {
            return;
        }
        if let Some(row) = moved_row(self.sessions.browser_mut(), before) {
            self.scroll_tree(row);
        }
    }

    // Search

    fn search_event(
        &mut self,
        _: &Entity<TextField>,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter has nothing to open yet, and the sidebar handles Escape first.
        let Event::Change(value) = event else {
            return;
        };
        self.cancel_listed_focus();
        let view = self.sidebar.view.as_ref();
        let in_tree = view.is_some_and(|view| view.tree.is_focused(window));
        // A new location already emptied its own filter and chose its place.
        let Some(row) = apply_filter(self.sessions.browser_mut(), value, in_tree) else {
            return;
        };
        // Typing a name claims focus from a file that is still opening.
        self.sessions.yield_focus();
        self.scroll_tree(row);
        self.run_browser(window, cx);
        cx.notify();
    }

    /// Whether an input method still owns the keys in the search.
    pub(super) fn search_composing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.sidebar.view.as_ref().is_some_and(|view| {
            let search = view.search.read(cx);
            search.focus().is_focused(window) && search.composing()
        })
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.sidebar.view
            && !view.search.read(cx).blank()
        {
            view.search
                .update(cx, |search, cx| search.clear(window, cx));
        }
    }

    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.mount_browser(window, cx);
        self.focus_control(&search, window, cx);
    }

    /// Another location starts without a filter. Text that an input method
    /// still holds cannot be cleared, so it filters the new location instead.
    fn follow_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.sidebar.view.as_ref().map(|view| view.search.clone()) else {
            return;
        };
        let browser = self.sessions.browser_mut();
        if search.read(cx).value() == browser.filter() {
            return;
        }
        search.update(cx, |search, cx| search.clear(window, cx));
        browser.set_filter(search.read(cx).value());
    }

    // Background work

    /// Follow any change to the browser: match the search, start the work that
    /// is waiting and draw again.
    pub(super) fn browsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_filter(window, cx);
        self.run_browser(window, cx);
        cx.notify();
    }

    /// Run every job the browser allows now. Each reply makes room for more.
    pub(crate) fn run_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.retire_stale_path_copy(self.sessions.browser());
        while let Some(work) = self.sessions.browser_mut().next_work() {
            let job = cx.background_spawn(async move { work.run() });
            cx.spawn_in(window, async move |host, cx| {
                let mut reply = Some(job.await);
                let _ = host.update_in(cx, |host, window, cx| {
                    if let Some(reply) = reply.take() {
                        host.deliver_browse(reply, window, cx);
                    }
                });
                // The window has closed. A reply can be large or hold a folder
                // open, so let go of it on a worker too.
                if let Some(reply) = reply {
                    cx.background_spawn(async move { drop(reply) }).detach();
                }
            })
            .detach();
        }
    }

    fn deliver_browse(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        // Another document or place for the focus ends Show before this reply can
        // move it on.
        self.settle_show(window, cx);
        let browser = self.sessions.browser_mut();
        let (opening, row) = (browser.is_opening(), browser.focused_row());
        if browser.deliver(reply) {
            if opening && !browser.is_opening() {
                self.sidebar.choice_failure = browser.choice_error().map(browse_error);
                if self.sidebar.choice_failure.is_none() {
                    self.scroll_tree(0);
                }
            }
            self.follow_filter(window, cx);
            self.hold_row(row, window);
            if let Some((_, entry)) = self.sidebar.listed.and_then(|claim| claim.row)
                && self.focused_file() != Some(entry)
            {
                self.cancel_listed_focus();
            }
            self.follow_show(window, cx);
            cx.notify();
        }
        self.run_browser(window, cx);
    }

    /// Messages about the last choice and the browsed folder, while Files shows.
    /// Neither hides or clears the other.
    pub(crate) fn folder_notices(&self) -> [Option<&'static str>; 2] {
        if !self.sidebar.visible() {
            return [None; 2];
        }
        let listing = listing_error(self.sessions.browser()).map(browse_error);
        [self.sidebar.choice_failure, listing]
    }

    // Locations

    /// Choose a folder in the system's picker. The current one stays until the
    /// new one has opened.
    pub(super) fn browse_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.sidebar.picking, true) {
            return;
        }
        self.cancel_listed_focus();
        self.sidebar.choice_failure = None;
        let choice = self.sessions.browser_mut().begin_choice();
        let picker = pell_platform::pick_folder(cx);
        cx.spawn_in(window, async move |host, cx| {
            let picked = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                host.sidebar.picking = false;
                if !host.sessions.browser().is_current_picker(&choice) {
                    cx.notify();
                    return;
                }
                if picked.is_err() {
                    host.sidebar.choice_failure = Some(text::PICKER_FAILED);
                }
                let folder = picked.unwrap_or_default();
                let chosen = host.sessions.browser_mut().finish_choice(choice, folder);
                // A menu opened meanwhile keeps the focus until it closes.
                if chosen
                    && host.sidebar.popup.is_none()
                    && host.sidebar_focused(window, cx)
                    && let Some(tree) = host.tree_focus()
                {
                    host.tab_navigation |= window.last_input_was_keyboard();
                    window.focus(&tree, cx);
                }
                host.browsed(window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Browse a place from the menu. The marked one only closed it, which left
    /// the focus on its button.
    pub(super) fn visit_place(
        &mut self,
        place: &PlaceTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sessions.browser_mut().visit_place(place) {
            return;
        }
        self.sidebar.choice_failure = None;
        self.scroll_tree(0);
        if let Some(tree) = self.tree_focus() {
            self.tab_navigation |= window.last_input_was_keyboard();
            window.focus(&tree, cx);
        }
        self.browsed(window, cx);
    }

    pub(super) fn enter_folder(
        &mut self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sessions.browser_mut().enter(entry) {
            self.sidebar.choice_failure = None;
            self.scroll_tree(0);
        }
        self.browsed(window, cx);
    }

    pub(super) fn previous_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.sessions.browser_mut();
        if browser.back() {
            let row = browser.focused_row().unwrap_or_default();
            let last = !browser.can_go_back();
            self.sidebar.choice_failure = None;
            self.scroll_tree(row);
            // The button leaves with the last earlier location.
            if last
                && self.sidebar_control_focused(BACK, window)
                && let Some(tree) = self.tree_focus()
            {
                window.focus(&tree, cx);
            }
        }
        self.browsed(window, cx);
    }

    /// List the folders on show again. The rows stay until the answers arrive.
    pub(super) fn refresh_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sessions.browser_mut().refresh();
        self.browsed(window, cx);
    }

    // Rows

    fn toggle_folder(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_listed_focus();
        let browser = self.sessions.browser_mut();
        if browser.focus(entry) {
            browser.toggle(entry);
        }
        self.browsed(window, cx);
    }

    fn move_in_tree(&mut self, step: Move, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.focused_file();
        if let Some(row) = self.sessions.browser_mut().move_focus(step) {
            if before != self.focused_file() {
                self.cancel_listed_focus();
            }
            self.scroll_tree(row);
        }
        self.tab_navigation = true;
        self.browsed(window, cx);
    }

    pub(super) fn focused_file(&self) -> Option<Entry> {
        let browser = self.sessions.browser();
        let row = browser.row(browser.focused_row()?)?;
        (row.kind == EntryKind::File).then_some(row.target)
    }

    fn activate_file(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tree) = self.tree_focus() else {
            return;
        };
        if !self.sidebar.accepts_file_activation()
            || !window.is_window_active()
            || self.sessions.browser().resolve_file(&entry).is_none()
            || self.commit_table_input(window, cx)
            || !self.sessions.browser_mut().focus(&entry)
        {
            return;
        }
        self.cancel_listed_focus();
        window.focus(&tree, cx);
        let first = self.window_empty() && self.opening.is_none();
        if let Some(id) = self.open_tree_file(&entry, window, cx) {
            // Choosing the first file ends an abandoned launch, as New and Open
            // do. No other reply can come in between, and none is held here.
            if first {
                let held = self.acknowledge_launch(None);
                debug_assert!(held.is_none());
            }
            self.sidebar.listed = Some(super::ListedFocus {
                generation: id,
                row: Some((self.sidebar.epoch, entry)),
            });
        }
        cx.notify();
    }

    pub(crate) fn tree_key_up(
        &mut self,
        event: &gpui::KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((epoch, entry)) = self.sidebar.release_file_key(&event.keystroke.key) else {
            return;
        };
        if self.sidebar_current(epoch)
            && self
                .tree_focus()
                .is_some_and(|tree| tree.is_focused(window))
            && self.focused_file() == Some(entry)
        {
            self.activate_file(entry, window, cx);
        }
        cx.stop_propagation();
    }

    /// The focused row, if it is a folder.
    fn focused_folder(&self) -> Option<Entry> {
        let browser = self.sessions.browser();
        let row = browser.row(browser.focused_row()?)?;
        folder_target(&row)
    }

    /// Down enters the tree from the search. In the tree, arrows, Home and End
    /// move, Enter and Space open a file or toggle a folder, and Shift+F10 shows row
    /// options. Other keys stay with the focused control.
    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &self.sidebar.view else {
            return false;
        };
        let key = &event.keystroke;
        let inside = view.tree.is_focused(window);
        let browser = self.sessions.browser();
        let focused = || browser.row(browser.focused_row()?).map(|row| row.target);
        let m = key.modifiers;
        if context_key(event) {
            let sort = self.sidebar_control_focused(super::SORT, window);
            let location = self.sidebar_control_focused(super::BROWSE, window);
            if !(inside || sort || location) {
                return false;
            }
            if event.is_held || !self.sidebar_current(self.sidebar.epoch()) {
                return true;
            }
            if sort {
                self.show_sort(window, cx);
            } else if location {
                self.show_location_options(LocationOrigin::Button, window, cx);
            } else if let Some(entry) = focused() {
                self.show_row_options(&entry, None, window, cx);
            } else if browser.count() == 0 {
                self.show_location_options(LocationOrigin::List, window, cx);
            }
            return true;
        }
        if inside && let Some(action) = PathAction::shortcut(key) {
            if !event.is_held
                && self.sidebar_current(self.sidebar.epoch())
                && let Some(entry) = focused()
                && let Some(target) = browser.path_target(Destination::Entry(entry))
            {
                self.run_path_action(target, action, window, cx);
            }
            return true;
        }
        if m.shift || m.control || m.alt || m.platform {
            return false;
        }
        if key.key == "down" && view.search.read(cx).focus().is_focused(window) {
            if self.sessions.browser().count() > 0 {
                let tree = view.tree.clone();
                window.focus(&tree, cx);
                match self.sessions.browser().focused_row() {
                    Some(row) => {
                        self.tab_navigation = true;
                        self.scroll_tree(row);
                        cx.notify();
                    }
                    None => self.move_in_tree(Move::First, window, cx),
                }
            }
            return true;
        }
        if !inside {
            return false;
        }
        if let Some(step) = tree_move(&key.key) {
            self.move_in_tree(step, window, cx);
        } else if matches!(key.key.as_str(), "enter" | "space") {
            // A held key opens or closes the folder once.
            if !event.is_held {
                if let Some(entry) = self.focused_folder() {
                    self.toggle_folder(&entry, window, cx);
                } else if let Some(entry) = self.focused_file() {
                    self.sidebar.press_file(entry, key.key == "enter");
                }
            }
        } else {
            return false;
        }
        true
    }

    /// Keep the row in view for focus and dismissal. Button, keyboard and
    /// accessibility requests place the menu where the row comes to rest.
    fn show_row_options(
        &mut self,
        entry: &Entry,
        pointer: Option<gpui::Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let browser = self.sessions.browser_mut();
        let Some(target) = browser.path_target(Destination::Entry(*entry)) else {
            return;
        };
        if !browser.focus(entry) {
            return;
        }
        let Some(index) = browser.focused_row() else {
            return;
        };
        let Some(row) = browser.row(index) else {
            return;
        };
        let kind = row.kind;
        let clipboard = pell_platform::Clipboard::for_window(window).is_some();
        if !row_options(kind, clipboard) {
            return;
        }
        let (name, depth) = (row.label.to_owned(), usize::from(row.depth));
        let count = browser.count();
        let area = self.sidebar_contents(window, cx).list;
        let frame = Frame {
            width: area.width,
            end: ListEnd::Panel,
            contrast: high_contrast(self.desktop_palette(window)),
        };
        let Some(view) = &self.sidebar.view else {
            return;
        };
        let list = List {
            rows: count,
            ..view
                .placed
                .get()
                .drawn
                .unwrap_or_else(|| frame.list(area.height, count, window))
        };
        let stand = Stand::new(list, index, list.reveal(index, view.scrolled()));
        let row_kind = if kind == EntryKind::Folder {
            RowKind::Folder
        } else {
            RowKind::File
        };
        let context = browser::row(area.width, depth, row_kind).context;
        let anchor = stand.options_anchor(area, context, pointer);
        self.scroll_tree(index);
        self.open_popup(
            Kind::Row { target, kind, name },
            anchor,
            Some(stand),
            window,
            cx,
        );
    }

    // Drawing

    /// The rows, from the search to the panel's edge or to the messages that
    /// follow them, or the way to a folder before there is one.
    pub(super) fn tree_body(
        &mut self,
        shown: &Shown<'_>,
        live: bool,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (area, end) = (shown.contents.list, shown.end);
        if !self.has_tree() {
            return self
                .choose_folder_row(area.width, live, p, cx)
                .mt(px(SECTION_GAP))
                .into_any_element();
        }
        let frame = Frame {
            width: area.width,
            end,
            contrast: high_contrast(p),
        };
        let browser = self.sessions.browser();
        let count = browser.count();
        let filtering = browser.is_filtering();
        let message = (count == 0)
            .then(|| {
                let pending = browser.is_filter_pending();
                empty_message(browser.state(), browser.is_opening(), filtering, pending)
            })
            .flatten();
        let label = shown
            .location
            .map_or_else(|| text::FILES.to_owned(), |location| location.label.clone());
        // Rows announce themselves. Only messages and match counts are news.
        let news = match message {
            Some(message) => message.to_owned(),
            None if filtering && !browser.is_filter_pending() => text::listed_items(count),
            None => String::new(),
        };
        let Some(view) = &self.sidebar.view else {
            return div().into_any_element();
        };
        let cue = self.tab_navigation && live && view.tree.is_focused(window);
        // Only the ring around a tree without a focused row asks in every frame.
        let focused = (cue && message.is_none()).then(|| browser.focused_row());
        let ground = Ground {
            host: cx.entity(),
            view,
            rows: count,
            focused,
            stand: self.sidebar.popup.as_ref().and_then(|popup| popup.stand),
            epoch: self.sidebar.epoch(),
            frame,
            p,
        };
        // The space at the end belongs to the content. GPUI skips rows that show
        // only in a list's own bottom padding, so an empty row makes that space
        // and the part of it that is too much stays below the viewport.
        let items = if count == 0 { 0 } else { count + 1 };
        // Found again for every drawing, so it follows the rows and documents.
        let drawing = Drawing {
            frame,
            current: current_row(&self.sessions),
            live,
            clipboard: live && pell_platform::Clipboard::for_window(window).is_some(),
            p,
        };
        let rows = uniform_list(
            "folder-rows",
            items,
            cx.processor(move |host, range: Range<usize>, window, cx| {
                host.tree_rows(range, drawing, window, cx)
            }),
        )
        .track_scroll(&view.scroll)
        .size_full()
        .pt(px(SECTION_GAP));
        let clip = frame.start();
        // Both rounded as the window lays them out, so the end is exact.
        let extra = window.pixel_snap(px(ROW_PITCH)) - window.pixel_snap(px(PANEL_PADDING));
        let rows = div()
            .absolute()
            .inset_0()
            .top(px(clip))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .top(px(-clip))
                    .bottom(-extra)
                    .child(rows),
            );
        let secondary = p.theme.files_secondary().rgb;
        let stroke = p.theme.focus_ring().stroke;
        // Without a focused row or a message, the ring goes around the tree.
        let around = (focused == Some(None)).then(|| {
            div()
                .absolute()
                .inset_0()
                .top(px(SECTION_GAP))
                .bottom(px(PANEL_PADDING))
                .child(surfaces::menu_focus_cue(&view.tree, ROW_RADIUS, stroke, 0.))
        });
        let (host, epoch) = (cx.weak_entity(), self.sidebar.epoch);
        let mark = message_icon(browser.state(), browser.is_opening());
        let message = message.map(|message| {
            div()
                .absolute()
                .top(px(SECTION_GAP))
                .left_0()
                .w_full()
                .h(px(ROW_HEIGHT))
                .px(px(9.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(secondary))
                .gap(px(6.))
                .children(mark.map(|mark| lead(mark, secondary)))
                .child(
                    div()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(message.into())),
                )
                .when(cue, |el| {
                    el.child(surfaces::menu_focus_cue(&view.tree, ROW_RADIUS, stroke, 0.))
                })
        });
        // No bar at rest. It shows while the pointer is over the rows.
        let position = div()
            .absolute()
            .inset_0()
            .top(px(SECTION_GAP))
            .bottom(px(thumb_end(end)))
            .opacity(0.)
            .group_hover(TREE, |bar| bar.opacity(1.))
            .child(viewport::list_cue(p, &view.scroll));
        div()
            .id(TREE)
            .relative()
            .w_full()
            .h(px(area.height))
            .min_h(px(area.height.min(SECTION_GAP + LEAST_ROWS * ROW_PITCH)))
            // File messages in a wide sheet take their room from the rows.
            .flex_shrink(1000.)
            .when(live, |el| {
                el.group(TREE)
                    .on_any_mouse_down(cx.listener(move |host, event, window, cx| {
                        if host.context_press(epoch, event, window, cx) {
                            host.show_location_options(
                                LocationOrigin::Pointer(event.position),
                                window,
                                cx,
                            );
                        }
                    }))
                    .track_focus(&view.tree)
                    .role(Role::Tree)
                    .aria_label(label)
                    .on_a11y_action(accesskit::Action::Focus, move |_, window, cx| {
                        let _ = host.update(cx, |host, cx| {
                            if host.sidebar_current(epoch)
                                && let Some(tree) = host.tree_focus()
                            {
                                host.cancel_show(window, cx);
                                host.tab_navigation = true;
                                window.focus(&tree, cx);
                                cx.notify();
                            }
                        });
                    })
            })
            .child(ground.canvas())
            .child(rows)
            .children(message)
            .children(around)
            .child(position)
            .when(live, |el| {
                el.child(
                    div()
                        .id("folder-news")
                        .absolute()
                        .size_0()
                        .role(Role::Status)
                        .aria_label(news)
                        .a11y_synthetic_children(|b| {
                            b.parent_node().set_live(accesskit::Live::Polite)
                        }),
                )
            })
            .when_some(
                self.sidebar.path_news.clone().filter(|_| live),
                |el, news| {
                    el.child(
                        div()
                            .id("files-path-news")
                            .absolute()
                            .size_0()
                            .role(Role::Status)
                            .when(!cfg!(target_os = "macos"), |el| el.aria_label(news.clone()))
                            .aria_value(news)
                            .a11y_synthetic_children(|b| {
                                b.parent_node().set_live(accesskit::Live::Polite)
                            }),
                    )
                },
            )
            .into_any_element()
    }

    /// The first step before a folder is chosen, shaped like a row.
    fn choose_folder_row(
        &mut self,
        width: f32,
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let place = browser::row(width, 0, RowKind::Folder);
        let id = "choose-folder";
        let face = button(
            self.tab_navigation,
            cx,
            p,
            id,
            text::BROWSE_FOLDERS,
            ButtonKind::Quiet,
        )
        .relative()
        .flex_none()
        .p_0()
        .min_h_0()
        .w(px(place.face.width))
        .h(px(place.face.height));
        // Children start inside the border that a button reserves for focus.
        let inset = (BUTTON_BORDER, BUTTON_BORDER);
        let secondary = p.theme.files_secondary().rgb;
        self.sidebar_control(face, CHOOSE, live, cx, Self::browse_folders)
            .child(
                within(div(), place.icon, inset).child(lead(Tool::BrowseFolders.icon(), secondary)),
            )
            .child(
                within(div(), place.label, inset)
                    .truncate()
                    .line_height(px(LABEL_LINE))
                    .child(gpui::Text::new_inaccessible(text::BROWSE_FOLDERS.into())),
            )
    }

    /// Build only the rows the list asks for.
    fn tree_rows(
        &self,
        range: Range<usize>,
        drawing: Drawing,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Drawing {
            frame,
            current,
            live,
            p,
            clipboard,
        } = drawing;
        let Some(view) = &self.sidebar.view else {
            return Vec::new();
        };
        let inside = live && view.tree.is_focused(window);
        let browser = self.sessions.browser();
        // The list is already settled and measured for this frame. GPUI also asks
        // for one row before the first frame, only to measure it.
        let list = view
            .placed
            .get()
            .drawn
            .unwrap_or_else(|| frame.list(f32::MAX, browser.count(), window));
        let scrolled = view.scrolled();
        let unsaved = unsaved_rows(&self.sessions);
        let wanted = range.len();
        browser
            .rows(range.clone())
            .zip(range)
            .map(|(row, index)| {
                let top = list.row_top(index, scrolled);
                // GPUI also asks for rows beyond the edges, which nothing may
                // focus or press.
                if !list.touches(top) {
                    return div().h(px(ROW_PITCH)).into_any_element();
                }
                let focused = inside && row.focused;
                let mut look = RowLook::new(&row, frame.width, top, current, p);
                look.unsaved = unsaved
                    .iter()
                    .find(|(entry, _)| *entry == row.target)
                    .map(|(_, label)| *label);
                if !frame.contrast {
                    look = look.faded(list, frame.end);
                }
                let epoch = self.sidebar.epoch();
                let entry = row_options(row.kind, clipboard).then_some(row.target);
                div()
                    .relative()
                    .w_full()
                    .h(px(ROW_PITCH))
                    .when(live, |el| {
                        el.capture_any_mouse_down(cx.listener(move |host, event, window, cx| {
                            if host.context_press(epoch, event, window, cx)
                                && let Some(entry) = entry
                            {
                                host.show_row_options(&entry, Some(event.position), window, cx);
                            }
                        }))
                    })
                    .child(self.tree_row(&row, look, drawing, focused, window, cx))
                    .into_any_element()
            })
            // The empty row that keeps the last one clear of the edge.
            .chain(std::iter::repeat_with(|| {
                div().h(px(ROW_PITCH)).into_any_element()
            }))
            .take(wanted)
            .collect()
    }

    /// Rows with options have a separate button. A row click itself only opens
    /// a file or toggles a folder.
    fn tree_row(
        &self,
        row: &Row<'_>,
        look: RowLook,
        drawing: Drawing,
        focused: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Drawing {
            live, clipboard, p, ..
        } = drawing;
        let folder = row.kind == EntryKind::Folder;
        let has_options = row_options(row.kind, clipboard);
        let RowLook {
            place,
            opacity,
            fill,
            hover,
            pressed,
            options: options_hover,
            edge,
            label,
            label_area,
            note,
            ink,
            icon: icon_ink,
            mark,
            current_label,
            selected,
            unsaved,
            ..
        } = look;
        let origin = (place.face.left, place.face.top);
        let id = row.target.key().id();
        let detail = row_detail(row);
        let description = text::row_description([detail, current_label, unsaved]);
        let weight = if folder {
            FOLDER_WEIGHT
        } else {
            FontWeight::NORMAL
        };
        let hints = self.sidebar.show_hints(live);
        let clipped = hints
            && name_clipped(
                window,
                &label,
                label_area.width,
                pell_design::LABEL_SIZE,
                weight,
            );
        let secondary = p.theme.files_secondary().rgb;
        let reacts = live && (folder || row.kind == EntryKind::File);
        let epoch = self.sidebar.epoch;
        let entry = row.target;

        let disclosure = place.disclosure.map(|area| {
            let arrow = if row.expanded == Some(true) {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            within(div(), area, origin)
                .flex()
                .items_center()
                .child(icon(arrow, IconSize::Medium, mark))
        });
        let name = within(div(), label_area, origin)
            .truncate()
            .line_height(px(LABEL_LINE))
            .text_color(rgb(ink))
            .font_weight(weight)
            .child(gpui::Text::new_inaccessible(label.clone()));
        // The row's description already reads this to a screen reader.
        let note = note.map(|(note, area)| {
            within(div(), area, origin)
                .truncate()
                .line_height(px(NOTE_LINE))
                .text_size(px(search::TEXT_SIZE))
                .text_color(rgb(mark))
                .child(gpui::Text::new_inaccessible(note.into()))
        });
        let target = within(div().id("folder-target"), place.target, origin)
            .rounded(px(ROW_RADIUS))
            .when(hints, |el| {
                el.children(row_hint(&label, detail, clipped).map(|hint| {
                    div()
                        .id(("folder-hint", usize::from(clipped)))
                        .absolute()
                        .inset_0()
                        .tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone())).into())
                }))
            })
            .when_some(
                self.sidebar
                    .view
                    .as_ref()
                    .filter(|_| focused && self.tab_navigation),
                |el, view| {
                    let stroke = p.theme.focus_ring().stroke;
                    el.child(surfaces::menu_focus_cue(&view.tree, ROW_RADIUS, stroke, 0.))
                },
            );
        let target = if reacts {
            let target = target
                .cursor_pointer()
                .active(move |style| style.bg(surfaces::color(pressed)));
            let press = modal::Target::Folder(epoch, entry.key());
            self.guarded_row(target, press, cx, move |host, window, cx| {
                if folder {
                    host.toggle_folder(&entry, window, cx);
                } else {
                    host.activate_file(entry, window, cx);
                }
            })
        } else {
            target
        };
        let options_shown = focused && self.tab_navigation || self.sidebar.shows_options(&entry);
        // The options take its place, and the description still says it.
        let dot = unsaved.map(|_| {
            within(div(), place.unsaved, origin)
                .flex()
                .items_center()
                .when(live && has_options, |el| {
                    el.opacity(if options_shown { 0. } else { 1. })
                        .group_hover(ROW, |style| style.opacity(0.))
                })
                .child(icon(Icon::Dot, IconSize::Medium, mark))
        });
        let options = (live && has_options).then(|| {
            let label = match row.kind {
                EntryKind::Folder => text::FOLDER_OPTIONS,
                EntryKind::Link => text::LINK_OPTIONS,
                _ => text::FILE_OPTIONS,
            };
            let button = within(div().id("folder-options"), place.context, origin)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ROW_RADIUS))
                .cursor_pointer()
                .opacity(if options_shown { 1. } else { 0. })
                .group_hover(ROW, |style| style.opacity(1.))
                .hover(move |style| style.opacity(1.).bg(surfaces::color(options_hover)))
                .when(hints, |el| {
                    el.tooltip(move |_, cx| cx.new(|_| Hint(p, label.into())).into())
                })
                .child(lead(Tool::FolderOptions.icon(), secondary));
            let press = modal::Target::FolderOptions(epoch, entry.key());
            self.guarded_row(button, press, cx, move |host, window, cx| {
                host.show_row_options(&entry, None, window, cx);
            })
        });

        let mut recipe = surfaces::recipe(p, SurfaceRole::FileRow { active: true });
        recipe.fill = fill;
        recipe.border = edge;
        recipe.geometry.radius = ROW_RADIUS;
        let face = within(div().id((ROW, id)), place.face, (0., 0.));
        let face = surfaces::paint(face, recipe)
            .opacity(opacity)
            .text_size(px(pell_design::LABEL_SIZE))
            .when(reacts || (live && has_options), |el| el.group(ROW))
            .when(reacts, |el| {
                el.hover(move |style| style.bg(surfaces::color(hover)))
            })
            .child(target)
            .children(disclosure)
            .child(within(div(), place.icon, origin).child(lead(row.icon(), icon_ink)))
            .child(name)
            .children(note)
            .children(dot)
            .children(options);
        if !live {
            return face;
        }
        let face = face
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_level(usize::from(row.depth) + 1)
            .aria_position_in_set(row.place)
            .aria_size_of_set(row.siblings)
            .when_some(description, |el, description| {
                el.aria_description(description)
            })
            .when_some(row.expanded, |el, expanded| el.aria_expanded(expanded))
            .when_some(selected, |el, selected| el.aria_selected(selected))
            .when(focused, |el| el.aria_active_descendant());
        let face = self.row_action(
            face,
            accesskit::Action::Focus,
            cx,
            move |host, window, cx| {
                host.cancel_listed_focus();
                if host.sessions.browser_mut().focus(&entry)
                    && let Some(tree) = host.tree_focus()
                {
                    // A tree that has focus already does not report it again.
                    if let Some(row) = host.sessions.browser().focused_row() {
                        host.scroll_tree(row);
                    }
                    host.tab_navigation = true;
                    window.focus(&tree, cx);
                    cx.notify();
                }
            },
        );
        let face = face.when(has_options, |face| {
            self.row_action(
                face,
                accesskit::Action::ShowContextMenu,
                cx,
                move |host, window, cx| {
                    host.show_row_options(&entry, None, window, cx);
                },
            )
        });
        if row.kind == EntryKind::File {
            return self.row_action(
                face,
                accesskit::Action::Click,
                cx,
                move |host, window, cx| {
                    host.activate_file(entry, window, cx);
                },
            );
        }
        if !folder {
            return face;
        }
        let disclose = if row.expanded == Some(true) {
            accesskit::Action::Collapse
        } else {
            accesskit::Action::Expand
        };
        let toggle = move |host: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            host.toggle_folder(&entry, window, cx);
        };
        let face = self.row_action(face, accesskit::Action::Click, cx, toggle);
        self.row_action(face, disclose, cx, toggle)
    }

    /// Offer an action to assistive technology while the row's sidebar lasts.
    fn row_action(
        &self,
        row: Stateful<Div>,
        action: accesskit::Action,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let epoch = self.sidebar.epoch;
        let host = cx.weak_entity();
        row.on_a11y_action(action, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| {
                if host.sidebar_current(epoch) {
                    // A late reply must not take the focus from this row.
                    host.cancel_show(window, cx);
                    act(host, window, cx);
                }
            });
        })
    }
}

fn high_contrast(p: Palette) -> bool {
    p.theme.borders == BorderPolicy::HighContrast
}

/// Lies behind the rows. It settles their scroll offset once their viewport is
/// known and before they are placed, and draws the line that more contrast shows
/// under the search while the list is scrolled.
struct Ground<'a> {
    host: Entity<Host>,
    view: &'a View,
    rows: usize,
    /// The row with focus, if this frame has looked for it already.
    focused: Option<Option<usize>>,
    /// The row that an open menu stands beside.
    stand: Option<Stand>,
    epoch: u64,
    frame: Frame,
    p: Palette,
}

impl Ground<'_> {
    fn canvas(self) -> impl IntoElement + use<> {
        let Self {
            host,
            view,
            rows,
            focused,
            stand,
            epoch,
            frame,
            p,
        } = self;
        let handle = view.scroll.0.borrow().base_handle.clone();
        let offset = handle.clone();
        let (placed, tree) = (view.placed.clone(), view.tree.clone());
        let rule = p.theme.border(BorderRole::Divider);
        canvas(
            move |bounds: Bounds<Pixels>, window, cx| {
                let list = frame.list(bounds.size.height.into(), rows, window);
                let at = -f32::from(handle.offset().y);
                let mut next = placed.get();
                let settled = next.place(list, at, || {
                    let row = || host.read(cx).sessions.browser().focused_row();
                    tree.is_focused(window)
                        .then(|| focused.unwrap_or_else(row))
                        .flatten()
                });
                placed.set(next);
                if settled != at {
                    handle.set_offset(point(px(0.), px(-settled)));
                }
                // The menu was placed before this was known. End it once this
                // frame is drawn.
                if let Some(stand) = stand.filter(|stand| stand.moved(list, settled)) {
                    window.defer(cx, move |window, cx| {
                        host.update(cx, |host, cx| {
                            host.leave_row_options(stand, epoch, window, cx)
                        });
                    });
                }
            },
            move |bounds, (), window, _| {
                if let Some(rule) = rule.filter(|_| frame.contrast && offset.offset().y < px(0.)) {
                    let line = Bounds::new(
                        bounds.origin + point(px(0.), px(SCROLL_RULE_TOP)),
                        size(bounds.size.width, px(SCROLL_RULE)),
                    );
                    window.paint_quad(fill(line, surfaces::color(rule.color)));
                }
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::panel::{contrast_ratio, test_palettes};
    use pell_views::{
        operations::OpenResult,
        presentation::{Presenter, files::Files},
        window::Screen,
    };
    use std::{fs, path::PathBuf};

    fn list(viewport: f32, rows: usize) -> List {
        List {
            viewport,
            start: 0.,
            pitch: ROW_PITCH,
            face: ROW_HEIGHT,
            bottom: PANEL_PADDING,
            rows,
        }
    }

    fn placed(list: List) -> Placed {
        Placed {
            drawn: Some(list),
            settled: Some(list),
            reveal: None,
        }
    }

    #[test]
    fn a_list_moves_for_a_request_or_new_measures_and_never_by_itself() {
        let long = list(300., 40);
        let end = long.end();
        // Drawing again, wherever it was left and whatever rows came or went.
        // Nothing asks for the focused row either.
        for at in [0., 13.5, end] {
            for rows in [38, 40, 41] {
                let motion = placed(long).motion(list(300., rows), at, || panic!("looked up"));
                assert_eq!(motion, Motion::default());
            }
        }
        // A shorter viewport holds a list that stood at its end there.
        let at_end = |viewport, at| {
            let motion = placed(long).motion(list(viewport, 40), at, || None);
            motion.at_end
        };
        assert!(at_end(200., end) && at_end(200., end - 0.6));
        assert!(!at_end(200., end - 10.) && !at_end(320., end));
        // One that did not scroll starts at the top, not at its end.
        let short = placed(list(300., 4)).motion(list(100., 4), 0., || None);
        assert!(!short.at_end);
        // The focused row stays in view through any change of its measures.
        let scaled = List {
            pitch: 28.8,
            ..long
        };
        let ruled = List { start: 4., ..long };
        for (list, pitch) in [
            (list(200., 40), None),
            (list(320., 40), None),
            (scaled, Some(ROW_PITCH)),
            (ruled, None),
        ] {
            let motion = placed(long).motion(list, 0., || Some(3));
            assert_eq!((motion.keep, motion.pitch), (Some(3), pitch));
        }
        // The first frame has nothing to compare with, but can bring a row.
        let first = Placed {
            reveal: Some(7),
            ..Placed::default()
        };
        let motion = first.motion(long, 0., || panic!("looked up"));
        let only = Motion {
            reveal: Some(7),
            ..Motion::default()
        };
        assert_eq!(motion, only);
    }

    #[test]
    fn a_request_waits_for_a_list_with_room_and_is_used_once() {
        let long = list(300., 40);
        let mut state = Placed {
            reveal: Some(30),
            ..placed(long)
        };
        for none in [0., -5.] {
            assert_eq!(state.place(list(none, 40), 60., || None), 60.);
            assert_eq!(state.reveal, Some(30));
        }
        // It is still the list from before that the offset belongs to.
        assert_eq!(state.settled, Some(long));
        assert_eq!(state.drawn, Some(list(-5., 40)));
        let shown = state.place(long, 60., || None);
        assert_eq!(shown, long.reveal(30, 60.));
        assert_eq!(state.reveal, None);
        assert_eq!(state.place(long, 60., || None), 60.);
    }

    #[test]
    fn a_folder_menu_stands_only_while_its_row_and_viewport_do() {
        let long = list(300., 40);
        // Opening it brings the row into view, which is where it stands.
        let mut state = Placed {
            reveal: Some(20),
            ..placed(long)
        };
        let stand = Stand::new(long, 20, long.reveal(20, 0.));
        let at = state.place(long, 0., || None);
        assert!(!stand.moved(long, at));
        assert!(!stand.moved(list(300., 60), at), "rows arrived below");
        // A warning in the sheet leaves less height without a resize.
        let shorter = list(240., 40);
        let at = state.place(shorter, at, || None);
        assert!(stand.moved(shorter, at));
        // Its row moves with a scroll, or when too few rows are left below it.
        let at = long.reveal(20, 0.);
        assert!(stand.moved(long, at + ROW_PITCH));
        assert!(stand.moved(list(300., 21), at));
    }

    #[test]
    fn the_scroll_thumb_clears_the_corner_of_the_panel() {
        let side = PANEL_PADDING - f32::from(viewport::SCROLL_THUMB_WIDTH);
        assert!(thumb_end(ListEnd::Panel) > browser::corner_rise(side));
        assert_eq!(thumb_end(ListEnd::Messages), 0.);
    }

    #[test]
    fn an_empty_tree_says_why_and_never_calls_a_failure_empty() {
        use FolderState::{Failed, Loading, Ready, Unlisted};
        let say = |state| empty_message(state, false, false, false);
        assert_eq!(say(None), None);
        assert_eq!(say(Some(Ready)), Some(text::EMPTY_FOLDER));
        for state in [Unlisted, Loading] {
            assert_eq!(say(Some(state)), Some(text::LOADING_FOLDER));
        }
        for error in [
            BrowseError::Missing,
            BrowseError::Denied,
            BrowseError::Offline,
            BrowseError::Replaced,
            BrowseError::NotFolder,
            BrowseError::Unsupported,
            BrowseError::Failed,
        ] {
            let message = browse_error(error);
            for filtering in [false, true] {
                let shown = empty_message(Some(Failed(error)), false, filtering, filtering);
                assert_eq!(shown, Some(message));
            }
            assert!(![text::EMPTY_FOLDER, text::NO_MATCHES].contains(&message));
        }
        // Matches that are still on their way are not missing.
        assert_eq!(empty_message(Some(Ready), false, true, true), None);
        let none = empty_message(Some(Ready), false, true, false);
        assert_eq!(none, Some(text::NO_MATCHES));
        // The first folder is opening.
        let opening = empty_message(None, true, false, false);
        assert_eq!(opening, Some(text::LOADING_FOLDER));
    }

    /// A folder on disk, removed at the end of a test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, files: &[&str]) -> Self {
            let temporary = std::env::temp_dir()
                .canonicalize()
                .expect("temporary folder");
            let root = temporary.join(format!("pell-tree-{name}-{}", std::process::id()));
            for file in files {
                let path = root.join(file);
                fs::create_dir_all(path.parent().expect("parent")).expect("folder");
                fs::write(path, "").expect("file");
            }
            Self(root)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn finish(browser: &mut Browser) {
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
    }

    fn browse(root: &Path) -> Browser {
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.to_owned())));
        finish(&mut browser);
        browser
    }

    fn labels(browser: &Browser) -> Vec<String> {
        let rows = browser.rows(0..browser.count());
        rows.map(|row| row.label.to_owned()).collect()
    }

    #[test]
    fn path_options_require_an_eligible_row_and_an_available_action() {
        assert!(row_options(EntryKind::Folder, false));
        assert!(row_options(EntryKind::File, true));
        assert!(row_options(EntryKind::Link, true));
        assert!(!row_options(EntryKind::Unavailable, true));
        assert_eq!(
            row_options(EntryKind::File, false),
            cfg!(any(target_os = "macos", windows))
        );
        assert_eq!(
            row_options(EntryKind::Link, false),
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn context_keys_require_the_exact_modifiers() {
        let key = |key| KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).expect("key"),
            is_held: false,
            prefer_character_input: false,
        };
        assert!(context_key(&key("shift-f10")));
        for other in ["f10", "alt-shift-f10", "ctrl-shift-f10", "shift-menu"] {
            assert!(!context_key(&key(other)));
        }
        assert_eq!(
            context_key(&key("menu")),
            cfg!(any(target_os = "windows", target_os = "linux"))
        );
    }

    #[test]
    fn pressing_a_file_revokes_a_slow_click_before_key_release() {
        let folder = Folder::new("held-key", &["note.txt"]);
        let browser = browse(&folder.0);
        let entry = browser.row(0).expect("note").target;
        for enter in [true, false] {
            let mut sidebar = crate::sidebar::Sidebar::default();
            let epoch = sidebar.epoch;
            sidebar.listed = Some(crate::sidebar::ListedFocus {
                generation: 1,
                row: Some((epoch, entry)),
            });
            sidebar.press_file(entry, enter);
            let late = sidebar.listed.expect("old delivery still guarded");
            assert_eq!(late.generation, 1);
            assert!(late.row.is_none());
            assert_eq!(sidebar.file_key.take(), Some((epoch, entry, enter)));
            assert!(sidebar.file_key.is_none());
        }
    }

    #[test]
    fn a_click_during_a_file_key_press_cannot_send_repeats_to_the_editor() {
        let folder = Folder::new("key-then-click", &["first.txt", "other.txt"]);
        let browser = browse(&folder.0);
        let entry = browser.row(0).expect("first").target;
        for key in ["enter", "space"] {
            let mut sidebar = crate::sidebar::Sidebar::default();
            sidebar.press_file(entry, key == "enter");
            assert!(!sidebar.accepts_file_activation());
            assert!(sidebar.file_key.is_none());
            // A second click or accessibility action still cannot open a
            // file even though the first cancelled the row's activation.
            assert!(sidebar.holds_file_key(key));
            assert!(!sidebar.accepts_file_activation());
            assert_eq!(sidebar.release_file_key(key), None);
            assert!(sidebar.accepts_file_activation());
            assert!(!sidebar.holds_file_key(key));
        }
    }

    #[test]
    fn release_opens_once_and_leaves_clicks_available_in_every_sidebar_mode() {
        use crate::sidebar::{Mode, Sidebar};
        let folder = Folder::new("release", &["note.txt"]);
        let entry = browse(&folder.0).row(0).expect("note").target;
        for mode in [Mode::Dock, Mode::Sheet, Mode::Full] {
            let mut sidebar = Sidebar::default();
            sidebar.settle(mode != Mode::Sheet, false);
            sidebar.show();
            if mode == Mode::Full {
                sidebar.toggle_full();
            }
            assert_eq!(sidebar.mode(), mode);
            for key in ["enter", "space"] {
                sidebar.press_file(entry, key == "enter");
                let epoch = sidebar.epoch;
                assert_eq!(sidebar.release_file_key(key), Some((epoch, entry)));
                assert!(sidebar.accepts_file_activation());
                assert_eq!(sidebar.release_file_key(key), None);
                // The next accessibility click uses this same guard.
                assert!(sidebar.accepts_file_activation());
            }
        }
    }

    #[test]
    fn grouping_reveals_the_moved_keyboard_row_without_reselecting_it() {
        let folder = Folder::new("grouping", &["a.txt", "y/item", "z/item"]);
        let mut browser = browse(&folder.0);
        let file = browser.row(0).expect("a.txt").target;
        assert!(browser.focus(&file));
        let before = browser.focused_row();
        assert_eq!(before, Some(0));
        browser.set_folders_first(true);
        assert_eq!(moved_row(&mut browser, before), Some(2));
        assert_eq!(browser.row(2).expect("same file").target, file);
        let grouped = browser.focused_row();
        assert_eq!(moved_row(&mut browser, grouped), None);
        browser.set_folders_first(false);
        assert_eq!(moved_row(&mut browser, grouped), Some(0));
        assert_eq!(browser.selected_row(), None);
    }

    #[test]
    fn tree_keys_walk_a_real_folder_in_name_order() {
        let folder = Folder::new("keys", &["Transport/Route.json", "Trail.js", "a.md"]);
        let mut browser = browse(&folder.0);
        let closed = labels(&browser);
        let row = closed
            .iter()
            .position(|label| label == "Transport")
            .expect("folder row");
        assert_eq!(closed.len(), 3);

        browser.move_focus(tree_move("home").expect("home"));
        for _ in 0..row {
            browser.move_focus(tree_move("down").expect("down"));
        }
        assert_eq!(browser.focused_row(), Some(row));
        // Right opens the folder, then steps into it. Left reverses both.
        browser.move_focus(tree_move("right").expect("right"));
        finish(&mut browser);
        assert_eq!(browser.count(), 4);
        browser.move_focus(tree_move("right").expect("right"));
        let child = browser.row(row + 1).expect("child");
        assert!(child.focused);
        assert_eq!((child.label, child.depth), ("Route.json", 1));
        assert_eq!(child.icon(), Icon::Data);
        let parent = browser.row(row).expect("open folder");
        assert_eq!(parent.icon(), Icon::FolderOpen);
        for _ in 0..2 {
            browser.move_focus(tree_move("left").expect("left"));
        }
        assert_eq!(labels(&browser), closed);
        for key in ["enter", "space", "tab", "a", "pagedown"] {
            assert_eq!(tree_move(key), None);
        }
    }

    #[test]
    fn entering_a_fresh_tree_lands_on_its_first_row() {
        let folder = Folder::new("entry", &["b.md", "a.md", "c.md"]);
        let mut browser = browse(&folder.0);
        assert_eq!(browser.focused_row(), None);
        assert_eq!(entry_row(&mut browser), Some(0));
        let first = browser.row(0).expect("first row");
        assert!(first.focused);
        assert_eq!(first.label, "a.md");
        // Coming back keeps the row, wherever it is.
        browser.move_focus(Move::Last);
        assert_eq!(entry_row(&mut browser), Some(2));
        // A filter that hides it starts again at the first match.
        browser.set_filter("b.");
        finish(&mut browser);
        assert_eq!(browser.focused_row(), None);
        assert_eq!(entry_row(&mut browser), Some(0));
        assert_eq!(browser.row(0).expect("match").label, "b.md");

        // Nothing to land on, so the ring goes around the tree.
        browser.set_filter("nothing like this");
        finish(&mut browser);
        assert_eq!(entry_row(&mut browser), None);
    }

    #[test]
    fn clearing_the_search_keeps_a_focused_match_in_view() {
        let names: Vec<String> = (0..40).map(|n| format!("{n:02}.md")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let folder = Folder::new("clear", &names);
        for (in_tree, shown) in [(true, 39), (false, 0)] {
            let mut browser = browse(&folder.0);
            assert_eq!(apply_filter(&mut browser, "39", false), Some(0));
            finish(&mut browser);
            assert_eq!(browser.count(), 1);
            // Down enters the tree at the only match.
            assert_eq!(browser.move_focus(Move::First), Some(0));

            assert_eq!(apply_filter(&mut browser, "", in_tree), Some(shown));
            let row = browser.row(39).expect("last entry");
            assert!(row.focused);
            assert_eq!(row.label, "39.md");
            // The same text again must not undo a manual scroll.
            assert_eq!(apply_filter(&mut browser, "", in_tree), None);
        }
    }

    #[test]
    fn clearing_the_search_shows_the_closed_folder_around_a_focused_match() {
        let folder = Folder::new("around", &["a.md", "b.md", "outer/inner/deep.md", "z.md"]);
        let mut browser = browse(&folder.0);
        let at = |browser: &Browser, label: &str| {
            let row = labels(browser).iter().position(|shown| shown == label);
            row.expect("listed row")
        };
        for label in ["outer", "inner"] {
            let row = at(&browser, label);
            let entry = browser.row(row).expect("folder").target;
            assert!(browser.toggle(&entry));
            finish(&mut browser);
        }
        let outer = at(&browser, "outer");
        let entry = browser.row(outer).expect("outer folder").target;
        assert!(browser.toggle(&entry));
        let closed = labels(&browser);
        assert!(!closed.iter().any(|label| label == "deep.md"));

        apply_filter(&mut browser, "deep", false);
        finish(&mut browser);
        assert_eq!(browser.move_focus(Move::Last), Some(2));
        assert_eq!(browser.row(2).expect("match").label, "deep.md");

        assert_eq!(apply_filter(&mut browser, "", true), Some(outer));
        assert_eq!(labels(&browser), closed);
        assert!(browser.row(outer).expect("outer folder").focused);
    }

    #[test]
    fn a_tree_focused_while_loading_waits_for_the_final_order() {
        let names: Vec<String> = (0..300).map(|n| format!("{n:03}.md")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let folder = Folder::new("loading", &names);
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(folder.0.clone())));
        assert_eq!(entry_row(&mut browser), None);
        // The first batch arrives in the order the system lists it.
        while browser.count() == 0 {
            let work = browser.next_work().expect("listing");
            browser.deliver(work.run());
        }
        assert_eq!(browser.state(), Some(FolderState::Loading));
        assert_eq!(entry_row(&mut browser), None);
        finish(&mut browser);
        assert_eq!(entry_row(&mut browser), Some(0));
        assert_eq!(browser.row(0).expect("first row").label, "000.md");
    }

    #[test]
    fn a_listing_error_follows_the_folder_and_ignores_the_picker() {
        let folder = Folder::new("refresh", &["a.md"]);
        let away = Folder(folder.0.with_extension("away"));
        let mut browser = browse(&folder.0);
        assert_eq!(listing_error(&browser), None);

        fs::rename(&folder.0, &away.0).expect("move away");
        browser.refresh();
        finish(&mut browser);
        assert_eq!(listing_error(&browser), Some(BrowseError::Missing));
        assert_eq!(labels(&browser), ["a.md"], "the earlier rows stay");
        // Opening and cancelling the picker says nothing about this folder.
        let picker = browser.begin_choice();
        assert_eq!(listing_error(&browser), Some(BrowseError::Missing));
        assert!(!browser.finish_choice(picker, None));
        assert_eq!(listing_error(&browser), Some(BrowseError::Missing));
        // Nor does a choice that fails.
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(folder.0.join("nowhere"))));
        finish(&mut browser);
        assert!(browser.choice_error().is_some());
        assert_eq!(listing_error(&browser), Some(BrowseError::Missing));

        fs::rename(&away.0, &folder.0).expect("move back");
        browser.refresh();
        finish(&mut browser);
        assert_eq!(listing_error(&browser), None);
        assert!(browser.choice_error().is_some(), "that choice still failed");
    }

    #[test]
    fn a_folder_menu_ends_when_a_late_reply_removes_its_folder() {
        let folder = Folder::new("menu", &["first/a.md", "second/b.md"]);
        let mut browser = browse(&folder.0);
        let entry = browser.row(0).expect("folder").target;
        assert!(browser.focus(&entry));
        let menu = Kind::Row {
            target: browser
                .path_target(Destination::Entry(entry))
                .expect("folder path target"),
            kind: EntryKind::Folder,
            name: "first".into(),
        };
        assert!(!menu.is_gone(&browser));
        // Listing the same entries again keeps it.
        browser.refresh();
        finish(&mut browser);
        assert!(!menu.is_gone(&browser));

        // An entry above it moves its row, though it is the same folder.
        assert_eq!(menu.menu_row(&browser), Some(0));
        fs::create_dir(folder.0.join("a new one")).expect("folder");
        browser.refresh();
        finish(&mut browser);
        assert!(!menu.is_gone(&browser));
        assert_eq!(menu.menu_row(&browser), Some(1));

        fs::remove_dir_all(folder.0.join("first")).expect("remove");
        browser.refresh();
        assert!(!menu.is_gone(&browser), "nothing has arrived yet");
        finish(&mut browser);
        assert!(menu.is_gone(&browser));
        assert_eq!(menu.menu_row(&browser), None);
        assert!(!Kind::sort(crate::sidebar::Mode::Dock, &browser, false).is_gone(&browser));
    }

    #[test]
    fn a_folder_that_vanished_keeps_its_row_and_explains_itself() {
        let folder = Folder::new("gone", &["Reading/Alps.md"]);
        let mut browser = browse(&folder.0);
        let entry = browser.row(0).expect("folder").target;
        assert_eq!(row_detail(&browser.row(0).expect("folder")), None);
        fs::remove_dir_all(folder.0.join("Reading")).expect("remove");
        assert!(browser.toggle(&entry));
        finish(&mut browser);
        let row = browser.row(0).expect("failed folder");
        assert!(matches!(row.state, Some(FolderState::Failed(_))));
        assert!(row_detail(&row).is_some());
        assert_eq!(folder_note(&row), row_detail(&row));
        assert_ne!(folder_note(&row), Some(text::EMPTY_FOLDER));
        // Closed again, only the icon and description report it.
        assert!(browser.toggle(&entry));
        let row = browser.row(0).expect("closed folder");
        assert_eq!(folder_note(&row), None);
    }

    #[test]
    fn an_open_empty_folder_says_so_until_it_has_an_entry() {
        let folder = Folder::new("empty", &["a.md"]);
        let inner = folder.0.join("Inbox");
        fs::create_dir(&inner).expect("empty folder");
        let mut browser = browse(&folder.0);
        let inbox = labels(&browser)
            .iter()
            .position(|label| label == "Inbox")
            .expect("folder row");
        let notes = |browser: &Browser| {
            let row = browser.row(inbox).expect("folder");
            (folder_note(&row), row_detail(&row))
        };
        let rows = browser.count();
        assert_eq!(notes(&browser), (None, None));
        let entry = browser.row(inbox).expect("folder").target;
        assert!(browser.toggle(&entry));
        assert_ne!(notes(&browser).0, Some(text::EMPTY_FOLDER), "still reading");
        finish(&mut browser);
        let empty = Some(text::EMPTY_FOLDER);
        assert_eq!(notes(&browser), (empty, empty));
        // The note is not an entry, so keys and scrolling count the same rows.
        assert_eq!(browser.count(), rows);

        fs::write(inner.join("b.md"), "").expect("file");
        browser.refresh();
        finish(&mut browser);
        assert_eq!(notes(&browser), (None, None));
        assert_eq!(browser.count(), rows + 1);
    }

    fn target(browser: &Browser, label: &str) -> Entry {
        let mut rows = browser.rows(0..browser.count());
        let row = rows.find(|row| row.label == label);
        row.expect("listed row").target
    }

    fn toggle(browser: &mut Browser, label: &str) {
        let entry = target(browser, label);
        assert!(browser.toggle(&entry));
        finish(browser);
    }

    fn filter(browser: &mut Browser, text: &str) {
        browser.set_filter(text);
        finish(browser);
    }

    /// The names of the rows that are drawn as current. There is one for a row
    /// that was found, and otherwise none.
    fn marked(browser: &Browser, current: Option<Entry>) -> Option<String> {
        let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
        let mut labels = Vec::new();
        for row in browser.rows(0..browser.count()) {
            let look = RowLook::new(&row, 240., 0., current, p);
            let filled = look.fill.alpha == 1.;
            // Only a file is selected, and only the one that is marked.
            let file = row.kind == EntryKind::File;
            assert_eq!(look.selected, file.then_some(filled), "{}", row.label);
            let detail = row_detail(&row);
            let description = text::row_description([detail, look.current_label, None]);
            if filled {
                let expected = if file {
                    "Current file"
                } else {
                    "Contains the current file"
                };
                assert_eq!(description.as_deref(), Some(expected), "{}", row.label);
                labels.push(row.label.to_owned());
            } else {
                assert_eq!(description.as_deref(), detail, "{}", row.label);
            }
        }
        assert_eq!(labels.len(), usize::from(current.is_some()), "{labels:?}");
        labels.pop()
    }

    fn marked_for(browser: &Browser, path: &Path) -> Option<String> {
        marked(browser, row_showing(browser, path))
    }

    #[test]
    fn the_closest_closed_folder_stands_in_for_a_hidden_file() {
        let folder = Folder::new("current", &["other.md", "outer/inner/deep.md"]);
        let mut browser = browse(&folder.0);
        let path = folder.0.join("outer/inner/deep.md");
        let shown = |browser: &Browser| marked_for(browser, &path);

        // Finding it opens, reads and focuses nothing.
        let before = labels(&browser);
        assert_eq!(shown(&browser).as_deref(), Some("outer"));
        assert!(browser.next_work().is_none());
        assert_eq!(labels(&browser), before);
        assert_eq!(
            (browser.focused_row(), browser.selected_row()),
            (None, None)
        );

        toggle(&mut browser, "outer");
        assert_eq!(shown(&browser).as_deref(), Some("inner"));
        toggle(&mut browser, "inner");
        assert_eq!(shown(&browser).as_deref(), Some("deep.md"));
        // Closing passes it back up, also past a folder that stays open inside.
        toggle(&mut browser, "outer");
        assert_eq!(shown(&browser).as_deref(), Some("outer"));
        toggle(&mut browser, "outer");
        assert_eq!(shown(&browser).as_deref(), Some("deep.md"));
        toggle(&mut browser, "inner");
        assert_eq!(shown(&browser).as_deref(), Some("inner"));
    }

    #[test]
    fn a_filter_marks_the_file_only_while_it_matches() {
        let folder = Folder::new("current-filter", &["other.md", "outer/deep.md"]);
        let mut browser = browse(&folder.0);
        let path = folder.0.join("outer/deep.md");
        toggle(&mut browser, "outer");
        // The filter shows a match inside a closed folder.
        toggle(&mut browser, "outer");
        filter(&mut browser, "deep");
        assert_eq!(marked_for(&browser, &path).as_deref(), Some("deep.md"));
        filter(&mut browser, "other");
        assert_eq!(labels(&browser), ["other.md"]);
        assert_eq!(marked_for(&browser, &path), None);
        // The folder around it matches, but it is open and the file is left out.
        filter(&mut browser, "outer");
        assert!(labels(&browser).iter().any(|label| label == "outer"));
        assert_eq!(marked_for(&browser, &path), None);
        filter(&mut browser, "");
        assert_eq!(marked_for(&browser, &path).as_deref(), Some("outer"));
    }

    #[test]
    fn a_file_outside_the_folder_or_missing_from_it_marks_nothing() {
        let folder = Folder::new("current-none", &["other.md", "outer/deep.md"]);
        let mut browser = browse(&folder.0);
        for path in [
            folder.0.with_extension("away").join("other.md"),
            folder.0.join("gone.md"),
            // A document is never a folder.
            folder.0.join("outer"),
            folder.0.clone(),
        ] {
            assert_eq!(marked_for(&browser, &path), None, "{path:?}");
            assert_eq!(marked_for(&Browser::default(), &path), None);
        }
        // Browsing further in leaves the files beside that folder outside.
        let (other, deep) = (folder.0.join("other.md"), folder.0.join("outer/deep.md"));
        assert_eq!(marked_for(&browser, &other).as_deref(), Some("other.md"));
        let outer = target(&browser, "outer");
        assert!(browser.enter(&outer));
        finish(&mut browser);
        assert_eq!(marked_for(&browser, &other), None);
        assert_eq!(marked_for(&browser, &deep).as_deref(), Some("deep.md"));
        assert!(browser.back());
        finish(&mut browser);
        assert_eq!(marked_for(&browser, &other).as_deref(), Some("other.md"));
        assert_eq!(marked_for(&browser, &deep).as_deref(), Some("outer"));
    }

    #[test]
    fn refresh_keeps_filtered_rows_and_collapse_reveals_the_current_folder() {
        let folder = Folder::new("menu-actions", &["outer/inner/deep.md", "other.md"]);
        let path = folder.0.join("outer/inner/deep.md");
        let mut browser = browse(&folder.0);
        toggle(&mut browser, "outer");
        toggle(&mut browser, "inner");
        let deep = target(&browser, "deep.md");
        assert!(browser.focus(&deep));
        filter(&mut browser, "deep");
        let before = labels(&browser);
        let focused = browser.focused_row();
        browser.refresh();
        let stale = browser.next_work().expect("listing");
        for _ in 0..3 {
            browser.refresh();
            assert_eq!(labels(&browser), before);
        }
        browser.deliver(stale.run());
        finish(&mut browser);
        assert_eq!(browser.filter(), "deep");
        assert_eq!(labels(&browser), before);
        assert_eq!(browser.focused_row(), focused);
        assert_eq!(row_showing(&browser, &path), Some(deep));
        assert!(browser.collapse_all());
        assert_eq!(labels(&browser), before);
        assert_eq!(browser.focused_row(), focused);
        filter(&mut browser, "");
        let row = browser
            .row(browser.focused_row().expect("focus"))
            .expect("listed");
        assert_eq!(row.label, "outer");
        assert_eq!(marked_for(&browser, &path).as_deref(), Some("outer"));
        toggle(&mut browser, "outer");
        toggle(&mut browser, "inner");
        assert!(browser.focus(&deep));
        assert!(browser.collapse_all());
        assert_eq!(
            browser
                .row(browser.focused_row().expect("focus"))
                .expect("listed")
                .label,
            "outer"
        );
    }

    #[test]
    fn a_refresh_or_another_order_keeps_the_mark_on_the_same_file() {
        let folder = Folder::new("current-refresh", &["m.md", "z/item.md"]);
        let mut browser = browse(&folder.0);
        let path = folder.0.join("m.md");
        let place = |browser: &Browser| {
            let label = marked_for(browser, &path)?;
            labels(browser).iter().position(|shown| *shown == label)
        };
        assert_eq!(place(&browser), Some(0));
        for name in ["a.md", "b.md"] {
            fs::write(folder.0.join(name), "").expect("file");
        }
        browser.refresh();
        assert_eq!(place(&browser), Some(0), "the earlier rows stay");
        finish(&mut browser);
        assert_eq!(place(&browser), Some(2));
        browser.set_folders_first(true);
        assert_eq!(place(&browser), Some(3));
        fs::remove_file(&path).expect("remove");
        browser.refresh();
        finish(&mut browser);
        assert_eq!(place(&browser), None);
    }

    #[test]
    fn the_mark_follows_the_document_in_front() {
        let folder = Folder::new("current-tabs", &["a.md", "b.md", "outer/c.md"]);
        // A new document has no path yet.
        let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let untitled = w.active_id().expect("untitled");
        let shown = |w: &WindowSessions| marked(w.browser(), current_row(w));
        let picker = w.browser_mut().begin_choice();
        let picked = Some(folder.0.clone());
        assert!(w.browser_mut().finish_choice(picker, picked));
        finish(w.browser_mut());
        assert_eq!(shown(&w), None);

        toggle(w.browser_mut(), "outer");
        let mut opened = Vec::new();
        for name in ["a.md", "b.md", "c.md"] {
            let entry = target(w.browser(), name);
            let work = w.start_listed_open(&entry, true).expect("open");
            let OpenResult::Opened(file, true) = w.finish_open(work.execute(Files::native(&[])))
            else {
                panic!("an ordinary open that takes focus")
            };
            w.add(file.into());
            finish(w.browser_mut());
            assert_eq!(shown(&w).as_deref(), Some(name));
            opened.push(w.active_id().expect("the file"));
        }
        toggle(w.browser_mut(), "outer");
        assert_eq!(shown(&w).as_deref(), Some("outer"));
        for (id, name) in [
            (opened[0], Some("a.md")),
            (opened[1], Some("b.md")),
            (untitled, None),
            (opened[2], Some("outer")),
        ] {
            assert!(w.activate(id));
            assert_eq!(shown(&w).as_deref(), name);
        }
        let mut empty = WindowSessions::empty();
        *empty.browser_mut() = browse(&folder.0);
        assert_eq!(shown(&empty), None);
        // The documents hold their files open.
        drop(w);
    }

    #[test]
    fn unsaved_edits_mark_the_listed_file_and_nothing_that_stands_in_for_it() {
        let folder = Folder::new("unsaved", &["a.md", "outer/c.md"]);
        let mut w = WindowSessions::empty();
        *w.browser_mut() = browse(&folder.0);
        toggle(w.browser_mut(), "outer");
        for name in ["a.md", "c.md"] {
            let entry = target(w.browser(), name);
            let work = w.start_listed_open(&entry, true).expect("open");
            let OpenResult::Opened(file, true) = w.finish_open(work.execute(Files::native(&[])))
            else {
                panic!("an ordinary open that takes focus")
            };
            w.add(file.into());
        }
        assert!(unsaved_rows(&w).is_empty());

        // Edit the document that opened last.
        let Some(Screen::Example(presenter)) = w.active_mut() else {
            panic!("an editable note")
        };
        let input = presenter.source_input().expect("input");
        presenter
            .insert_source(&input, None, "Tide")
            .expect("typed");
        let edited = (target(w.browser(), "c.md"), text::UNSAVED_EDITS);
        assert_eq!(unsaved_rows(&w), [edited]);
        // It stays marked behind another tab, but not through a closed folder.
        let first = w.at(0).expect("a.md").0;
        assert!(w.activate(first));
        assert_eq!(unsaved_rows(&w), [edited]);
        toggle(w.browser_mut(), "outer");
        assert!(unsaved_rows(&w).is_empty());

        assert_eq!(
            text::row_description([None, Some(text::CURRENT_FILE), Some(edited.1)]).as_deref(),
            Some("Current file. Unsaved edits")
        );
        assert_eq!(text::row_description([None; 3]), None);
        // The documents hold their files open.
        drop(w);
    }

    #[test]
    fn current_rows_speak_the_problem_first_and_keep_the_problem_hint() {
        let folder = Folder::new("current-problem", &["a.md", "outer/deep.md"]);
        let mut browser = browse(&folder.0);
        let path = folder.0.join("outer/deep.md");
        fs::remove_dir_all(folder.0.join("outer")).expect("remove");
        toggle(&mut browser, "outer");
        toggle(&mut browser, "outer");

        let current = row_showing(&browser, &path).expect("closed folder");
        let closed = browser
            .rows(0..browser.count())
            .find(|row| row.target == current)
            .expect("listed folder");
        assert_eq!(closed.expanded, Some(false));
        let Some(FolderState::Failed(error)) = closed.state else {
            panic!("reading the removed folder should fail")
        };

        // Simulate the current file here because active_state returns Missing
        // for unavailable entries.
        let mut file = browser.row(0).expect("file");
        file.kind = EntryKind::Unavailable;
        let p = Palette::for_scheme(pell_design::appearance::ColorScheme::Light);
        for (row, problem, label) in [
            (file, "Unavailable item", "Current file"),
            (closed, browse_error(error), "Contains the current file"),
        ] {
            let look = RowLook::new(&row, 240., 0., Some(row.target), p);
            let detail = row_detail(&row);
            assert_eq!(detail, Some(problem));
            assert_eq!(
                text::row_description([detail, look.current_label, None]),
                Some(format!("{problem}. {label}"))
            );
            assert_eq!(
                row_hint(&look.label, detail, true),
                Some(format!("{}\n{problem}", row.label).into())
            );
            assert_eq!(row_hint(&look.label, detail, false).as_deref(), detail);
            assert_eq!(look.note, None);
            assert_eq!(look.selected, None);
        }
    }

    #[test]
    fn a_files_name_hint_retires_when_the_name_fits() {
        let label: SharedString = "Survey notes.txt".into();
        assert_eq!(row_hint(&label, None, true), Some(label.clone()));
        assert_eq!(row_hint(&label, None, false), None);
    }

    #[test]
    fn pointer_options_use_the_press_and_other_requests_use_the_revealed_row() {
        let list = List {
            viewport: 150.,
            start: 0.,
            pitch: ROW_PITCH,
            face: ROW_HEIGHT,
            bottom: PANEL_PADDING,
            rows: 20,
        };
        let area = Area {
            left: 10.,
            top: 120.,
            width: 210.,
            height: list.viewport,
        };
        let button = browser::row(area.width, 2, RowKind::File).context;
        let row = 10;
        let stand = Stand::new(list, row, list.reveal(row, 0.));
        let row_anchor = stand.options_anchor(area, button, None);
        assert_eq!(row_anchor.left, area.left + button.left);
        assert_eq!(row_anchor.top, area.top + stand.top + button.top);
        assert_eq!(
            (row_anchor.width, row_anchor.height),
            (button.width, button.height)
        );

        let pointer = point(px(95.), px(210.));
        let anchor = stand.options_anchor(area, button, Some(pointer));
        assert_eq!(
            (anchor.left, anchor.top, anchor.width, anchor.height),
            (95., 210., 0., 0.)
        );
        assert_ne!(anchor, row_anchor);
    }

    #[test]
    fn the_current_look_reads_in_every_theme_and_ignores_the_pointer() {
        let folder = Folder::new("current-look", &["a.md", "outer/deep.md"]);
        let browser = browse(&folder.0);
        let file = target(&browser, "a.md");
        let closed = target(&browser, "outer");
        let row = |entry: Entry| {
            let mut rows = browser.rows(0..browser.count());
            rows.find(|row| row.target == entry).expect("row")
        };
        let mut accents = std::collections::HashSet::new();
        for p in test_palettes() {
            let background = p.current_row();
            accents.insert(background);
            let look = |row: &Row<'_>, current| RowLook::new(row, 240., 0., current, p);
            let quiet = p.theme.control(ButtonKind::Quiet);
            let secondary = p.theme.files_secondary().rgb;
            for entry in [file, closed] {
                let (plain, current) = (look(&row(entry), None), look(&row(entry), Some(entry)));
                // At rest and hovered. A press and the options add nothing.
                for fill in [current.fill, current.hover] {
                    assert_eq!((fill.rgb, fill.alpha), (background, 1.));
                }
                assert_eq!((current.pressed.alpha, current.options.alpha), (0., 0.));
                if p.theme.scheme == pell_design::appearance::ColorScheme::Light {
                    let panel = surfaces::recipe(p, SurfaceRole::Space).fill.rgb;
                    let hover = rgb(panel).blend(surfaces::color(plain.hover).to_rgb());
                    assert!(contrast_ratio(background, panel) >= 1.08);
                    // A tinted row can match the gray hover in luminance.
                    // Require at least 20 levels of separation in one sRGB channel.
                    for neutral in [panel, u32::from(hover) >> 8] {
                        let differs = [0, 8, 16].into_iter().any(|shift| {
                            let channel = |rgb: u32| (rgb >> shift) & 255u32;
                            channel(background).abs_diff(channel(neutral)) >= 20
                        });
                        assert!(differs, "{:?} current row against {neutral:06x}", p.theme);
                    }
                }
                let strong = p.theme.file_row_foreground(true).rgb;
                assert_eq!((current.ink, current.icon), (strong, strong));
                assert_eq!(current.mark, secondary);
                assert!(contrast_ratio(strong, background) >= 4.5);
                assert!(contrast_ratio(secondary, background) >= 4.5);
                assert!(contrast_ratio(p.focus, background) >= 3.);
                let edge = high_contrast(p).then(|| p.theme.border(BorderRole::Entity));
                assert_eq!(current.edge, edge.flatten());
                assert_eq!(current.edge.is_some(), high_contrast(p));

                // Everything else is the same row, and fades the same way.
                assert_eq!((current.place, current.top), (plain.place, plain.top));
                assert_eq!(current.label_area, plain.label_area);
                let cut = list(ROW_HEIGHT / 2., 2);
                let faded = current.clone().faded(cut, ListEnd::Panel);
                assert!(faded.opacity < 1.);
                let usual = plain.clone().faded(cut, ListEnd::Panel);
                assert_eq!(faded.opacity, usual.opacity);
                assert_eq!(faded.fill, current.fill);

                // Other rows stay neutral while one is current.
                let other = if entry == file { closed } else { file };
                let beside = look(&row(entry), Some(other));
                assert_eq!(beside, plain);
                assert_eq!((plain.fill, plain.hover), (quiet.fill, quiet.hover));
                assert_eq!((plain.pressed, plain.options), (quiet.pressed, quiet.hover));
                assert_eq!((plain.ink, plain.icon), (p.ink, secondary));
                assert_eq!(plain.edge, None);
            }

            // Unavailable files and failed folders keep their warning.
            let mut unavailable = row(file);
            unavailable.kind = EntryKind::Unavailable;
            let mut failed = row(closed);
            failed.state = Some(FolderState::Failed(BrowseError::Denied));
            for troubled in [unavailable, failed] {
                let (plain, current) = (
                    look(&troubled, None),
                    look(&troubled, Some(troubled.target)),
                );
                let warning = p.theme.warning().rgb;
                assert_eq!(current.fill.rgb, background);
                assert_eq!(current.hover, current.fill);
                assert_eq!((current.pressed.alpha, current.options.alpha), (0., 0.));
                assert_eq!([current.ink, current.icon, current.mark], [warning; 3]);
                assert_eq!([plain.ink, plain.icon, plain.mark], [warning; 3]);
                let edge = high_contrast(p).then(|| p.theme.border(BorderRole::Entity));
                assert_eq!(current.edge, edge.flatten());
                assert_eq!(current.edge.is_some(), high_contrast(p));
                assert_eq!((plain.edge, current.selected), (None, None));
                assert!(contrast_ratio(warning, background) >= 4.5);
            }
        }
        assert_eq!(accents.len(), 10, "five accents, light and dark");
    }

    #[test]
    fn a_folder_note_fits_below_the_name_in_its_row() {
        let row = browser::row(180., 9, RowKind::Folder);
        assert!(NOTED_LABEL_TOP >= 0. && NOTE_TOP + NOTE_LINE <= row.face.height);
        // The letters of both stay apart, though their lines overlap.
        let room = row.label.height - pell_design::LABEL_SIZE;
        assert!(NOTED_LABEL_TOP + LABEL_LINE - NOTE_TOP < room);
    }
}
